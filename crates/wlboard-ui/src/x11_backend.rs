//! Pure-Rust XWayland / X11 runtime (`x11rb`) providing automatic fallback on Ubuntu GNOME
//! (where `zwlr_layer_shell_v1` is not exposed) and native X11 desktop sessions:
//! - 32-bit ARGB TrueColor transparency with crisp rounded corners
//! - Non-focus-stealing floating keyboard (`WM_HINTS { input = False }`, `_NET_WM_STATE_ABOVE`,
//!   `STICKY`, `SKIP_TASKBAR`, `SKIP_PAGER`)
//! - Borderless draggable & 8-edge resizable Settings & Panel Editor windows (`_NET_WM_MOVERESIZE`)
//! - Strictly event-driven `calloop` epoll loop (**0 wakeups/sec** while idle)
//!
//! Shared application state and transition logic live in [`crate::app_core::AppCore`].

use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use calloop::channel::{self, Channel};
use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use tiny_skia::Pixmap;
use tracing::{info, warn};
use wlboard_core::{
    AppConfig, ContactId, InputCommand, KeyCode, LayoutDefinition, MIN_WINDOW_HEIGHT,
    MIN_WINDOW_WIDTH, OutputBounds, Point, ResizeEdge, WindowGeometry, apply_resize, clamp_move,
};
use wlboard_platform::{
    ActiveKeymap, InputManager, PlatformEvent, PlatformHandle,
    disable_kde_lockscreen_mouse_override, disable_kde_lockscreen_support,
    enable_kde_lockscreen_support, open_directory_in_file_manager,
};
use x11rb::connection::Connection as X11Connection;
use x11rb::protocol::Event as X11Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ColormapAlloc, ConfigureWindowAux, ConnectionExt,
    CreateGCAux, CreateWindowAux, EventMask, Gcontext, ImageFormat, KeyButMask, NotifyMode,
    PropMode, VisualClass, Visualid, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

use crate::app_core::{
    AppCore, AppEffect, KdeLockscreenAction, KeyboardHitContext, OpenWindows, PlatformBackend,
    SddmAction, SurfaceTarget, TraySnapshot, execute_effects,
};
use crate::canvas::{UiRenderer, copy_pixmap_to_wayland_argb8888};
use crate::clipboard::ClipboardBridge;
use crate::keyboard_view::{KeyboardHit, KeyboardViewLayout};
use crate::text_field::KeyText;
use crate::wayland::LaunchOptions;

const TOPLEVEL_RESIZE_BORDER: f32 = 7.0;

// EWMH `_NET_WM_MOVERESIZE` direction constants
const MOVERESIZE_SIZE_TOPLEFT: u32 = 0;
const MOVERESIZE_SIZE_TOP: u32 = 1;
const MOVERESIZE_SIZE_TOPRIGHT: u32 = 2;
const MOVERESIZE_SIZE_RIGHT: u32 = 3;
const MOVERESIZE_SIZE_BOTTOMRIGHT: u32 = 4;
const MOVERESIZE_SIZE_BOTTOM: u32 = 5;
const MOVERESIZE_SIZE_BOTTOMLEFT: u32 = 6;
const MOVERESIZE_SIZE_LEFT: u32 = 7;
const MOVERESIZE_MOVE: u32 = 8;

struct BorrowedRawFd(RawFd);

impl AsFd for BorrowedRawFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        // SAFETY: `RustConnection` owns the underlying socket and outlives the `EventLoop`.
        unsafe { BorrowedFd::borrow_raw(self.0) }
    }
}

struct X11Atoms {
    wm_protocols: Atom,
    wm_delete_window: Atom,
    wm_hints: Atom,
    wm_normal_hints: Atom,
    wm_class: Atom,
    motif_wm_hints: Atom,
    net_wm_name: Atom,
    utf8_string: Atom,
    net_wm_window_type: Atom,
    net_wm_window_type_utility: Atom,
    net_wm_state: Atom,
    net_wm_state_above: Atom,
    net_wm_state_sticky: Atom,
    net_wm_state_skip_taskbar: Atom,
    net_wm_state_skip_pager: Atom,
    net_wm_moveresize: Atom,
}

impl X11Atoms {
    fn intern(conn: &RustConnection) -> Result<Self, String> {
        let get = |name: &[u8]| -> Result<Atom, String> {
            conn.intern_atom(false, name)
                .map_err(|e| format!("X11 intern_atom error: {e}"))?
                .reply()
                .map(|r| r.atom)
                .map_err(|e| format!("X11 intern_atom reply error: {e}"))
        };
        Ok(Self {
            wm_protocols: get(b"WM_PROTOCOLS")?,
            wm_delete_window: get(b"WM_DELETE_WINDOW")?,
            wm_hints: get(b"WM_HINTS")?,
            wm_normal_hints: get(b"WM_NORMAL_HINTS")?,
            wm_class: get(b"WM_CLASS")?,
            motif_wm_hints: get(b"_MOTIF_WM_HINTS")?,
            net_wm_name: get(b"_NET_WM_NAME")?,
            utf8_string: get(b"UTF8_STRING")?,
            net_wm_window_type: get(b"_NET_WM_WINDOW_TYPE")?,
            net_wm_window_type_utility: get(b"_NET_WM_WINDOW_TYPE_UTILITY")?,
            net_wm_state: get(b"_NET_WM_STATE")?,
            net_wm_state_above: get(b"_NET_WM_STATE_ABOVE")?,
            net_wm_state_sticky: get(b"_NET_WM_STATE_STICKY")?,
            net_wm_state_skip_taskbar: get(b"_NET_WM_STATE_SKIP_TASKBAR")?,
            net_wm_state_skip_pager: get(b"_NET_WM_STATE_SKIP_PAGER")?,
            net_wm_moveresize: get(b"_NET_WM_MOVERESIZE")?,
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum X11KbDrag {
    Move {
        start_root_x: i32,
        start_root_y: i32,
        start_geom: WindowGeometry,
    },
    Resize {
        edge: ResizeEdge,
        start_root_x: i32,
        start_root_y: i32,
        start_geom: WindowGeometry,
    },
}

struct X11WindowSpec<'a> {
    x: i16,
    y: i16,
    w: u16,
    h: u16,
    title: &'a str,
    non_focus_stealing: bool,
    min_size: Option<(u32, u32)>,
}

struct X11WindowSlot {
    window: Window,
    gc: Gcontext,
    width: u32,
    height: u32,
    dirty: bool,
}

struct X11KbWindow {
    slot: X11WindowSlot,
    layout: KeyboardViewLayout,
}

/// Thin X11/XWayland platform backend executing [`AppEffect`]s emitted by [`AppCore`].
struct X11Backend {
    conn: Arc<RustConnection>,
    root: Window,
    depth: u8,
    visual: Visualid,
    colormap: u32,
    atoms: X11Atoms,

    input: InputManager,
    renderer: UiRenderer,
    clipboard: ClipboardBridge,
    platform: PlatformHandle,

    kb_win: Option<X11KbWindow>,
    settings_win: Option<X11WindowSlot>,
    editor_win: Option<X11WindowSlot>,
    kb_drag: Option<X11KbDrag>,
    x11_keymap: Option<ActiveKeymap>,
}

struct X11Runtime {
    core: AppCore,
    backend: X11Backend,
    armed_deadline: Option<Instant>,
    timer_token: Option<RegistrationToken>,
    loop_handle: Option<LoopHandle<'static, Self>>,
    shutdown_flag: Arc<AtomicBool>,
}

/// Launch the pure-Rust `x11rb` XWayland/X11 runtime (Ubuntu GNOME & X11 desktops) with 0/s idle wakeups.
pub fn run_x11_app(
    options: LaunchOptions,
    shutdown_flag: Arc<AtomicBool>,
    signal_pipe: Option<UnixStream>,
) -> Result<(), String> {
    let (conn, screen_num) = RustConnection::connect(None)
        .map_err(|e| format!("Could not connect to X11/XWayland display (is DISPLAY set?): {e}"))?;
    let conn = Arc::new(conn);

    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let output_bounds = OutputBounds {
        width: u32::from(screen.width_in_pixels).max(800),
        height: u32::from(screen.height_in_pixels).max(600),
    };

    // Prefer a 32-bit ARGB TrueColor visual for crisp rounded corners & window transparency.
    let (depth, visual, colormap) = find_argb_visual(&conn, screen_num).unwrap_or((
        screen.root_depth,
        screen.root_visual,
        screen.default_colormap,
    ));
    let atoms = X11Atoms::intern(&conn)?;

    let display_backend_label = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        "XWayland (GNOME / Non-Focus-Stealing Overlay)".to_owned()
    } else {
        "X11 (Non-Focus-Stealing Overlay)".to_owned()
    };

    let mut core =
        AppCore::from_launch_options(&options, output_bounds, false, display_backend_label);

    let (platform_tx, platform_rx): (channel::Sender<PlatformEvent>, Channel<PlatformEvent>) =
        channel::channel();
    let platform = PlatformHandle::spawn(
        core.initial_tray_state(),
        core.state.registry.clone(),
        true,
        move |ev| {
            let _ = platform_tx.send(ev);
        },
    );

    let input = InputManager::auto_select(None, core.state.active_layout());
    core.state.input_backend_status = input.status_detail();

    let backend = X11Backend {
        conn: Arc::clone(&conn),
        root,
        depth,
        visual,
        colormap,
        atoms,
        input,
        renderer: UiRenderer::new(),
        clipboard: ClipboardBridge::new(),
        platform,
        kb_win: None,
        settings_win: None,
        editor_win: None,
        kb_drag: None,
        x11_keymap: None,
    };

    let mut runtime = X11Runtime {
        core,
        backend,
        armed_deadline: None,
        timer_token: None,
        loop_handle: None,
        shutdown_flag,
    };

    runtime.backend.refresh_x11_keymap();

    let startup = runtime.core.startup_effects();
    runtime.apply_effects(startup);
    runtime.redraw_dirty();
    let _ = runtime.backend.conn.flush();

    info!(
        "wlboard running via {} (screen {}x{}, depth {})",
        runtime.core.settings_view.display_backend_label,
        output_bounds.width,
        output_bounds.height,
        depth
    );

    let mut event_loop: EventLoop<X11Runtime> =
        EventLoop::try_new().map_err(|e| format!("Failed creating calloop event loop: {e}"))?;
    let loop_handle = event_loop.handle();
    runtime.loop_handle = Some(loop_handle.clone());

    let x11_raw_fd = conn.stream().as_raw_fd();
    loop_handle
        .insert_source(
            Generic::new(BorrowedRawFd(x11_raw_fd), Interest::READ, Mode::Level),
            |_, _, app| {
                app.drain_x11_events();
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| format!("Failed registering X11 socket with calloop: {e}"))?;

    loop_handle
        .insert_source(platform_rx, |event, _, app| {
            if let channel::Event::Msg(ev) = event {
                app.handle_platform_event(ev);
            }
        })
        .map_err(|e| format!("Failed registering platform channel: {e}"))?;

    if let Some(sig_rx) = signal_pipe {
        let _ = sig_rx.set_nonblocking(true);
        let _ = loop_handle.insert_source(
            Generic::new(sig_rx, Interest::READ, Mode::Level),
            |_, stream, app| {
                let mut buf = [0u8; 32];
                let _ = std::io::Read::read(&mut &**stream, &mut buf);
                app.core.running = false;
                Ok(PostAction::Remove)
            },
        );
    }

    // Strictly event-driven loop: blocks indefinitely in epoll_pwait when idle (0 wakeups/sec!).
    while runtime.core.running && !runtime.shutdown_flag.load(Ordering::Relaxed) {
        runtime.drain_x11_events();
        runtime.redraw_dirty();
        runtime.sync_dynamic_timer();
        let _ = runtime.backend.conn.flush();
        if let Err(err) = event_loop.dispatch(None, &mut runtime) {
            warn!("X11 event loop dispatch error: {err}");
            break;
        }
    }

    info!("Shutting down wlboard (X11/XWayland) cleanly — releasing all virtual keys");
    let shutdown = runtime.core.shutdown_effects();
    runtime.apply_effects(shutdown);
    runtime.backend.platform.shutdown();
    Ok(())
}

fn find_argb_visual(conn: &RustConnection, screen_num: usize) -> Option<(u8, Visualid, u32)> {
    let screen = &conn.setup().roots[screen_num];
    for d in &screen.allowed_depths {
        if d.depth == 32 {
            for v in &d.visuals {
                if v.class == VisualClass::TRUE_COLOR {
                    let cmap = conn.generate_id().ok()?;
                    conn.create_colormap(ColormapAlloc::NONE, cmap, screen.root, v.visual_id)
                        .ok()?;
                    return Some((32, v.visual_id, cmap));
                }
            }
        }
    }
    None
}

impl X11Backend {
    fn create_window_common(&self, spec: X11WindowSpec<'_>) -> Option<X11WindowSlot> {
        let win = self.conn.generate_id().ok()?;
        let gc = self.conn.generate_id().ok()?;

        let mut events = EventMask::EXPOSURE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::LEAVE_WINDOW
            | EventMask::STRUCTURE_NOTIFY;
        if !spec.non_focus_stealing {
            events |= EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::FOCUS_CHANGE;
        }

        let aux = CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(self.colormap)
            .event_mask(events);

        self.conn
            .create_window(
                self.depth,
                win,
                self.root,
                spec.x,
                spec.y,
                spec.w,
                spec.h,
                0,
                WindowClass::INPUT_OUTPUT,
                self.visual,
                &aux,
            )
            .ok()?;

        self.conn.create_gc(gc, win, &CreateGCAux::new()).ok()?;

        // Title + WM_CLASS
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            spec.title.as_bytes(),
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            win,
            self.atoms.net_wm_name,
            self.atoms.utf8_string,
            spec.title.as_bytes(),
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            win,
            self.atoms.wm_class,
            AtomEnum::STRING,
            b"wlboard\0io.github.olekkut.wlboard\0",
        );

        // Borderless window (`_MOTIF_WM_HINTS`: flags = 2 (decorations), decorations = 0)
        let motif_hints: [u32; 5] = [2, 0, 0, 0, 0];
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.motif_wm_hints,
            self.atoms.motif_wm_hints,
            &motif_hints,
        );

        // WM_PROTOCOLS -> WM_DELETE_WINDOW
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.wm_protocols,
            AtomEnum::ATOM,
            &[self.atoms.wm_delete_window],
        );

        // WM_HINTS: InputHint (flag 1) = 0 for non-focus-stealing keyboard, 1 for Settings/Editor
        let mut wm_hints = [0u32; 9];
        wm_hints[0] = 1; // InputHint
        wm_hints[1] = if spec.non_focus_stealing { 0 } else { 1 };
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.wm_hints,
            self.atoms.wm_hints,
            &wm_hints,
        );

        if spec.non_focus_stealing {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                win,
                self.atoms.net_wm_window_type,
                AtomEnum::ATOM,
                &[self.atoms.net_wm_window_type_utility],
            );
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                win,
                self.atoms.net_wm_state,
                AtomEnum::ATOM,
                &[
                    self.atoms.net_wm_state_above,
                    self.atoms.net_wm_state_sticky,
                    self.atoms.net_wm_state_skip_taskbar,
                    self.atoms.net_wm_state_skip_pager,
                ],
            );
        }

        if let Some((min_w, min_h)) = spec.min_size {
            // WM_SIZE_HINTS (18 x u32): PMinSize = 1 << 4
            let mut size_hints = [0u32; 18];
            size_hints[0] = 1 << 4;
            size_hints[5] = min_w;
            size_hints[6] = min_h;
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                win,
                self.atoms.wm_normal_hints,
                AtomEnum::WM_SIZE_HINTS,
                &size_hints,
            );
        }

        let _ = self.conn.map_window(win);
        if spec.non_focus_stealing {
            // Re-assert position after map (some WMs ignore initial create_window x/y)
            let _ = self.conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .x(i32::from(spec.x))
                    .y(i32::from(spec.y)),
            );
        }

        Some(X11WindowSlot {
            window: win,
            gc,
            width: u32::from(spec.w),
            height: u32::from(spec.h),
            dirty: true,
        })
    }

    fn destroy_window_slot(&self, slot: X11WindowSlot) {
        let _ = self.conn.free_gc(slot.gc);
        let _ = self.conn.destroy_window(slot.window);
    }

    fn refresh_x11_keymap(&mut self) {
        let min_kc = self.conn.setup().min_keycode;
        let max_kc = self.conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc).saturating_add(1);
        if count == 0 {
            return;
        }
        if let Ok(cookie) = self.conn.get_keyboard_mapping(min_kc, count)
            && let Ok(reply) = cookie.reply()
        {
            let km =
                ActiveKeymap::from_x11_mapping(min_kc, reply.keysyms_per_keycode, &reply.keysyms);
            if !km.is_empty() {
                self.input.set_system_keymap(km.clone());
                self.x11_keymap = Some(km);
            }
        }
    }

    fn send_wm_moveresize(&self, win: Window, root_x: i16, root_y: i16, direction: u32) {
        let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        let ev = ClientMessageEvent::new(
            32,
            win,
            self.atoms.net_wm_moveresize,
            [
                u32::from(root_x.max(0) as u16),
                u32::from(root_y.max(0) as u16),
                direction,
                1, // left mouse button
                1, // source: normal application
            ],
        );
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        );
        let _ = self.conn.flush();
    }

    fn blit_pixmap(&self, win: Window, gc: Gcontext, pixmap: &Pixmap) {
        let w = pixmap.width();
        let h = pixmap.height();
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        copy_pixmap_to_wayland_argb8888(pixmap, &mut bgra);

        // Send in 64-row strips so we never exceed X11 max_request_length on large windows.
        let strip_h = 64u32;
        let row_bytes = (w * 4) as usize;
        let mut y = 0u32;
        while y < h {
            let chunk_h = strip_h.min(h - y);
            let start = (y as usize) * row_bytes;
            let end = start + (chunk_h as usize) * row_bytes;
            let _ = self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                win,
                gc,
                w as u16,
                chunk_h as u16,
                0,
                y as i16,
                0,
                self.depth,
                &bgra[start..end],
            );
            y += chunk_h;
        }
    }
}

impl PlatformBackend for X11Backend {
    fn open_windows(&self) -> OpenWindows {
        OpenWindows {
            keyboard: self.kb_win.is_some(),
            settings: self.settings_win.is_some(),
            editor: self.editor_win.is_some(),
        }
    }

    fn execute_input(&mut self, cmds: &[InputCommand]) {
        self.input.execute(cmds);
    }

    fn apply_input_layout(&mut self, layout: &LayoutDefinition) {
        self.input.apply_layout(layout);
    }

    fn has_held_keys(&self) -> bool {
        self.input.has_held_keys()
    }

    fn has_unaccounted_held_keys(&self, active_held: &[KeyCode]) -> bool {
        self.input.has_unaccounted_held_keys(active_held)
    }

    fn run_watchdog(&mut self, active_held: &[KeyCode], now: Instant) -> usize {
        self.input.watchdog_tick(active_held, now)
    }

    fn sync_system_layout(&mut self, code: String, auto_register_kde: bool) {
        self.platform.sync_system_layout(code, auto_register_kde);
    }

    fn sync_tray(&mut self, snapshot: TraySnapshot) {
        self.platform.update_tray(
            snapshot.visible,
            snapshot.style,
            snapshot.active_layout,
            snapshot.active_panel,
            snapshot.panels,
            snapshot.languages,
        );
    }

    fn show_keyboard(&mut self, core: &mut AppCore) {
        if self.kb_win.is_some() {
            return;
        }
        core.state.config.window.clamp_to_output(core.output_bounds);
        let g = core.state.config.window;
        if let Some(slot) = self.create_window_common(X11WindowSpec {
            x: g.x as i16,
            y: g.y as i16,
            w: g.width as u16,
            h: g.height as u16,
            title: "wlboard",
            non_focus_stealing: true,
            min_size: Some((MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT)),
        }) {
            let layout = KeyboardViewLayout::compute(&core.state, g.width as f32, g.height as f32);
            self.kb_win = Some(X11KbWindow { slot, layout });
            let effects = core.on_keyboard_opened();
            execute_effects(core, self, effects);
        }
    }

    fn hide_keyboard(&mut self, core: &mut AppCore) {
        self.kb_drag = None;
        if let Some(kb) = self.kb_win.take() {
            self.destroy_window_slot(kb.slot);
        }
        let effects = core.on_keyboard_closed();
        execute_effects(core, self, effects);
    }

    fn open_settings(&mut self, core: &mut AppCore) {
        if self.settings_win.is_some() {
            return;
        }
        let (init_w, init_h) = core.prepare_open_settings();
        let x = ((core.output_bounds.width.saturating_sub(init_w)) / 2) as i16;
        let y = ((core.output_bounds.height.saturating_sub(init_h)) / 3) as i16;

        if let Some(slot) = self.create_window_common(X11WindowSpec {
            x,
            y,
            w: init_w as u16,
            h: init_h as u16,
            title: "Customize wlboard",
            non_focus_stealing: false,
            min_size: Some((640, 540)),
        }) {
            self.settings_win = Some(slot);
            let effects = core.on_settings_opened();
            execute_effects(core, self, effects);
        }
    }

    fn close_settings(&mut self, core: &mut AppCore) {
        if let Some(slot) = self.settings_win.take() {
            self.destroy_window_slot(slot);
        }
        let effects = core.on_settings_closed();
        execute_effects(core, self, effects);
    }

    fn open_editor(&mut self, core: &mut AppCore) {
        if self.editor_win.is_some() {
            return;
        }
        let (init_w, init_h) = core.prepare_open_editor();
        let x = ((core.output_bounds.width.saturating_sub(init_w)) / 2) as i16;
        let y = ((core.output_bounds.height.saturating_sub(init_h)) / 3) as i16;

        if let Some(slot) = self.create_window_common(X11WindowSpec {
            x,
            y,
            w: init_w as u16,
            h: init_h as u16,
            title: "wlboard Panel Editor",
            non_focus_stealing: false,
            min_size: Some((780, 500)),
        }) {
            self.editor_win = Some(slot);
            let effects = core.on_editor_opened();
            execute_effects(core, self, effects);
        }
    }

    fn close_editor(&mut self, core: &mut AppCore) {
        if let Some(slot) = self.editor_win.take() {
            self.destroy_window_slot(slot);
        }
        let effects = core.on_editor_closed(Instant::now());
        execute_effects(core, self, effects);
    }

    fn mark_dirty(&mut self, target: SurfaceTarget) {
        match target {
            SurfaceTarget::Keyboard => {
                if let Some(ref mut kb) = self.kb_win {
                    kb.slot.dirty = true;
                }
            }
            SurfaceTarget::Settings => {
                if let Some(ref mut s) = self.settings_win {
                    s.dirty = true;
                }
            }
            SurfaceTarget::Editor => {
                if let Some(ref mut e) = self.editor_win {
                    e.dirty = true;
                }
            }
        }
    }

    fn copy_clipboard(&mut self, text: &str) {
        self.clipboard.copy(text);
    }

    fn paste_clipboard(&mut self) -> Option<String> {
        self.clipboard.paste()
    }

    fn open_folder(&mut self, path: &Path) -> Result<(), String> {
        open_directory_in_file_manager(path).map(|_| ())
    }

    fn run_kde_lockscreen_action(&mut self, action: KdeLockscreenAction) -> Result<String, String> {
        match action {
            KdeLockscreenAction::Enable => enable_kde_lockscreen_support(),
            KdeLockscreenAction::Disable => disable_kde_lockscreen_support(),
            KdeLockscreenAction::DisableMouseOverride => disable_kde_lockscreen_mouse_override(),
        }
    }

    fn run_sddm_action(&mut self, action: SddmAction) {
        match action {
            SddmAction::Enable => self.platform.enable_sddm_gui(),
            SddmAction::Disable => self.platform.disable_sddm_gui(),
        }
    }

    fn save_config(&mut self, config: &AppConfig) -> Result<(), String> {
        config.save_default().map_err(|e| e.to_string())
    }
}

impl X11Runtime {
    fn apply_effects(&mut self, effects: Vec<AppEffect>) {
        execute_effects(&mut self.core, &mut self.backend, effects);
    }

    fn sync_dynamic_timer(&mut self) {
        let Some(ref handle) = self.loop_handle else {
            return;
        };

        let active_held = self.core.watchdog_active_keys();
        let unaccounted = self.backend.has_unaccounted_held_keys(&active_held);
        let desired = self.core.next_timer_deadline(unaccounted, Instant::now());

        if desired == self.armed_deadline && (desired.is_none() == self.timer_token.is_none()) {
            return;
        }

        if let Some(tok) = self.timer_token.take() {
            handle.remove(tok);
        }
        self.armed_deadline = desired;

        if let Some(at) = desired {
            let dur = at.saturating_duration_since(Instant::now());
            if let Ok(tok) = handle.insert_source(Timer::from_duration(dur), |_, _, app| {
                app.timer_token = None;
                app.armed_deadline = None;
                app.periodic_tick();
                TimeoutAction::Drop
            }) {
                self.timer_token = Some(tok);
            }
        }
    }

    fn periodic_tick(&mut self) {
        let effects = self
            .core
            .periodic_tick(self.backend.has_held_keys(), Instant::now());
        self.apply_effects(effects);
    }

    fn redraw_dirty(&mut self) {
        if let Some(ref mut kb) = self.backend.kb_win
            && kb.slot.dirty
        {
            let w = kb.slot.width.max(MIN_WINDOW_WIDTH);
            let h = kb.slot.height.max(MIN_WINDOW_HEIGHT);
            kb.layout = KeyboardViewLayout::compute(&self.core.state, w as f32, h as f32);
            if let Some(mut pixmap) = Pixmap::new(w, h) {
                kb.layout.render(
                    &mut self.backend.renderer,
                    &mut pixmap,
                    &self.core.state,
                    self.core.hovered_toolbar.as_ref(),
                    1.0,
                );
                let (win, gc) = (kb.slot.window, kb.slot.gc);
                self.backend.blit_pixmap(win, gc, &pixmap);
            }
            if let Some(ref mut kb) = self.backend.kb_win {
                kb.slot.dirty = false;
            }
        }

        if let Some(ref mut s) = self.backend.settings_win
            && s.dirty
        {
            let w = s.width.max(320);
            let h = s.height.max(320);
            self.core.settings_view.width = w as f32;
            self.core.settings_view.height = h as f32;
            if let Some(mut pixmap) = Pixmap::new(w, h) {
                self.core.settings_view.render(
                    &mut self.backend.renderer,
                    &mut pixmap,
                    &self.core.state,
                    1.0,
                );
                let (win, gc) = (s.window, s.gc);
                self.backend.blit_pixmap(win, gc, &pixmap);
            }
            if let Some(ref mut s) = self.backend.settings_win {
                s.dirty = false;
            }
        }

        if let Some(ref mut e) = self.backend.editor_win
            && e.dirty
        {
            let w = e.width.max(640);
            let h = e.height.max(480);
            self.core.editor_view.width = w as f32;
            self.core.editor_view.height = h as f32;
            if let Some(mut pixmap) = Pixmap::new(w, h) {
                self.core.editor_view.render(
                    &mut self.backend.renderer,
                    &mut pixmap,
                    &self.core.state,
                    &self.core.panel_store,
                    1.0,
                );
                let (win, gc) = (e.window, e.gc);
                self.backend.blit_pixmap(win, gc, &pixmap);
            }
            if let Some(ref mut e) = self.backend.editor_win {
                e.dirty = false;
            }
        }
    }

    fn drain_x11_events(&mut self) {
        loop {
            match self.backend.conn.poll_for_event() {
                Ok(Some(ev)) => self.handle_x11_event(ev),
                Ok(None) => break,
                Err(err) => {
                    warn!("X11 connection error: {err}");
                    self.core.running = false;
                    break;
                }
            }
        }
        self.redraw_dirty();
        let _ = self.backend.conn.flush();
    }

    fn handle_x11_event(&mut self, ev: X11Event) {
        match ev {
            X11Event::Expose(e) => {
                if self
                    .backend
                    .kb_win
                    .as_ref()
                    .is_some_and(|k| k.slot.window == e.window)
                {
                    self.backend.mark_dirty(SurfaceTarget::Keyboard);
                } else if self
                    .backend
                    .settings_win
                    .as_ref()
                    .is_some_and(|s| s.window == e.window)
                {
                    self.backend.mark_dirty(SurfaceTarget::Settings);
                } else if self
                    .backend
                    .editor_win
                    .as_ref()
                    .is_some_and(|ed| ed.window == e.window)
                {
                    self.backend.mark_dirty(SurfaceTarget::Editor);
                }
            }
            X11Event::ConfigureNotify(e) => {
                let nw = u32::from(e.width);
                let nh = u32::from(e.height);
                if let Some(ref mut kb) = self.backend.kb_win
                    && kb.slot.window == e.window
                {
                    if kb.slot.width != nw || kb.slot.height != nh {
                        kb.slot.width = nw.max(MIN_WINDOW_WIDTH);
                        kb.slot.height = nh.max(MIN_WINDOW_HEIGHT);
                        kb.slot.dirty = true;
                        self.core.on_keyboard_resized(
                            kb.slot.width,
                            kb.slot.height,
                            Instant::now(),
                        );
                    }
                } else if let Some(ref mut s) = self.backend.settings_win
                    && s.window == e.window
                {
                    if s.width != nw || s.height != nh {
                        s.width = nw.max(640);
                        s.height = nh.max(540);
                        s.dirty = true;
                    }
                } else if let Some(ref mut ed) = self.backend.editor_win
                    && ed.window == e.window
                    && (ed.width != nw || ed.height != nh)
                {
                    ed.width = nw.max(780);
                    ed.height = nh.max(500);
                    ed.dirty = true;
                }
            }
            X11Event::ClientMessage(e) => {
                if e.type_ == self.backend.atoms.wm_protocols
                    && e.data.as_data32()[0] == self.backend.atoms.wm_delete_window
                {
                    if self
                        .backend
                        .kb_win
                        .as_ref()
                        .is_some_and(|k| k.slot.window == e.window)
                    {
                        self.backend.hide_keyboard(&mut self.core);
                    } else if self
                        .backend
                        .settings_win
                        .as_ref()
                        .is_some_and(|s| s.window == e.window)
                    {
                        self.backend.close_settings(&mut self.core);
                    } else if self
                        .backend
                        .editor_win
                        .as_ref()
                        .is_some_and(|ed| ed.window == e.window)
                    {
                        self.backend.close_editor(&mut self.core);
                    }
                }
            }
            X11Event::ButtonPress(e) => {
                let p = Point::new(f32::from(e.event_x), f32::from(e.event_y));
                let right = e.detail == 3;
                let left = e.detail == 1;
                if !left && !right {
                    return;
                }
                if self
                    .backend
                    .kb_win
                    .as_ref()
                    .is_some_and(|k| k.slot.window == e.event)
                {
                    self.handle_kb_press(p, i32::from(e.root_x), i32::from(e.root_y), right);
                } else if left
                    && self
                        .backend
                        .settings_win
                        .as_ref()
                        .is_some_and(|s| s.window == e.event)
                {
                    if let Some(dir) = detect_x11_resize_dir(
                        p,
                        self.core.settings_view.width,
                        self.core.settings_view.height,
                    ) {
                        self.backend
                            .send_wm_moveresize(e.event, e.root_x, e.root_y, dir);
                        return;
                    }
                    let outcome = self.core.settings_pointer_down(p, Instant::now());
                    if outcome.start_window_move {
                        self.backend.send_wm_moveresize(
                            e.event,
                            e.root_x,
                            e.root_y,
                            MOVERESIZE_MOVE,
                        );
                    }
                    self.apply_effects(outcome.effects);
                } else if left
                    && self
                        .backend
                        .editor_win
                        .as_ref()
                        .is_some_and(|ed| ed.window == e.event)
                {
                    if let Some(dir) = detect_x11_resize_dir(
                        p,
                        self.core.editor_view.width,
                        self.core.editor_view.height,
                    ) {
                        self.backend
                            .send_wm_moveresize(e.event, e.root_x, e.root_y, dir);
                        return;
                    }
                    let outcome = self.core.editor_pointer_down(p, Instant::now());
                    if outcome.start_window_move {
                        self.backend.send_wm_moveresize(
                            e.event,
                            e.root_x,
                            e.root_y,
                            MOVERESIZE_MOVE,
                        );
                    }
                    self.apply_effects(outcome.effects);
                }
            }
            X11Event::ButtonRelease(e) => {
                if e.detail != 1 && e.detail != 3 {
                    return;
                }
                if self
                    .backend
                    .kb_win
                    .as_ref()
                    .is_some_and(|k| k.slot.window == e.event)
                {
                    let was_dragging = self.backend.kb_drag.take().is_some();
                    let effects = self.core.handle_keyboard_release(
                        ContactId::Pointer,
                        was_dragging,
                        Instant::now(),
                    );
                    self.apply_effects(effects);
                } else if self
                    .backend
                    .settings_win
                    .as_ref()
                    .is_some_and(|s| s.window == e.event)
                {
                    self.core.settings_pointer_up();
                } else if self
                    .backend
                    .editor_win
                    .as_ref()
                    .is_some_and(|ed| ed.window == e.event)
                {
                    let effects = self.core.editor_pointer_up(Instant::now());
                    self.apply_effects(effects);
                }
            }
            X11Event::MotionNotify(e) => {
                let p = Point::new(f32::from(e.event_x), f32::from(e.event_y));
                if self
                    .backend
                    .kb_win
                    .as_ref()
                    .is_some_and(|k| k.slot.window == e.event)
                {
                    self.handle_kb_motion(p, i32::from(e.root_x), i32::from(e.root_y));
                } else if self
                    .backend
                    .settings_win
                    .as_ref()
                    .is_some_and(|s| s.window == e.event)
                {
                    let effects = self.core.settings_pointer_motion(p, Instant::now());
                    self.apply_effects(effects);
                } else if self
                    .backend
                    .editor_win
                    .as_ref()
                    .is_some_and(|ed| ed.window == e.event)
                {
                    let effects = self.core.editor_pointer_motion(p, Instant::now());
                    self.apply_effects(effects);
                }
            }
            X11Event::LeaveNotify(e) => {
                if self
                    .backend
                    .kb_win
                    .as_ref()
                    .is_some_and(|k| k.slot.window == e.event)
                    && self.backend.kb_drag.is_none()
                {
                    let effects = self.core.handle_keyboard_leave(Instant::now());
                    self.apply_effects(effects);
                }
            }
            X11Event::FocusOut(e) => {
                if e.mode == NotifyMode::NORMAL
                    && self
                        .backend
                        .editor_win
                        .as_ref()
                        .is_some_and(|ed| ed.window == e.event)
                {
                    let effects = self.core.editor_focus_out(Instant::now());
                    self.apply_effects(effects);
                }
            }
            X11Event::MappingNotify(_) => {
                self.backend.refresh_x11_keymap();
            }
            X11Event::KeyPress(e) => {
                // On Linux Xorg & XWayland, X11 keycode = evdev keycode + 8.
                let kc = KeyCode(u16::from(e.detail).saturating_sub(8));
                let shift = e.state.contains(KeyButMask::SHIFT);
                let caps_lock = e.state.contains(KeyButMask::LOCK);
                let ctrl = e.state.contains(KeyButMask::CONTROL);
                let altgr = e.state.contains(KeyButMask::MOD5);
                let group = ((u16::from(e.state) >> 13) & 0x3) as usize;
                let text = match self.backend.x11_keymap.as_ref().filter(|km| !km.is_empty()) {
                    Some(km) => {
                        KeyText::Keymap(km.decode_key_in_group(group, kc, shift, caps_lock, altgr))
                    }
                    None => KeyText::FallbackUs,
                };

                if self
                    .backend
                    .editor_win
                    .as_ref()
                    .is_some_and(|ed| ed.window == e.event)
                {
                    let effects = self.core.handle_editor_key_event(
                        kc,
                        shift,
                        ctrl,
                        text,
                        Instant::now(),
                        || self.backend.clipboard.paste(),
                    );
                    self.apply_effects(effects);
                } else if self
                    .backend
                    .settings_win
                    .as_ref()
                    .is_some_and(|s| s.window == e.event)
                {
                    let effects = self.core.handle_settings_key_event(
                        kc,
                        shift,
                        ctrl,
                        text,
                        Instant::now(),
                        || self.backend.clipboard.paste(),
                    );
                    self.apply_effects(effects);
                }
            }
            _ => {}
        }
    }

    fn handle_kb_press(&mut self, p: Point, root_x: i32, root_y: i32, right_click: bool) {
        let hit = self
            .backend
            .kb_win
            .as_ref()
            .and_then(|kb| kb.layout.hit_test(p));
        let Some(hit) = hit else {
            return;
        };

        match hit {
            KeyboardHit::Resize(edge) => {
                self.backend.kb_drag = Some(X11KbDrag::Resize {
                    edge,
                    start_root_x: root_x,
                    start_root_y: root_y,
                    start_geom: self.core.state.config.window,
                });
            }
            KeyboardHit::DragHeader => {
                self.backend.kb_drag = Some(X11KbDrag::Move {
                    start_root_x: root_x,
                    start_root_y: root_y,
                    start_geom: self.core.state.config.window,
                });
            }
            other => {
                let open = self.backend.open_windows();
                let effects = {
                    let Some(ref kb) = self.backend.kb_win else {
                        return;
                    };
                    self.core.handle_keyboard_hit(
                        other,
                        &kb.layout,
                        KeyboardHitContext {
                            contact: ContactId::Pointer,
                            right_click,
                            physical_ctrl: false,
                            open,
                            now: Instant::now(),
                        },
                        || self.backend.clipboard.paste(),
                    )
                };
                self.apply_effects(effects);
            }
        }
    }

    fn handle_kb_motion(&mut self, p: Point, root_x: i32, root_y: i32) {
        if let Some(drag) = self.backend.kb_drag {
            match drag {
                X11KbDrag::Move {
                    start_root_x,
                    start_root_y,
                    start_geom,
                } => {
                    let dx = root_x - start_root_x;
                    let dy = root_y - start_root_y;
                    let next = clamp_move(start_geom, dx, dy, self.core.output_bounds);
                    if next != self.core.state.config.window {
                        self.core.state.config.window = next;
                        if let Some(ref kb) = self.backend.kb_win {
                            let _ = self.backend.conn.configure_window(
                                kb.slot.window,
                                &ConfigureWindowAux::new().x(next.x).y(next.y),
                            );
                        }
                        self.core.mark_config_dirty(Instant::now());
                    }
                    return;
                }
                X11KbDrag::Resize {
                    edge,
                    start_root_x,
                    start_root_y,
                    start_geom,
                } => {
                    let dx = root_x - start_root_x;
                    let dy = root_y - start_root_y;
                    let next = apply_resize(start_geom, edge, dx, dy, self.core.output_bounds);
                    if next != self.core.state.config.window {
                        self.core.state.config.window = next;
                        if let Some(ref mut kb) = self.backend.kb_win {
                            kb.slot.width = next.width;
                            kb.slot.height = next.height;
                            kb.slot.dirty = true;
                            let _ = self.backend.conn.configure_window(
                                kb.slot.window,
                                &ConfigureWindowAux::new()
                                    .x(next.x)
                                    .y(next.y)
                                    .width(next.width)
                                    .height(next.height),
                            );
                        }
                        self.core.mark_config_dirty(Instant::now());
                    }
                    return;
                }
            }
        }

        let effects = if let Some(ref kb) = self.backend.kb_win {
            let hit = kb.layout.hit_test(p);
            self.core.update_keyboard_hover(hit.as_ref(), &kb.layout)
        } else {
            Vec::new()
        };
        self.apply_effects(effects);
    }

    fn handle_platform_event(&mut self, ev: PlatformEvent) {
        let open = self.backend.open_windows();
        let effects = self.core.handle_platform_event(ev, open, Instant::now());
        self.apply_effects(effects);
        self.redraw_dirty();
        let _ = self.backend.conn.flush();
    }
}

fn detect_x11_resize_dir(p: Point, w: f32, h: f32) -> Option<u32> {
    let b = TOPLEVEL_RESIZE_BORDER;
    let left = p.x <= b;
    let right = p.x >= w - b;
    let top = p.y <= b;
    let bottom = p.y >= h - b;
    match (top, bottom, left, right) {
        (true, _, true, _) => Some(MOVERESIZE_SIZE_TOPLEFT),
        (true, _, _, true) => Some(MOVERESIZE_SIZE_TOPRIGHT),
        (_, true, true, _) => Some(MOVERESIZE_SIZE_BOTTOMLEFT),
        (_, true, _, true) => Some(MOVERESIZE_SIZE_BOTTOMRIGHT),
        (true, _, _, _) => Some(MOVERESIZE_SIZE_TOP),
        (_, true, _, _) => Some(MOVERESIZE_SIZE_BOTTOM),
        (_, _, true, _) => Some(MOVERESIZE_SIZE_LEFT),
        (_, _, _, true) => Some(MOVERESIZE_SIZE_RIGHT),
        _ => None,
    }
}
