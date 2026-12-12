//! Native Wayland client runtime using `smithay-client-toolkit` + `calloop`:
//! - Dual Mode:
//!   1. Floating draggable & 8-edge resizable `zwlr_layer_shell_v1` overlay (`Layer::Overlay`, `KeyboardInteractivity::None`)
//!   2. Wayland Input Method mode (`--input-method`: `zwp_input_method_v1` + `zwp_input_panel_v1`) for KDE Plasma Lockscreen & SDDM Login Screen
//! - Built-in themed `xdg_toplevel` **Customize wlboard** Settings window (draggable + 8-edge resizable)
//! - Built-in themed 3-pane `xdg_toplevel` **Panel Editor** window (`960×590` draggable + 8-edge resizable)
//! - True `wl_touch` multi-touch + `wl_pointer` + raw `wl_keyboard`
//!
//! Shared application state and transition logic live in [`crate::app_core::AppCore`].

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use calloop::channel::{self, Channel};
use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_toplevel::ResizeEdge as XdgResizeEdge;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::pointer::{
    CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
};
use smithay_client_toolkit::seat::touch::TouchHandler;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use tiny_skia::Pixmap;
use tracing::{debug, info, warn};
use wayland_client::backend::{ObjectData, ObjectId};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface, wl_touch,
};
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_protocols::wp::input_method::zv1::client::{
    zwp_input_method_context_v1::{self, ZwpInputMethodContextV1},
    zwp_input_method_v1::{self, ZwpInputMethodV1},
    zwp_input_panel_surface_v1::{self, Position as ImPanelPosition, ZwpInputPanelSurfaceV1},
    zwp_input_panel_v1::ZwpInputPanelV1,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wlboard_core::{
    AppConfig, ContactId, InputCommand, KeyCode, LayoutDefinition, MIN_WINDOW_HEIGHT,
    MIN_WINDOW_WIDTH, OutputBounds, Point, ResizeEdge, WindowGeometry, apply_resize, clamp_move,
};
use wlboard_platform::{
    ActiveKeymap, InputManager, PlatformEvent, PlatformHandle,
    disable_kde_lockscreen_mouse_override, disable_kde_lockscreen_support,
    enable_kde_lockscreen_support, is_lockscreen_or_greeter_active, open_directory_in_file_manager,
};

use crate::app_core::{
    AppCore, AppEffect, KdeLockscreenAction, KeyboardHitContext, OpenWindows, PlatformBackend,
    SddmAction, SurfaceTarget, TraySnapshot, execute_effects,
};
use crate::canvas::{UiRenderer, copy_pixmap_offset_to_argb8888, copy_pixmap_to_wayland_argb8888};
use crate::clipboard::ClipboardBridge;
use crate::keyboard_view::{KeyboardHit, KeyboardViewLayout};
use crate::text_field::KeyText;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const TOPLEVEL_RESIZE_BORDER: f32 = 7.0;

/// Typed error from `run_wayland_app` enabling seamless XWayland/X11 auto-fallback.
#[derive(Debug)]
pub enum WaylandRunError {
    /// `WAYLAND_DISPLAY` missing or compositor connection refused.
    NoDisplay(String),
    /// Connected to Wayland (e.g. GNOME/Mutter), but `zwlr_layer_shell_v1` is not advertised.
    LayerShellUnavailable,
    /// Fatal runtime error after initialization.
    Runtime(String),
}

impl std::fmt::Display for WaylandRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDisplay(e) => write!(f, "{e}"),
            Self::LayerShellUnavailable => {
                write!(
                    f,
                    "zwlr_layer_shell_v1 unavailable on this Wayland compositor"
                )
            }
            Self::Runtime(e) => write!(f, "{e}"),
        }
    }
}

/// Launch configuration for `run_app` / `run_wayland_app`.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    pub open_settings: bool,
    pub open_panel_editor: bool,
    pub input_method_mode: bool,
    pub force_show: bool,
    pub initial_panel: Option<String>,
}

#[derive(Debug, Clone, Copy)]
enum KeyboardDragMode {
    Move {
        anchor_local: Point,
        pending_frame: bool,
    },
    Resize {
        edge: ResizeEdge,
        anchor_local: Point,
        start_geom: WindowGeometry,
        start_im_offset_x: i32,
        pending_frame: bool,
    },
}

enum KeyboardSurfaceKind {
    Layer(LayerSurface),
    InputPanel {
        surface: wl_surface::WlSurface,
        panel_surface: ZwpInputPanelSurfaceV1,
    },
}

impl KeyboardSurfaceKind {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Self::Layer(l) => l.wl_surface(),
            Self::InputPanel { surface, .. } => surface,
        }
    }
}

struct KeyboardSurfaceState {
    kind: KeyboardSurfaceKind,
    configured: bool,
    scale: i32,
    dirty: bool,
    layout: KeyboardViewLayout,
}

struct ToplevelSurfaceState {
    window: Window,
    configured: bool,
    scale: i32,
    dirty: bool,
}

/// Logical window eligible to receive physical `wl_keyboard` events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyboardInputTarget {
    Settings,
    Editor,
}

/// Snapshot of currently open Wayland surfaces, keyed by surface ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenSurfaces<Id> {
    keyboard: Option<Id>,
    settings: Option<Id>,
    editor: Option<Id>,
}

fn classify_surface<Id: PartialEq>(surface: &Id, open: &OpenSurfaces<Id>) -> Option<SurfaceTarget> {
    if open.keyboard.as_ref() == Some(surface) {
        Some(SurfaceTarget::Keyboard)
    } else if open.settings.as_ref() == Some(surface) {
        Some(SurfaceTarget::Settings)
    } else if open.editor.as_ref() == Some(surface) {
        Some(SurfaceTarget::Editor)
    } else {
        None
    }
}

fn route_keyboard_input<Id: PartialEq>(
    focused_surface: Option<&Id>,
    open: &OpenSurfaces<Id>,
) -> Option<KeyboardInputTarget> {
    match classify_surface(focused_surface?, open)? {
        SurfaceTarget::Settings => Some(KeyboardInputTarget::Settings),
        SurfaceTarget::Editor => Some(KeyboardInputTarget::Editor),
        SurfaceTarget::Keyboard => None,
    }
}

fn route_touch_event<Id: PartialEq>(
    touch_id: i32,
    active_touches: &HashMap<i32, Id>,
    open: &OpenSurfaces<Id>,
) -> Option<SurfaceTarget> {
    let surface = active_touches.get(&touch_id)?;
    classify_surface(surface, open)
}

#[derive(Debug, Clone)]
struct InputSurfaceTracker<Id> {
    keyboard_focus: Option<Id>,
    touch_surfaces: HashMap<i32, Id>,
}

impl<Id> Default for InputSurfaceTracker<Id> {
    fn default() -> Self {
        Self {
            keyboard_focus: None,
            touch_surfaces: HashMap::new(),
        }
    }
}

impl<Id: PartialEq> InputSurfaceTracker<Id> {
    fn on_keyboard_enter(&mut self, surface: Id) {
        self.keyboard_focus = Some(surface);
    }

    fn on_keyboard_leave(&mut self, surface: &Id) -> bool {
        if self.keyboard_focus.as_ref() == Some(surface) {
            self.keyboard_focus = None;
            true
        } else {
            false
        }
    }

    fn clear_keyboard_focus(&mut self) {
        self.keyboard_focus = None;
    }

    fn keyboard_target(&self, open: &OpenSurfaces<Id>) -> Option<KeyboardInputTarget> {
        route_keyboard_input(self.keyboard_focus.as_ref(), open)
    }

    fn on_touch_down(
        &mut self,
        touch_id: i32,
        surface: Id,
        open: &OpenSurfaces<Id>,
    ) -> Option<SurfaceTarget> {
        let target = classify_surface(&surface, open)?;
        self.touch_surfaces.insert(touch_id, surface);
        Some(target)
    }

    fn on_touch_motion(&self, touch_id: i32, open: &OpenSurfaces<Id>) -> Option<SurfaceTarget> {
        route_touch_event(touch_id, &self.touch_surfaces, open)
    }

    fn on_touch_up(&mut self, touch_id: i32, open: &OpenSurfaces<Id>) -> Option<SurfaceTarget> {
        let target = route_touch_event(touch_id, &self.touch_surfaces, open);
        self.touch_surfaces.remove(&touch_id);
        target
    }

    fn clear_touches(&mut self) {
        self.touch_surfaces.clear();
    }

    fn on_surface_closed(&mut self, surface: &Id) -> bool {
        self.touch_surfaces.retain(|_, tracked| tracked != surface);
        if self.keyboard_focus.as_ref() == Some(surface) {
            self.keyboard_focus = None;
            true
        } else {
            false
        }
    }
}

/// Thin native Wayland platform backend executing [`AppEffect`]s emitted by [`AppCore`].
struct WaylandBackend {
    qh: QueueHandle<WlboardRuntime>,
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor_state: CompositorState,
    shm: Shm,
    layer_shell: Option<LayerShell>,
    xdg_shell: Option<XdgShell>,
    pool: Option<SlotPool>,

    pointer: Option<ThemedPointer>,
    touch: Option<wl_touch::WlTouch>,
    wl_keyboard: Option<wl_keyboard::WlKeyboard>,
    primary_seat: Option<wl_seat::WlSeat>,
    primary_output: Option<wl_output::WlOutput>,

    vk_manager: Option<ZwpVirtualKeyboardManagerV1>,
    input_method_global: Option<ZwpInputMethodV1>,
    input_panel_global: Option<ZwpInputPanelV1>,
    pending_im_show: bool,
    im_offset_x: i32,
    im_lift_y: i32,

    input: InputManager,
    input_initialized: bool,

    renderer: UiRenderer,
    clipboard: ClipboardBridge,
    platform: PlatformHandle,

    kb_surface: Option<KeyboardSurfaceState>,
    settings_surface: Option<ToplevelSurfaceState>,
    editor_surface: Option<ToplevelSurfaceState>,

    kb_drag: Option<KeyboardDragMode>,
    input_tracker: InputSurfaceTracker<ObjectId>,
    physical_keymap: Option<ActiveKeymap>,
    physical_shift_held: bool,
    physical_caps_lock: bool,
    physical_ctrl_held: bool,
    physical_altgr_held: bool,
    physical_group: usize,
}

struct WlboardRuntime {
    core: AppCore,
    backend: WaylandBackend,
    armed_deadline: Option<Instant>,
    timer_token: Option<RegistrationToken>,
    loop_handle: Option<LoopHandle<'static, Self>>,
    shutdown_flag: Arc<AtomicBool>,
}

/// Launch the native Wayland `wlboard` runtime and block with zero idle wakeups until shutdown.
pub fn run_wayland_app(
    options: LaunchOptions,
    shutdown_flag: Arc<AtomicBool>,
    signal_pipe: Option<UnixStream>,
) -> Result<(), WaylandRunError> {
    let conn = Connection::connect_to_env().map_err(|e| {
        WaylandRunError::NoDisplay(format!(
            "Could not connect to Wayland display (is WAYLAND_DISPLAY set?): {e}"
        ))
    })?;

    let (globals, mut event_queue) = registry_queue_init::<WlboardRuntime>(&conn).map_err(|e| {
        WaylandRunError::Runtime(format!("Failed to initialize Wayland registry: {e}"))
    })?;
    let qh = event_queue.handle();

    let registry_state = RegistryState::new(&globals);
    let seat_state = SeatState::new(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let compositor_state = CompositorState::bind(&globals, &qh)
        .map_err(|e| WaylandRunError::Runtime(format!("wl_compositor unavailable: {e}")))?;
    let shm = Shm::bind(&globals, &qh)
        .map_err(|e| WaylandRunError::Runtime(format!("wl_shm unavailable: {e}")))?;

    let layer_shell = LayerShell::bind(&globals, &qh).ok();
    let xdg_shell = XdgShell::bind(&globals, &qh).ok();

    let input_method_global = if options.input_method_mode {
        globals
            .bind::<ZwpInputMethodV1, _, _>(&qh, 1..=1, InputMethodData)
            .ok()
    } else {
        None
    };
    let input_panel_global = if options.input_method_mode {
        globals
            .bind::<ZwpInputPanelV1, _, _>(&qh, 1..=1, InputMethodData)
            .ok()
    } else {
        None
    };

    let active_im_mode =
        options.input_method_mode && input_method_global.is_some() && input_panel_global.is_some();

    if options.input_method_mode && !active_im_mode {
        warn!(
            "Compositor did not advertise zwp_input_method_v1 / zwp_input_panel_v1 — falling back to floating layer-shell mode"
        );
    }
    if !active_im_mode && layer_shell.is_none() {
        return Err(WaylandRunError::LayerShellUnavailable);
    }

    let vk_manager = if !active_im_mode {
        globals
            .bind::<ZwpVirtualKeyboardManagerV1, _, _>(&qh, 1..=1, VirtualKeyboardData)
            .ok()
    } else {
        None
    };

    let display_backend_label = if active_im_mode {
        "Wayland Input Method (Lockscreen / SDDM)".to_owned()
    } else {
        "Wayland (wlr-layer-shell)".to_owned()
    };

    let mut core = AppCore::from_launch_options(
        &options,
        OutputBounds::default(),
        active_im_mode,
        display_backend_label,
    );

    let (platform_tx, platform_rx): (channel::Sender<PlatformEvent>, Channel<PlatformEvent>) =
        channel::channel();
    let platform = PlatformHandle::spawn(
        core.initial_tray_state(),
        core.state.registry.clone(),
        !active_im_mode,
        move |ev| {
            let _ = platform_tx.send(ev);
        },
    );

    let input = if active_im_mode {
        InputManager::for_input_method()
    } else {
        InputManager::auto_select(None, core.state.active_layout())
    };
    core.state.input_backend_status = input.status_detail();

    let backend = WaylandBackend {
        qh: qh.clone(),
        registry_state,
        seat_state,
        output_state,
        compositor_state,
        shm,
        layer_shell,
        xdg_shell,
        pool: None,
        pointer: None,
        touch: None,
        wl_keyboard: None,
        primary_seat: None,
        primary_output: None,
        vk_manager,
        input_method_global,
        input_panel_global,
        pending_im_show: false,
        im_offset_x: 0,
        im_lift_y: 0,
        input,
        input_initialized: active_im_mode,
        renderer: UiRenderer::new(),
        clipboard: ClipboardBridge::new(),
        platform,
        kb_surface: None,
        settings_surface: None,
        editor_surface: None,
        kb_drag: None,
        input_tracker: InputSurfaceTracker::default(),
        physical_keymap: None,
        physical_shift_held: false,
        physical_caps_lock: false,
        physical_ctrl_held: false,
        physical_altgr_held: false,
        physical_group: 0,
    };

    let mut runtime = WlboardRuntime {
        core,
        backend,
        armed_deadline: None,
        timer_token: None,
        loop_handle: None,
        shutdown_flag,
    };

    // Perform an initial Wayland roundtrip so `wl_output` dimensions and `wl_seat` globals
    // are populated BEFORE creating surfaces or binding seats.
    let _ = event_queue.roundtrip(&mut runtime);

    // SCTK `SeatState::new` binds pre-existing `wl_seat` globals synchronously without invoking
    // `SeatHandler::new_seat`. Capture the pre-existing seat immediately so `xdg_toplevel` move/resize
    // and `zwp_virtual_keyboard_v1` work from the very first frame!
    runtime.ensure_primary_seat(&qh);

    if !active_im_mode {
        runtime
            .core
            .state
            .config
            .window
            .clamp_to_output(runtime.core.output_bounds);
        let startup = runtime.core.startup_effects();
        runtime.apply_effects(startup);
    } else {
        info!(
            "wlboard listening in Wayland Input Method mode (output {}x{}, awaiting Lockscreen/SDDM activation)",
            runtime.core.output_bounds.width, runtime.core.output_bounds.height
        );
    }
    let _ = conn.flush();

    let mut event_loop: EventLoop<WlboardRuntime> = EventLoop::try_new().map_err(|e| {
        WaylandRunError::Runtime(format!("Failed creating calloop event loop: {e}"))
    })?;
    let loop_handle = event_loop.handle();
    runtime.loop_handle = Some(loop_handle.clone());

    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| WaylandRunError::Runtime(format!("Failed inserting WaylandSource: {e}")))?;

    loop_handle
        .insert_source(platform_rx, move |event, _, app| {
            if let channel::Event::Msg(ev) = event {
                app.handle_platform_event(ev);
            }
        })
        .map_err(|e| {
            WaylandRunError::Runtime(format!("Failed registering platform event channel: {e}"))
        })?;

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
        runtime.sync_dynamic_timer();
        let _ = conn.flush();
        if let Err(err) = event_loop.dispatch(None, &mut runtime) {
            warn!("Event loop dispatch error: {err}");
            break;
        }
        let _ = conn.flush();
    }

    info!("Shutting down wlboard cleanly — releasing all virtual keys");
    let shutdown = runtime.core.shutdown_effects();
    runtime.apply_effects(shutdown);
    runtime.backend.platform.shutdown();
    runtime.backend.input_method_global = None;
    runtime.backend.input_panel_global = None;
    Ok(())
}

impl WaylandBackend {
    fn map_kb_point(&self, p: Point) -> Point {
        if let Some(ref kb) = self.kb_surface
            && matches!(kb.kind, KeyboardSurfaceKind::InputPanel { .. })
        {
            Point::new(p.x - self.im_offset_x as f32, p.y)
        } else {
            p
        }
    }

    fn release_pool_if_hidden(&mut self) {
        if self.kb_surface.is_none()
            && self.settings_surface.is_none()
            && self.editor_surface.is_none()
        {
            self.pool = None;
        }
    }

    fn open_surfaces(&self) -> OpenSurfaces<ObjectId> {
        OpenSurfaces {
            keyboard: self.kb_surface.as_ref().map(|kb| kb.kind.wl_surface().id()),
            settings: self
                .settings_surface
                .as_ref()
                .map(|s| s.window.wl_surface().id()),
            editor: self
                .editor_surface
                .as_ref()
                .map(|e| e.window.wl_surface().id()),
        }
    }

    fn clear_surface_tracking(&mut self, surface_id: &ObjectId) {
        if self.input_tracker.on_surface_closed(surface_id) {
            self.physical_shift_held = false;
            self.physical_ctrl_held = false;
            self.physical_altgr_held = false;
        }
    }

    fn is_keyboard_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.kb_surface
            .as_ref()
            .is_some_and(|kb| kb.kind.wl_surface() == surface)
    }

    fn is_settings_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.settings_surface
            .as_ref()
            .is_some_and(|s| s.window.wl_surface() == surface)
    }

    fn is_editor_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.editor_surface
            .as_ref()
            .is_some_and(|e| e.window.wl_surface() == surface)
    }

    fn redraw_dirty(&mut self, core: &mut AppCore) {
        self.redraw_keyboard_if_needed(core);
        self.redraw_settings_if_needed(core);
        self.redraw_editor_if_needed(core);
    }

    fn redraw_keyboard_if_needed(&mut self, core: &AppCore) {
        let Some(ref mut kb) = self.kb_surface else {
            return;
        };
        if !kb.configured || !kb.dirty {
            return;
        }
        let geom = core.state.config.window;
        let scale = kb.scale.max(1);
        let kb_phys_w = (geom.width * scale as u32) as i32;
        let kb_phys_h = (geom.height * scale as u32) as i32;

        kb.layout = KeyboardViewLayout::compute(&core.state, geom.width as f32, geom.height as f32);

        let Some(mut pixmap) = Pixmap::new(kb_phys_w as u32, kb_phys_h as u32) else {
            return;
        };
        kb.layout.render(
            &mut self.renderer,
            &mut pixmap,
            &core.state,
            core.hovered_toolbar.as_ref(),
            scale as f32,
        );

        let is_im_panel = matches!(kb.kind, KeyboardSurfaceKind::InputPanel { .. });
        if is_im_panel {
            // Transparent full-width bottom-anchored canvas so the user can drag horizontally and
            // lift upward on Lockscreen/SDDM while all surrounding pixels stay 100% click-through!
            let surf_w = core.output_bounds.width.max(geom.width);
            let max_lift = (core.output_bounds.height / 3).max(40) as i32;
            self.im_lift_y = self.im_lift_y.clamp(0, max_lift);
            self.im_offset_x = self
                .im_offset_x
                .clamp(0, surf_w.saturating_sub(geom.width) as i32);
            let surf_h = geom.height + self.im_lift_y as u32;

            let phys_w = (surf_w * scale as u32) as i32;
            let phys_h = (surf_h * scale as u32) as i32;
            let stride = phys_w * 4;

            let Some(pool) = ensure_shm_pool(
                &mut self.pool,
                &self.shm,
                (stride as usize) * (phys_h as usize) * 2,
            ) else {
                warn!("Failed creating Wayland SHM pool for input-panel keyboard");
                return;
            };
            let Ok((buffer, canvas)) =
                pool.create_buffer(phys_w, phys_h, stride, wl_shm::Format::Argb8888)
            else {
                warn!("Failed allocating Wayland SHM buffer for input-panel keyboard");
                return;
            };
            copy_pixmap_offset_to_argb8888(
                &pixmap,
                canvas,
                phys_w as usize,
                phys_h as usize,
                (self.im_offset_x * scale) as usize,
                0,
            );

            let wl_surf = kb.kind.wl_surface();
            if let Ok(region) = Region::new(&self.compositor_state) {
                region.add(self.im_offset_x, 0, geom.width as i32, geom.height as i32);
                wl_surf.set_input_region(Some(region.wl_region()));
            }
            wl_surf.set_buffer_scale(scale);
            wl_surf.damage_buffer(0, 0, phys_w, phys_h);
            if let Err(err) = buffer.attach_to(wl_surf) {
                warn!("Failed attaching input-panel keyboard buffer: {err}");
                return;
            }
            wl_surf.commit();
            kb.dirty = false;
            return;
        }

        let stride = kb_phys_w * 4;
        let Some(pool) = ensure_shm_pool(
            &mut self.pool,
            &self.shm,
            (stride as usize) * (kb_phys_h as usize) * 2,
        ) else {
            warn!("Failed creating Wayland SHM pool for keyboard");
            return;
        };
        let Ok((buffer, canvas)) =
            pool.create_buffer(kb_phys_w, kb_phys_h, stride, wl_shm::Format::Argb8888)
        else {
            warn!("Failed allocating Wayland SHM buffer for keyboard");
            return;
        };
        copy_pixmap_to_wayland_argb8888(&pixmap, canvas);

        let wl_surf = kb.kind.wl_surface();
        wl_surf.set_buffer_scale(scale);
        wl_surf.damage_buffer(0, 0, kb_phys_w, kb_phys_h);
        if let Err(err) = buffer.attach_to(wl_surf) {
            warn!("Failed attaching keyboard buffer: {err}");
            return;
        }
        wl_surf.commit();
        kb.dirty = false;
    }

    fn redraw_settings_if_needed(&mut self, core: &mut AppCore) {
        let Some(ref mut s) = self.settings_surface else {
            return;
        };
        if !s.configured || !s.dirty {
            return;
        }
        let scale = s.scale.max(1);
        let logical_w = core.settings_view.width.round().max(320.0) as u32;
        let logical_h = core.settings_view.height.round().max(320.0) as u32;
        let phys_w = (logical_w * scale as u32) as i32;
        let phys_h = (logical_h * scale as u32) as i32;
        let stride = phys_w * 4;

        let Some(mut pixmap) = Pixmap::new(phys_w as u32, phys_h as u32) else {
            return;
        };
        core.settings_view
            .render(&mut self.renderer, &mut pixmap, &core.state, scale as f32);

        let Some(pool) = ensure_shm_pool(
            &mut self.pool,
            &self.shm,
            (stride as usize) * (phys_h as usize) * 2,
        ) else {
            warn!("Failed creating Wayland SHM pool for Settings window");
            return;
        };
        let Ok((buffer, canvas)) =
            pool.create_buffer(phys_w, phys_h, stride, wl_shm::Format::Argb8888)
        else {
            warn!("Failed allocating Wayland SHM buffer for Settings window");
            return;
        };
        copy_pixmap_to_wayland_argb8888(&pixmap, canvas);

        let wl_surf = s.window.wl_surface();
        wl_surf.set_buffer_scale(scale);
        wl_surf.damage_buffer(0, 0, phys_w, phys_h);
        if let Err(err) = buffer.attach_to(wl_surf) {
            warn!("Failed attaching Settings buffer: {err}");
            return;
        }
        wl_surf.commit();
        s.dirty = false;
    }

    fn redraw_editor_if_needed(&mut self, core: &mut AppCore) {
        let Some(ref mut e) = self.editor_surface else {
            return;
        };
        if !e.configured || !e.dirty {
            return;
        }
        let scale = e.scale.max(1);
        let logical_w = core.editor_view.width.round().max(640.0) as u32;
        let logical_h = core.editor_view.height.round().max(480.0) as u32;
        let phys_w = (logical_w * scale as u32) as i32;
        let phys_h = (logical_h * scale as u32) as i32;
        let stride = phys_w * 4;

        let Some(mut pixmap) = Pixmap::new(phys_w as u32, phys_h as u32) else {
            return;
        };
        core.editor_view.render(
            &mut self.renderer,
            &mut pixmap,
            &core.state,
            &core.panel_store,
            scale as f32,
        );

        let Some(pool) = ensure_shm_pool(
            &mut self.pool,
            &self.shm,
            (stride as usize) * (phys_h as usize) * 2,
        ) else {
            warn!("Failed creating Wayland SHM pool for Panel Editor");
            return;
        };
        let Ok((buffer, canvas)) =
            pool.create_buffer(phys_w, phys_h, stride, wl_shm::Format::Argb8888)
        else {
            warn!("Failed allocating Wayland SHM buffer for Panel Editor");
            return;
        };
        copy_pixmap_to_wayland_argb8888(&pixmap, canvas);

        let wl_surf = e.window.wl_surface();
        wl_surf.set_buffer_scale(scale);
        wl_surf.damage_buffer(0, 0, phys_w, phys_h);
        if let Err(err) = buffer.attach_to(wl_surf) {
            warn!("Failed attaching Panel Editor buffer: {err}");
            return;
        }
        wl_surf.commit();
        e.dirty = false;
    }
}

impl PlatformBackend for WaylandBackend {
    fn open_windows(&self) -> OpenWindows {
        OpenWindows {
            keyboard: self.kb_surface.is_some(),
            settings: self.settings_surface.is_some(),
            editor: self.editor_surface.is_some(),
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
        if self.kb_surface.is_some() {
            return;
        }
        let qh = self.qh.clone();

        if core.input_method_mode
            && let Some(ref panel_mgr) = self.input_panel_global
        {
            let output = self
                .primary_output
                .clone()
                .or_else(|| self.output_state.outputs().next());
            let Some(out) = output else {
                info!("Deferring input-panel creation until wl_output is announced");
                self.pending_im_show = true;
                return;
            };
            self.pending_im_show = false;

            let max_w = core
                .output_bounds
                .width
                .saturating_sub(24)
                .max(MIN_WINDOW_WIDTH);
            let max_h = ((core.output_bounds.height * 48) / 100)
                .max(240)
                .max(MIN_WINDOW_HEIGHT);
            let im_w = core
                .state
                .config
                .window
                .width
                .clamp(MIN_WINDOW_WIDTH, max_w);
            let im_h = core
                .state
                .config
                .window
                .height
                .clamp(MIN_WINDOW_HEIGHT, max_h);
            core.state.config.window.width = im_w;
            core.state.config.window.height = im_h;
            self.im_offset_x = ((core.output_bounds.width as i32 - im_w as i32) / 2).max(0);
            self.im_lift_y = 0;

            let surface = self.compositor_state.create_surface(&qh);
            let panel_surface = panel_mgr.get_input_panel_surface(&surface, &qh, InputMethodData);
            panel_surface.set_toplevel(&out, ImPanelPosition::CenterBottom as u32);

            let layout = KeyboardViewLayout::compute(&core.state, im_w as f32, im_h as f32);
            self.kb_surface = Some(KeyboardSurfaceState {
                kind: KeyboardSurfaceKind::InputPanel {
                    surface,
                    panel_surface,
                },
                configured: true,
                scale: 1,
                dirty: true,
                layout,
            });
            core.state.visible = true;
            // Attach SHM buffer + click-through input_region and commit ONCE atomically.
            self.redraw_keyboard_if_needed(core);
            info!("Committed draggable input-panel surface ({im_w}x{im_h}) at CenterBottom");
            return;
        }

        core.state.config.window.clamp_to_output(core.output_bounds);
        let geom = core.state.config.window;

        let Some(ref layer_shell) = self.layer_shell else {
            return;
        };
        let surface = self.compositor_state.create_surface(&qh);
        let layer =
            layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("wlboard"), None);
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_exclusive_zone(-1);
        layer.set_size(geom.width, geom.height);
        layer.set_margin(geom.y, 0, 0, geom.x);
        layer.commit();

        let layout =
            KeyboardViewLayout::compute(&core.state, geom.width as f32, geom.height as f32);
        self.kb_surface = Some(KeyboardSurfaceState {
            kind: KeyboardSurfaceKind::Layer(layer),
            configured: false,
            scale: 1,
            dirty: true,
            layout,
        });
        let effects = core.on_keyboard_opened();
        execute_effects(core, self, effects);
    }

    fn hide_keyboard(&mut self, core: &mut AppCore) {
        self.pending_im_show = false;
        self.kb_drag = None;
        let effects = core.on_keyboard_closed();
        // Release all held keys before tearing down the surface/input-panel.
        execute_effects(core, self, effects);
        if let Some(kb) = self.kb_surface.take() {
            self.clear_surface_tracking(&kb.kind.wl_surface().id());
            if let KeyboardSurfaceKind::InputPanel {
                surface,
                panel_surface,
            } = kb.kind
            {
                surface.attach(None, 0, 0);
                surface.commit();
                drop(panel_surface);
                surface.destroy();
            }
        }
        self.release_pool_if_hidden();
    }

    fn open_settings(&mut self, core: &mut AppCore) {
        if self.settings_surface.is_some() {
            return;
        }
        let Some(ref xdg_shell) = self.xdg_shell else {
            return;
        };
        let _ = core.prepare_open_settings();
        let qh = self.qh.clone();

        let surface = self.compositor_state.create_surface(&qh);
        let window = xdg_shell.create_window(surface, WindowDecorations::None, &qh);
        window.set_title("Customize wlboard");
        window.set_app_id("io.github.olekkut.wlboard");
        window.set_min_size(Some((640, 540)));
        window.commit();

        self.settings_surface = Some(ToplevelSurfaceState {
            window,
            configured: false,
            scale: 1,
            dirty: true,
        });
        let effects = core.on_settings_opened();
        execute_effects(core, self, effects);
    }

    fn close_settings(&mut self, core: &mut AppCore) {
        if let Some(s) = self.settings_surface.take() {
            self.clear_surface_tracking(&s.window.wl_surface().id());
        }
        let effects = core.on_settings_closed();
        execute_effects(core, self, effects);
        self.release_pool_if_hidden();
    }

    fn open_editor(&mut self, core: &mut AppCore) {
        if self.editor_surface.is_some() {
            return;
        }
        let Some(ref xdg_shell) = self.xdg_shell else {
            return;
        };
        let _ = core.prepare_open_editor();
        let qh = self.qh.clone();

        let surface = self.compositor_state.create_surface(&qh);
        let window = xdg_shell.create_window(surface, WindowDecorations::None, &qh);
        window.set_title("wlboard Panel Editor");
        window.set_app_id("io.github.olekkut.wlboard");
        window.set_min_size(Some((780, 500)));
        window.commit();

        self.editor_surface = Some(ToplevelSurfaceState {
            window,
            configured: false,
            scale: 1,
            dirty: true,
        });
        let effects = core.on_editor_opened();
        execute_effects(core, self, effects);
    }

    fn close_editor(&mut self, core: &mut AppCore) {
        if let Some(e) = self.editor_surface.take() {
            self.clear_surface_tracking(&e.window.wl_surface().id());
        }
        let effects = core.on_editor_closed(Instant::now());
        execute_effects(core, self, effects);
        self.release_pool_if_hidden();
    }

    fn mark_dirty(&mut self, target: SurfaceTarget) {
        match target {
            SurfaceTarget::Keyboard => {
                if let Some(ref mut kb) = self.kb_surface {
                    kb.dirty = true;
                }
            }
            SurfaceTarget::Settings => {
                if let Some(ref mut s) = self.settings_surface {
                    s.dirty = true;
                }
            }
            SurfaceTarget::Editor => {
                if let Some(ref mut e) = self.editor_surface {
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

impl WlboardRuntime {
    fn apply_effects(&mut self, effects: Vec<AppEffect>) {
        execute_effects(&mut self.core, &mut self.backend, effects);
    }

    fn apply_and_redraw(&mut self, effects: Vec<AppEffect>) {
        execute_effects(&mut self.core, &mut self.backend, effects);
        self.backend.redraw_dirty(&mut self.core);
    }

    fn ensure_primary_seat(&mut self, qh: &QueueHandle<Self>) {
        if self.backend.primary_seat.is_none()
            && let Some(seat) = self.backend.seat_state.seats().next()
        {
            self.backend.primary_seat = Some(seat.clone());
        }
        if !self.backend.input_initialized
            && let Some(seat) = self.backend.primary_seat.clone()
        {
            self.backend.input_initialized = true;
            if let Some(ref mgr) = self.backend.vk_manager {
                let vk = mgr.create_virtual_keyboard(&seat, qh, VirtualKeyboardData);
                self.backend.input =
                    InputManager::auto_select(Some(vk), self.core.state.active_layout());
                self.core.state.input_backend_status = self.backend.input.status_detail();
                self.backend.mark_dirty(SurfaceTarget::Settings);
            }
        }
    }

    fn resolve_seat(&mut self, qh: &QueueHandle<Self>) -> Option<wl_seat::WlSeat> {
        if self.backend.primary_seat.is_none() {
            self.ensure_primary_seat(qh);
        }
        self.backend
            .primary_seat
            .clone()
            .or_else(|| self.backend.seat_state.seats().next())
    }

    /// Arm or disarm the single one-shot `calloop::Timer` strictly when needed
    /// (active key repeat, debounced config save, or held-key stuck watchdog).
    /// When idle, zero timers are armed so `epoll_pwait` generates **0 wakeups/sec**.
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

    fn clamp_floating_keyboard_to_output(&mut self) {
        if self.core.input_method_mode {
            return;
        }
        let prev = self.core.state.config.window;
        self.core
            .state
            .config
            .window
            .clamp_to_output(self.core.output_bounds);
        let next = self.core.state.config.window;
        if next != prev {
            if let Some(ref mut kb) = self.backend.kb_surface
                && let KeyboardSurfaceKind::Layer(ref layer) = kb.kind
            {
                layer.set_size(next.width, next.height);
                layer.set_margin(next.y, 0, 0, next.x);
                kb.dirty = true;
                layer.commit();
            }
            self.core.mark_config_dirty(Instant::now());
            self.backend.redraw_keyboard_if_needed(&self.core);
        }
    }

    fn handle_platform_event(&mut self, ev: PlatformEvent) {
        let open = self.backend.open_windows();
        let effects = self.core.handle_platform_event(ev, open, Instant::now());
        self.apply_and_redraw(effects);
    }

    fn handle_kb_press(&mut self, contact: ContactId, raw_p: Point, right_click: bool) {
        let p = self.backend.map_kb_point(raw_p);
        let hit = self
            .backend
            .kb_surface
            .as_ref()
            .and_then(|kb| kb.layout.hit_test(p));
        let Some(hit) = hit else {
            return;
        };

        match hit {
            KeyboardHit::Resize(edge) => {
                if contact == ContactId::Pointer {
                    self.backend.kb_drag = Some(KeyboardDragMode::Resize {
                        edge,
                        anchor_local: p,
                        start_geom: self.core.state.config.window,
                        start_im_offset_x: self.backend.im_offset_x,
                        pending_frame: false,
                    });
                }
            }
            KeyboardHit::DragHeader => {
                self.backend.kb_drag = Some(KeyboardDragMode::Move {
                    anchor_local: p,
                    pending_frame: false,
                });
            }
            other => {
                let open = self.backend.open_windows();
                let physical_ctrl = self.backend.physical_ctrl_held;
                let effects = {
                    let Some(ref kb) = self.backend.kb_surface else {
                        return;
                    };
                    self.core.handle_keyboard_hit(
                        other,
                        &kb.layout,
                        KeyboardHitContext {
                            contact,
                            right_click,
                            physical_ctrl,
                            open,
                            now: Instant::now(),
                        },
                        || self.backend.clipboard.paste(),
                    )
                };
                self.apply_and_redraw(effects);
            }
        }
    }

    fn handle_kb_release(&mut self, contact: ContactId) {
        let was_dragging = self.backend.kb_drag.take().is_some();
        let effects = self
            .core
            .handle_keyboard_release(contact, was_dragging, Instant::now());
        self.apply_and_redraw(effects);
    }

    fn handle_kb_motion(&mut self, raw_p: Point, conn: &Connection, qh: &QueueHandle<Self>) {
        let p = self.backend.map_kb_point(raw_p);
        if let Some(drag) = self.backend.kb_drag {
            match drag {
                KeyboardDragMode::Move {
                    anchor_local,
                    pending_frame,
                } => {
                    if pending_frame {
                        return;
                    }
                    let dx = (p.x - anchor_local.x).round() as i32;
                    let dy = (p.y - anchor_local.y).round() as i32;
                    if dx != 0 || dy != 0 {
                        if self.core.input_method_mode {
                            let max_x = self
                                .core
                                .output_bounds
                                .width
                                .saturating_sub(self.core.state.config.window.width)
                                as i32;
                            let max_lift = (self.core.output_bounds.height / 3).max(40) as i32;
                            let next_x = (self.backend.im_offset_x + dx).clamp(0, max_x.max(0));
                            let next_lift = (self.backend.im_lift_y - dy).clamp(0, max_lift);
                            if next_x != self.backend.im_offset_x
                                || next_lift != self.backend.im_lift_y
                            {
                                self.backend.im_offset_x = next_x;
                                self.backend.im_lift_y = next_lift;
                                if let Some(ref mut kb) = self.backend.kb_surface {
                                    let surf = kb.kind.wl_surface().clone();
                                    surf.frame(qh, FrameCallbackData(surf.clone()));
                                    kb.dirty = true;
                                }
                                self.backend.kb_drag = Some(KeyboardDragMode::Move {
                                    anchor_local,
                                    pending_frame: true,
                                });
                                self.backend.redraw_keyboard_if_needed(&self.core);
                            }
                            return;
                        }

                        let next = clamp_move(
                            self.core.state.config.window,
                            dx,
                            dy,
                            self.core.output_bounds,
                        );
                        self.core.state.config.window = next;
                        if let Some(ref kb) = self.backend.kb_surface
                            && let KeyboardSurfaceKind::Layer(ref layer) = kb.kind
                        {
                            layer.set_margin(next.y, 0, 0, next.x);
                            let surf = layer.wl_surface();
                            surf.frame(qh, FrameCallbackData(surf.clone()));
                            layer.commit();
                        }
                        self.backend.kb_drag = Some(KeyboardDragMode::Move {
                            anchor_local,
                            pending_frame: true,
                        });
                        self.core.mark_config_dirty(Instant::now());
                    }
                    return;
                }
                KeyboardDragMode::Resize {
                    edge,
                    anchor_local,
                    start_geom,
                    start_im_offset_x,
                    pending_frame,
                } => {
                    if pending_frame && (edge.moves_left() || edge.moves_top()) {
                        return;
                    }
                    let dx = (p.x - anchor_local.x).round() as i32;
                    let dy = (p.y - anchor_local.y).round() as i32;

                    if self.core.input_method_mode {
                        let max_w = self
                            .core
                            .output_bounds
                            .width
                            .saturating_sub(16)
                            .max(MIN_WINDOW_WIDTH);
                        let max_h = ((self.core.output_bounds.height * 52) / 100)
                            .max(240)
                            .max(MIN_WINDOW_HEIGHT);
                        let mut new_w = start_geom.width as i32;
                        let mut new_h = start_geom.height as i32;
                        let mut new_x = start_im_offset_x;
                        if edge.moves_right() {
                            new_w = (start_geom.width as i32 + dx)
                                .clamp(MIN_WINDOW_WIDTH as i32, max_w as i32);
                        } else if edge.moves_left() {
                            let cur_w = self.core.state.config.window.width as i32;
                            new_w = (cur_w - dx).clamp(MIN_WINDOW_WIDTH as i32, max_w as i32);
                            let applied_dx = cur_w - new_w;
                            new_x = (self.backend.im_offset_x + applied_dx).clamp(
                                0,
                                self.core.output_bounds.width.saturating_sub(new_w as u32) as i32,
                            );
                        }
                        if edge.moves_bottom() {
                            new_h = (start_geom.height as i32 + dy)
                                .clamp(MIN_WINDOW_HEIGHT as i32, max_h as i32);
                        } else if edge.moves_top() {
                            let cur_h = self.core.state.config.window.height as i32;
                            new_h = (cur_h - dy).clamp(MIN_WINDOW_HEIGHT as i32, max_h as i32);
                        }
                        if new_w as u32 != self.core.state.config.window.width
                            || new_h as u32 != self.core.state.config.window.height
                            || new_x != self.backend.im_offset_x
                        {
                            self.core.state.config.window.width = new_w as u32;
                            self.core.state.config.window.height = new_h as u32;
                            self.backend.im_offset_x = new_x;
                            if let Some(ref mut kb) = self.backend.kb_surface {
                                let surf = kb.kind.wl_surface().clone();
                                surf.frame(qh, FrameCallbackData(surf.clone()));
                                kb.dirty = true;
                            }
                            self.backend.kb_drag = Some(KeyboardDragMode::Resize {
                                edge,
                                anchor_local,
                                start_geom,
                                start_im_offset_x,
                                pending_frame: true,
                            });
                            self.core.mark_config_dirty(Instant::now());
                            self.backend.redraw_keyboard_if_needed(&self.core);
                        }
                        return;
                    }

                    let base = if edge.moves_left() || edge.moves_top() {
                        self.core.state.config.window
                    } else {
                        start_geom
                    };
                    let next = apply_resize(base, edge, dx, dy, self.core.output_bounds);
                    if next != self.core.state.config.window {
                        self.core.state.config.window = next;
                        if let Some(ref mut kb) = self.backend.kb_surface
                            && let KeyboardSurfaceKind::Layer(ref layer) = kb.kind
                        {
                            layer.set_size(next.width, next.height);
                            layer.set_margin(next.y, 0, 0, next.x);
                            let surf = layer.wl_surface();
                            surf.frame(qh, FrameCallbackData(surf.clone()));
                            kb.dirty = true;
                            layer.commit();
                        }
                        self.backend.kb_drag = Some(KeyboardDragMode::Resize {
                            edge,
                            anchor_local,
                            start_geom,
                            start_im_offset_x,
                            pending_frame: true,
                        });
                        self.core.mark_config_dirty(Instant::now());
                        self.backend.redraw_keyboard_if_needed(&self.core);
                    }
                    return;
                }
            }
        }

        let hit = self
            .backend
            .kb_surface
            .as_ref()
            .and_then(|kb| kb.layout.hit_test(p));
        let cursor = match hit {
            Some(KeyboardHit::Resize(ResizeEdge::North | ResizeEdge::South)) => {
                CursorIcon::NsResize
            }
            Some(KeyboardHit::Resize(ResizeEdge::East | ResizeEdge::West)) => CursorIcon::EwResize,
            Some(KeyboardHit::Resize(ResizeEdge::NorthWest | ResizeEdge::SouthEast)) => {
                CursorIcon::NwseResize
            }
            Some(KeyboardHit::Resize(ResizeEdge::NorthEast | ResizeEdge::SouthWest)) => {
                CursorIcon::NeswResize
            }
            Some(KeyboardHit::DragHeader) => CursorIcon::Grab,
            Some(_) => CursorIcon::Pointer,
            None => CursorIcon::Default,
        };
        if let Some(ref ptr) = self.backend.pointer {
            let _ = ptr.set_cursor(conn, cursor);
        }

        let effects = if let Some(ref kb) = self.backend.kb_surface {
            self.core.update_keyboard_hover(hit.as_ref(), &kb.layout)
        } else {
            Vec::new()
        };
        self.apply_and_redraw(effects);
    }
}

fn ensure_shm_pool<'a>(
    pool: &'a mut Option<SlotPool>,
    shm: &Shm,
    min_bytes: usize,
) -> Option<&'a mut SlotPool> {
    if pool.is_none() {
        let initial = min_bytes.max(1280 * 512 * 4);
        *pool = SlotPool::new(initial, shm).ok();
    }
    pool.as_mut()
}

fn detect_window_resize_edge(p: Point, w: f32, h: f32) -> Option<(XdgResizeEdge, CursorIcon)> {
    let b = TOPLEVEL_RESIZE_BORDER;
    let left = p.x <= b;
    let right = p.x >= w - b;
    let top = p.y <= b;
    let bottom = p.y >= h - b;
    match (top, bottom, left, right) {
        (true, _, true, _) => Some((XdgResizeEdge::TopLeft, CursorIcon::NwseResize)),
        (true, _, _, true) => Some((XdgResizeEdge::TopRight, CursorIcon::NeswResize)),
        (_, true, true, _) => Some((XdgResizeEdge::BottomLeft, CursorIcon::NeswResize)),
        (_, true, _, true) => Some((XdgResizeEdge::BottomRight, CursorIcon::NwseResize)),
        (true, _, _, _) => Some((XdgResizeEdge::Top, CursorIcon::NsResize)),
        (_, true, _, _) => Some((XdgResizeEdge::Bottom, CursorIcon::NsResize)),
        (_, _, true, _) => Some((XdgResizeEdge::Left, CursorIcon::EwResize)),
        (_, _, _, true) => Some((XdgResizeEdge::Right, CursorIcon::EwResize)),
        _ => None,
    }
}

// --- Wayland & SCTK Handler Implementations ---

impl CompositorHandler for WlboardRuntime {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(ref mut kb) = self.backend.kb_surface
            && kb.kind.wl_surface() == surface
        {
            kb.scale = new_factor.max(1);
            kb.dirty = true;
            self.backend.redraw_keyboard_if_needed(&self.core);
        }
        if let Some(ref mut s) = self.backend.settings_surface
            && s.window.wl_surface() == surface
        {
            s.scale = new_factor.max(1);
            s.dirty = true;
            self.backend.redraw_settings_if_needed(&mut self.core);
        }
        if let Some(ref mut e) = self.backend.editor_surface
            && e.window.wl_surface() == surface
        {
            e.scale = new_factor.max(1);
            e.dirty = true;
            self.backend.redraw_editor_if_needed(&mut self.core);
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        if self.backend.is_keyboard_surface(surface)
            && let Some(ref mut drag) = self.backend.kb_drag
        {
            match drag {
                KeyboardDragMode::Move { pending_frame, .. }
                | KeyboardDragMode::Resize { pending_frame, .. } => {
                    *pending_frame = false;
                }
            }
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if let Some(info) = self.backend.output_state.info(output)
            && let Some((w, h)) = info.logical_size
            && w > 0
            && h > 0
        {
            self.core.output_bounds = OutputBounds {
                width: w as u32,
                height: h as u32,
            };
            self.clamp_floating_keyboard_to_output();
        }
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WlboardRuntime {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.backend.output_state
    }

    fn new_output(
        &mut self,
        conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.backend.primary_output.is_none() {
            self.backend.primary_output = Some(output.clone());
        }
        if let Some(info) = self.backend.output_state.info(&output)
            && let Some((w, h)) = info.logical_size
            && w > 0
            && h > 0
        {
            self.core.output_bounds = OutputBounds {
                width: w as u32,
                height: h as u32,
            };
        }
        self.clamp_floating_keyboard_to_output();
        if self.core.input_method_mode
            && self.backend.pending_im_show
            && self.backend.kb_surface.is_none()
        {
            self.backend.show_keyboard(&mut self.core);
            let _ = conn.flush();
        }
    }

    fn update_output(
        &mut self,
        conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.backend.primary_output.is_none() {
            self.backend.primary_output = Some(output.clone());
        }
        if let Some(info) = self.backend.output_state.info(&output)
            && let Some((w, h)) = info.logical_size
            && w > 0
            && h > 0
        {
            self.core.output_bounds = OutputBounds {
                width: w as u32,
                height: h as u32,
            };
        }
        self.clamp_floating_keyboard_to_output();
        if self.core.input_method_mode
            && self.backend.pending_im_show
            && self.backend.kb_surface.is_none()
        {
            self.backend.show_keyboard(&mut self.core);
            let _ = conn.flush();
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.backend.primary_output.as_ref() == Some(&output) {
            self.backend.primary_output =
                self.backend.output_state.outputs().find(|o| o != &output);
        }
    }
}

impl LayerShellHandler for WlboardRuntime {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.backend.hide_keyboard(&mut self.core);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        if configure.new_size.0 >= MIN_WINDOW_WIDTH {
            self.core.state.config.window.width = configure.new_size.0;
        }
        if configure.new_size.1 >= MIN_WINDOW_HEIGHT {
            self.core.state.config.window.height = configure.new_size.1;
        }
        if let Some(ref mut kb) = self.backend.kb_surface {
            kb.configured = true;
            kb.dirty = true;
        }
        self.backend.redraw_keyboard_if_needed(&self.core);
    }
}

impl WindowHandler for WlboardRuntime {
    fn request_close(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, window: &Window) {
        if self
            .backend
            .settings_surface
            .as_ref()
            .is_some_and(|s| s.window.wl_surface() == window.wl_surface())
        {
            self.backend.close_settings(&mut self.core);
        } else if self
            .backend
            .editor_surface
            .as_ref()
            .is_some_and(|e| e.window.wl_surface() == window.wl_surface())
        {
            self.backend.close_editor(&mut self.core);
        }
        self.backend.redraw_dirty(&mut self.core);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        if self
            .backend
            .settings_surface
            .as_ref()
            .is_some_and(|s| s.window.wl_surface() == window.wl_surface())
        {
            if let Some(w) = configure.new_size.0 {
                self.core.settings_view.width = (w.get() as f32).max(640.0);
            }
            if let Some(h) = configure.new_size.1 {
                self.core.settings_view.height = (h.get() as f32).max(540.0);
            }
            if let Some(ref mut s) = self.backend.settings_surface {
                s.configured = true;
                s.dirty = true;
            }
            self.backend.redraw_settings_if_needed(&mut self.core);
        } else if self
            .backend
            .editor_surface
            .as_ref()
            .is_some_and(|e| e.window.wl_surface() == window.wl_surface())
        {
            if let Some(w) = configure.new_size.0 {
                self.core.editor_view.width = (w.get() as f32).max(780.0);
            }
            if let Some(h) = configure.new_size.1 {
                self.core.editor_view.height = (h.get() as f32).max(500.0);
            }
            if let Some(ref mut e) = self.backend.editor_surface {
                e.configured = true;
                e.dirty = true;
            }
            self.backend.redraw_editor_if_needed(&mut self.core);
        }
    }
}

impl SeatHandler for WlboardRuntime {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.backend.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.backend.primary_seat.is_none() {
            self.backend.primary_seat = Some(seat.clone());
        }
        if !self.backend.input_initialized {
            self.backend.input_initialized = true;
            if let Some(ref mgr) = self.backend.vk_manager {
                let vk = mgr.create_virtual_keyboard(&seat, qh, VirtualKeyboardData);
                self.backend.input =
                    InputManager::auto_select(Some(vk), self.core.state.active_layout());
                self.core.state.input_backend_status = self.backend.input.status_detail();
                self.backend.mark_dirty(SurfaceTarget::Settings);
            }
        }
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if self.backend.primary_seat.is_none() {
            self.backend.primary_seat = Some(seat.clone());
            self.ensure_primary_seat(qh);
        }
        if capability == Capability::Pointer && self.backend.pointer.is_none() {
            let cursor_surface = self.backend.compositor_state.create_surface(qh);
            if let Ok(ptr) = self.backend.seat_state.get_pointer_with_theme::<Self, ()>(
                qh,
                &seat,
                self.backend.shm.wl_shm(),
                cursor_surface,
                ThemeSpec::default(),
            ) {
                self.backend.pointer = Some(ptr);
            }
        }
        if capability == Capability::Touch
            && self.backend.touch.is_none()
            && let Ok(t) = self.backend.seat_state.get_touch(qh, &seat)
        {
            self.backend.touch = Some(t);
        }
        if capability == Capability::Keyboard && self.backend.wl_keyboard.is_none() {
            let kbd = seat.get_keyboard(qh, RawKeyboardData);
            self.backend.wl_keyboard = Some(kbd);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            self.backend.pointer = None;
        }
        if capability == Capability::Touch
            && let Some(t) = self.backend.touch.take()
        {
            self.backend.input_tracker.clear_touches();
            t.release();
        }
        if capability == Capability::Keyboard
            && let Some(k) = self.backend.wl_keyboard.take()
        {
            self.backend.input_tracker.clear_keyboard_focus();
            self.backend.physical_keymap = None;
            self.backend.physical_shift_held = false;
            self.backend.physical_caps_lock = false;
            self.backend.physical_ctrl_held = false;
            self.backend.physical_altgr_held = false;
            self.backend.physical_group = 0;
            k.release();
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {
    }
}

impl PointerHandler for WlboardRuntime {
    fn pointer_frame(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for ev in events {
            let p = Point::new(ev.position.0 as f32, ev.position.1 as f32);
            if self.backend.is_keyboard_surface(&ev.surface) {
                match ev.kind {
                    PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                        self.handle_kb_motion(p, conn, qh);
                    }
                    PointerEventKind::Leave { .. } => {
                        if self.backend.kb_drag.is_none() {
                            let effects = self.core.handle_keyboard_leave(Instant::now());
                            self.apply_and_redraw(effects);
                        }
                    }
                    PointerEventKind::Press { button, .. }
                        if button == BTN_LEFT || button == BTN_RIGHT =>
                    {
                        self.handle_kb_press(ContactId::Pointer, p, button == BTN_RIGHT);
                    }
                    PointerEventKind::Release { button, .. }
                        if button == BTN_LEFT || button == BTN_RIGHT =>
                    {
                        self.handle_kb_release(ContactId::Pointer);
                    }
                    _ => {}
                }
            } else if self.backend.is_settings_surface(&ev.surface) {
                match ev.kind {
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                        if let Some(ref ptr) = self.backend.pointer {
                            let cursor = if let Some((_, c)) = detect_window_resize_edge(
                                p,
                                self.core.settings_view.width,
                                self.core.settings_view.height,
                            ) {
                                c
                            } else if self.core.settings_view.is_header_drag_area(p) {
                                CursorIcon::Grab
                            } else {
                                CursorIcon::Default
                            };
                            let _ = ptr.set_cursor(conn, cursor);
                        }
                        if matches!(ev.kind, PointerEventKind::Motion { .. }) {
                            let effects = self.core.settings_pointer_motion(p, Instant::now());
                            self.apply_and_redraw(effects);
                        }
                    }
                    PointerEventKind::Press { button, serial, .. } if button == BTN_LEFT => {
                        if let Some((edge, _)) = detect_window_resize_edge(
                            p,
                            self.core.settings_view.width,
                            self.core.settings_view.height,
                        ) && let Some(seat) = self.resolve_seat(qh)
                            && let Some(ref s) = self.backend.settings_surface
                        {
                            s.window.resize(&seat, serial, edge);
                            let _ = conn.flush();
                            continue;
                        }
                        let outcome = self.core.settings_pointer_down(p, Instant::now());
                        if outcome.start_window_move
                            && let Some(seat) = self.resolve_seat(qh)
                            && let Some(ref s) = self.backend.settings_surface
                        {
                            s.window.move_(&seat, serial);
                            let _ = conn.flush();
                        }
                        self.apply_and_redraw(outcome.effects);
                    }
                    PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                        self.core.settings_pointer_up();
                    }
                    _ => {}
                }
            } else if self.backend.is_editor_surface(&ev.surface) {
                match ev.kind {
                    PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                        if let Some(ref ptr) = self.backend.pointer {
                            let cursor = if let Some((_, c)) = detect_window_resize_edge(
                                p,
                                self.core.editor_view.width,
                                self.core.editor_view.height,
                            ) {
                                c
                            } else if self.core.editor_view.is_header_drag_area(p) {
                                CursorIcon::Grab
                            } else {
                                CursorIcon::Default
                            };
                            let _ = ptr.set_cursor(conn, cursor);
                        }
                        if matches!(ev.kind, PointerEventKind::Motion { .. }) {
                            let effects = self.core.editor_pointer_motion(p, Instant::now());
                            self.apply_and_redraw(effects);
                        }
                    }
                    PointerEventKind::Press { button, serial, .. } if button == BTN_LEFT => {
                        if let Some((edge, _)) = detect_window_resize_edge(
                            p,
                            self.core.editor_view.width,
                            self.core.editor_view.height,
                        ) && let Some(seat) = self.resolve_seat(qh)
                            && let Some(ref e) = self.backend.editor_surface
                        {
                            e.window.resize(&seat, serial, edge);
                            let _ = conn.flush();
                            continue;
                        }
                        let outcome = self.core.editor_pointer_down(p, Instant::now());
                        if outcome.start_window_move
                            && let Some(seat) = self.resolve_seat(qh)
                            && let Some(ref e) = self.backend.editor_surface
                        {
                            e.window.move_(&seat, serial);
                            let _ = conn.flush();
                        }
                        self.apply_and_redraw(outcome.effects);
                    }
                    PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                        let effects = self.core.editor_pointer_up(Instant::now());
                        self.apply_and_redraw(effects);
                    }
                    _ => {}
                }
            }
        }
    }
}

impl TouchHandler for WlboardRuntime {
    fn down(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        serial: u32,
        _time: u32,
        surface: wl_surface::WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        let p = Point::new(position.0 as f32, position.1 as f32);
        let open = self.backend.open_surfaces();
        let Some(target) = self
            .backend
            .input_tracker
            .on_touch_down(id, surface.id(), &open)
        else {
            return;
        };
        match target {
            SurfaceTarget::Keyboard => {
                self.handle_kb_press(ContactId::Touch(id), p, false);
            }
            SurfaceTarget::Settings => {
                let outcome = self.core.settings_pointer_down(p, Instant::now());
                if outcome.start_window_move
                    && let Some(seat) = self.resolve_seat(qh)
                    && let Some(ref s) = self.backend.settings_surface
                {
                    s.window.move_(&seat, serial);
                    let _ = conn.flush();
                }
                self.apply_and_redraw(outcome.effects);
            }
            SurfaceTarget::Editor => {
                let outcome = self.core.editor_pointer_down(p, Instant::now());
                if outcome.start_window_move
                    && let Some(seat) = self.resolve_seat(qh)
                    && let Some(ref e) = self.backend.editor_surface
                {
                    e.window.move_(&seat, serial);
                    let _ = conn.flush();
                }
                self.apply_and_redraw(outcome.effects);
            }
        }
    }

    fn up(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _serial: u32,
        _time: u32,
        id: i32,
    ) {
        let open = self.backend.open_surfaces();
        match self.backend.input_tracker.on_touch_up(id, &open) {
            Some(SurfaceTarget::Keyboard) => {
                self.handle_kb_release(ContactId::Touch(id));
            }
            Some(SurfaceTarget::Settings) => {
                self.core.settings_pointer_up();
            }
            Some(SurfaceTarget::Editor) => {
                let effects = self.core.editor_pointer_up(Instant::now());
                self.apply_and_redraw(effects);
            }
            None => {}
        }
    }

    fn motion(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _time: u32,
        id: i32,
        position: (f64, f64),
    ) {
        let p = Point::new(position.0 as f32, position.1 as f32);
        let open = self.backend.open_surfaces();
        match self.backend.input_tracker.on_touch_motion(id, &open) {
            Some(SurfaceTarget::Keyboard) => {
                if self.backend.kb_drag.is_some() {
                    self.handle_kb_motion(p, conn, qh);
                }
            }
            Some(SurfaceTarget::Settings) => {
                let effects = self.core.settings_pointer_motion(p, Instant::now());
                self.apply_and_redraw(effects);
            }
            Some(SurfaceTarget::Editor) => {
                let effects = self.core.editor_pointer_motion(p, Instant::now());
                self.apply_and_redraw(effects);
            }
            None => {}
        }
    }

    fn shape(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _id: i32,
        _major: f64,
        _minor: f64,
    ) {
    }

    fn orientation(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _id: i32,
        _orientation: f64,
    ) {
    }

    fn cancel(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _touch: &wl_touch::WlTouch) {
        self.backend.input_tracker.clear_touches();
        self.backend.kb_drag = None;
        let effects = self.core.cancel_all_interactions();
        self.apply_and_redraw(effects);
    }
}

impl ShmHandler for WlboardRuntime {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.backend.shm
    }
}

impl ProvidesRegistryState for WlboardRuntime {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.backend.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

struct RawKeyboardData;
struct VirtualKeyboardData;
struct InputMethodData;

impl Dispatch2<wl_keyboard::WlKeyboard, WlboardRuntime> for RawKeyboardData {
    fn event(
        &self,
        state: &mut WlboardRuntime,
        _proxy: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _conn: &Connection,
        _qh: &QueueHandle<WlboardRuntime>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                if matches!(
                    format,
                    wayland_client::WEnum::Value(wl_keyboard::KeymapFormat::XkbV1)
                ) && size > 0
                {
                    let max_bytes = u64::from(size.min(4 * 1024 * 1024));
                    let mut buf = Vec::new();
                    let mut file = std::fs::File::from(fd);
                    if file.by_ref().take(max_bytes).read_to_end(&mut buf).is_ok() {
                        let text = String::from_utf8_lossy(&buf);
                        let mut keymap = ActiveKeymap::from_xkb_keymap(text.trim_end_matches('\0'));
                        if !keymap.is_empty() {
                            keymap.set_active_group(state.backend.physical_group);
                            state.backend.input.set_system_keymap(keymap.clone());
                            state.backend.physical_keymap = Some(keymap);
                            debug!("Loaded active Wayland XKB keymap ({size} bytes)");
                        }
                    }
                }
            }
            wl_keyboard::Event::Enter { surface, .. } => {
                state.backend.input_tracker.on_keyboard_enter(surface.id());
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                if state.backend.input_tracker.on_keyboard_leave(&surface.id()) {
                    state.backend.physical_shift_held = false;
                    state.backend.physical_ctrl_held = false;
                    state.backend.physical_altgr_held = false;
                }
                if state.backend.is_editor_surface(&surface) {
                    let effects = state.core.editor_focus_out(Instant::now());
                    state.apply_and_redraw(effects);
                }
            }
            wl_keyboard::Event::Key {
                key,
                state: wl_state,
                ..
            } => {
                let pressed = matches!(
                    wl_state,
                    wayland_client::WEnum::Value(wl_keyboard::KeyState::Pressed)
                );
                let kc = KeyCode(key as u16);
                if kc == KeyCode::LEFTSHIFT || kc == KeyCode::RIGHTSHIFT {
                    state.backend.physical_shift_held = pressed;
                    return;
                }
                if kc == KeyCode::LEFTCTRL || kc == KeyCode::RIGHTCTRL {
                    state.backend.physical_ctrl_held = pressed;
                    return;
                }
                if kc == KeyCode::RIGHTALT {
                    state.backend.physical_altgr_held = pressed;
                    return;
                }
                if pressed {
                    let open = state.backend.open_surfaces();
                    let Some(target) = state.backend.input_tracker.keyboard_target(&open) else {
                        return;
                    };
                    let text = KeyText::from_keymap(
                        state.backend.physical_keymap.as_ref(),
                        kc,
                        state.backend.physical_shift_held,
                        state.backend.physical_caps_lock,
                        state.backend.physical_altgr_held,
                    );
                    let now = Instant::now();
                    let effects = match target {
                        KeyboardInputTarget::Editor => state.core.handle_editor_key_event(
                            kc,
                            state.backend.physical_shift_held,
                            state.backend.physical_ctrl_held,
                            text,
                            now,
                            || state.backend.clipboard.paste(),
                        ),
                        KeyboardInputTarget::Settings => state.core.handle_settings_key_event(
                            kc,
                            state.backend.physical_shift_held,
                            state.backend.physical_ctrl_held,
                            text,
                            now,
                            || state.backend.clipboard.paste(),
                        ),
                    };
                    state.apply_and_redraw(effects);
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                let active_mods = mods_depressed | mods_latched;
                state.backend.physical_shift_held = (active_mods & 1) != 0;
                state.backend.physical_caps_lock = (mods_locked & 2) != 0;
                state.backend.physical_ctrl_held = (active_mods & 4) != 0;
                state.backend.physical_altgr_held = (active_mods & 128) != 0;
                let group = group as usize;
                if state.backend.physical_group != group {
                    state.backend.physical_group = group;
                    if let Some(ref mut km) = state.backend.physical_keymap {
                        km.set_active_group(group);
                        state.backend.input.set_system_keymap(km.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch2<ZwpVirtualKeyboardManagerV1, WlboardRuntime> for VirtualKeyboardData {
    fn event(
        &self,
        _state: &mut WlboardRuntime,
        _proxy: &ZwpVirtualKeyboardManagerV1,
        _event: <ZwpVirtualKeyboardManagerV1 as Proxy>::Event,
        _conn: &Connection,
        _qh: &QueueHandle<WlboardRuntime>,
    ) {
    }
}

impl Dispatch2<ZwpVirtualKeyboardV1, WlboardRuntime> for VirtualKeyboardData {
    fn event(
        &self,
        _state: &mut WlboardRuntime,
        _proxy: &ZwpVirtualKeyboardV1,
        _event: <ZwpVirtualKeyboardV1 as Proxy>::Event,
        _conn: &Connection,
        _qh: &QueueHandle<WlboardRuntime>,
    ) {
    }
}

// --- Wayland Input Method v1 Dispatchers (KDE Plasma Lockscreen & SDDM Login Screen) ---

impl Dispatch2<ZwpInputMethodV1, WlboardRuntime> for InputMethodData {
    fn event(
        &self,
        state: &mut WlboardRuntime,
        _proxy: &ZwpInputMethodV1,
        event: zwp_input_method_v1::Event,
        conn: &Connection,
        _qh: &QueueHandle<WlboardRuntime>,
    ) {
        match event {
            zwp_input_method_v1::Event::Activate { id } => {
                if !is_lockscreen_or_greeter_active() {
                    info!(
                        "Ignoring zwp_input_method_v1::Activate on unlocked desktop to prevent duplicate keyboard"
                    );
                    id.destroy();
                    let _ = conn.flush();
                    return;
                }
                info!(
                    "zwp_input_method_v1::Activate on Lockscreen/SDDM — showing virtual keyboard"
                );
                // Reload latest user theme, languages, and panels so Lockscreen matches desktop settings.
                state
                    .core
                    .reload_for_input_method_activation(state.backend.input.status_detail());

                state.backend.input.activate_input_method(id);
                state.backend.show_keyboard(&mut state.core);
                state.backend.mark_dirty(SurfaceTarget::Keyboard);
                state.backend.redraw_keyboard_if_needed(&state.core);
                let _ = conn.flush();
            }
            zwp_input_method_v1::Event::Deactivate { context } => {
                info!("zwp_input_method_v1::Deactivate received — hiding virtual keyboard");
                if !state
                    .backend
                    .input
                    .deactivate_input_method_context(&context)
                {
                    context.destroy();
                }
                state.backend.hide_keyboard(&mut state.core);
                let _ = conn.flush();
            }
            _ => {}
        }
    }

    fn event_created_child(opcode: u16, qh: &QueueHandle<WlboardRuntime>) -> Arc<dyn ObjectData> {
        if opcode == zwp_input_method_v1::EVT_ACTIVATE_OPCODE {
            qh.make_data::<ZwpInputMethodContextV1, _>(InputMethodData)
        } else {
            panic!("Unexpected child opcode {opcode} on zwp_input_method_v1");
        }
    }
}

impl Dispatch2<ZwpInputMethodContextV1, WlboardRuntime> for InputMethodData {
    fn event(
        &self,
        state: &mut WlboardRuntime,
        _proxy: &ZwpInputMethodContextV1,
        event: zwp_input_method_context_v1::Event,
        _conn: &Connection,
        _qh: &QueueHandle<WlboardRuntime>,
    ) {
        if let zwp_input_method_context_v1::Event::CommitState { serial } = event {
            state.backend.input.update_input_method_serial(serial);
        }
    }
}

impl Dispatch2<ZwpInputPanelV1, WlboardRuntime> for InputMethodData {
    fn event(
        &self,
        _state: &mut WlboardRuntime,
        _proxy: &ZwpInputPanelV1,
        _event: <ZwpInputPanelV1 as Proxy>::Event,
        _conn: &Connection,
        _qh: &QueueHandle<WlboardRuntime>,
    ) {
    }
}

impl Dispatch2<ZwpInputPanelSurfaceV1, WlboardRuntime> for InputMethodData {
    fn event(
        &self,
        _state: &mut WlboardRuntime,
        _proxy: &ZwpInputPanelSurfaceV1,
        _event: zwp_input_panel_surface_v1::Event,
        _conn: &Connection,
        _qh: &QueueHandle<WlboardRuntime>,
    ) {
    }
}

delegate_registry!(WlboardRuntime);
delegate_dispatch2!(WlboardRuntime);

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use wlboard_core::{KeyboardState, PanelStore, PresetStore};

    use super::*;
    use crate::panel_editor::{PanelEditorAction, PanelEditorView};
    use crate::settings_view::{FocusedField, SettingsView};

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keyboard_input_routes_only_to_focused_surface_and_delete_in_settings_preserves_editor() {
        let open = OpenSurfaces {
            keyboard: Some(1u32),
            settings: Some(2u32),
            editor: Some(3u32),
        };
        let mut tracker = InputSurfaceTracker::default();

        // No focus yet, overlay focus, and unknown surface focus must never route to Settings/Editor.
        assert_eq!(tracker.keyboard_target(&open), None);
        tracker.on_keyboard_enter(1);
        assert_eq!(tracker.keyboard_target(&open), None);
        tracker.on_keyboard_enter(99);
        assert_eq!(tracker.keyboard_target(&open), None);

        // Set up real Settings + Panel Editor state with a selected key in the editor.
        let temp_root = std::env::temp_dir().join(format!(
            "wlboard_wayland_route_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _cleanup = TempDirGuard(temp_root.clone());
        let preset_store = PresetStore::with_dir(temp_root.join("presets"));
        let panel_store = PanelStore::with_dir(temp_root.join("panels"));
        let mut kb_state = KeyboardState::new(AppConfig::default(), &preset_store, &panel_store);
        let mut settings_view = SettingsView::new(&kb_state.config.appearance);
        settings_view.focused_field = Some(FocusedField::PresetName);
        settings_view.preset_name_input = "MyPreset".to_owned();
        let mut editor_view = PanelEditorView::new(&kb_state);
        assert!(editor_view.selected_key_idx.is_some());
        let initial_key_count = editor_view.editing_panel.keys.len();

        // Focusing Settings and pressing Delete must NEVER route to Panel Editor or delete a key.
        tracker.on_keyboard_enter(2);
        assert_eq!(
            tracker.keyboard_target(&open),
            Some(KeyboardInputTarget::Settings)
        );
        match tracker.keyboard_target(&open) {
            Some(KeyboardInputTarget::Settings) => {
                let _ = settings_view.handle_key_input(
                    KeyCode::DELETE,
                    false,
                    false,
                    None,
                    &mut kb_state,
                    &preset_store,
                );
            }
            Some(KeyboardInputTarget::Editor) => {
                let _ = editor_view.handle_key_input(
                    KeyCode::DELETE,
                    false,
                    false,
                    None,
                    &mut kb_state,
                    &panel_store,
                );
            }
            None => {}
        }
        assert_eq!(
            editor_view.editing_panel.keys.len(),
            initial_key_count,
            "Delete while Settings is focused must not delete a key in Panel Editor"
        );
        assert!(
            !temp_root.join("panels").exists(),
            "Panel Editor must not save a panel when Settings has focus"
        );

        // Moving focus to Panel Editor routes Delete to the editor and deletes the selected key.
        tracker.on_keyboard_enter(3);
        assert_eq!(
            tracker.keyboard_target(&open),
            Some(KeyboardInputTarget::Editor)
        );
        // Stale Leave for Settings (2) must not clobber active Editor (3) focus.
        assert!(!tracker.on_keyboard_leave(&2));
        assert_eq!(
            tracker.keyboard_target(&open),
            Some(KeyboardInputTarget::Editor)
        );
        if tracker.keyboard_target(&open) == Some(KeyboardInputTarget::Editor) {
            let action = editor_view.handle_key_input(
                KeyCode::DELETE,
                false,
                false,
                None,
                &mut kb_state,
                &panel_store,
            );
            assert_eq!(action, PanelEditorAction::PanelsChanged);
        }
        assert_eq!(editor_view.editing_panel.keys.len(), initial_key_count - 1);

        // Leaving the focused Editor clears keyboard routing.
        assert!(tracker.on_keyboard_leave(&3));
        assert_eq!(tracker.keyboard_target(&open), None);
    }

    #[test]
    fn keyboard_focus_clears_on_surface_close_and_ignores_stale_surface_ids() {
        let mut open = OpenSurfaces {
            keyboard: Some(1u32),
            settings: Some(2u32),
            editor: Some(3u32),
        };
        let mut tracker = InputSurfaceTracker::default();

        tracker.on_keyboard_enter(2);
        assert_eq!(
            tracker.keyboard_target(&open),
            Some(KeyboardInputTarget::Settings)
        );

        // Pure routing must return None if focused surface is no longer open (or replaced by a new ID).
        open.settings = None;
        assert_eq!(route_keyboard_input(Some(&2), &open), None);
        open.settings = Some(20);
        assert_eq!(route_keyboard_input(Some(&2), &open), None);

        // Closing the focused surface explicitly clears focus.
        assert!(tracker.on_surface_closed(&2));
        assert_eq!(tracker.keyboard_target(&open), None);

        // Closing a non-focused surface preserves focus on the other window.
        tracker.on_keyboard_enter(3);
        assert!(!tracker.on_surface_closed(&20));
        open.settings = None;
        assert_eq!(
            tracker.keyboard_target(&open),
            Some(KeyboardInputTarget::Editor)
        );
    }

    #[test]
    fn touch_motion_and_up_route_by_touch_down_surface_and_clean_up_on_up_cancel_and_close() {
        let mut open = OpenSurfaces {
            keyboard: Some(1u32),
            settings: Some(2u32),
            editor: Some(3u32),
        };
        let mut tracker = InputSurfaceTracker::default();

        // Unknown surface touch-down is rejected and not tracked.
        assert_eq!(tracker.on_touch_down(99, 999, &open), None);
        assert_eq!(tracker.on_touch_motion(99, &open), None);
        assert_eq!(tracker.on_touch_up(99, &open), None);

        // Touch down on Settings while Editor and Keyboard are also open.
        assert_eq!(
            tracker.on_touch_down(10, 2, &open),
            Some(SurfaceTarget::Settings)
        );
        assert_eq!(
            tracker.on_touch_motion(10, &open),
            Some(SurfaceTarget::Settings)
        );

        // Concurrent touches on Editor and Keyboard route independently by touch ID.
        assert_eq!(
            tracker.on_touch_down(11, 3, &open),
            Some(SurfaceTarget::Editor)
        );
        assert_eq!(
            tracker.on_touch_down(12, 1, &open),
            Some(SurfaceTarget::Keyboard)
        );
        assert_eq!(
            tracker.on_touch_motion(10, &open),
            Some(SurfaceTarget::Settings)
        );
        assert_eq!(
            tracker.on_touch_motion(11, &open),
            Some(SurfaceTarget::Editor)
        );
        assert_eq!(
            tracker.on_touch_motion(12, &open),
            Some(SurfaceTarget::Keyboard)
        );

        // Touch up clears only that touch ID and routes only to its touch-down surface.
        assert_eq!(
            tracker.on_touch_up(10, &open),
            Some(SurfaceTarget::Settings)
        );
        assert_eq!(tracker.on_touch_motion(10, &open), None);
        assert_eq!(tracker.on_touch_up(10, &open), None);
        assert_eq!(
            tracker.on_touch_motion(11, &open),
            Some(SurfaceTarget::Editor)
        );
        assert_eq!(
            tracker.on_touch_motion(12, &open),
            Some(SurfaceTarget::Keyboard)
        );

        // Closing Editor clears only touches on Editor, preserving Keyboard touch 12.
        tracker.on_surface_closed(&3);
        open.editor = None;
        assert_eq!(tracker.on_touch_motion(11, &open), None);
        assert_eq!(tracker.on_touch_up(11, &open), None);
        assert_eq!(
            tracker.on_touch_motion(12, &open),
            Some(SurfaceTarget::Keyboard)
        );

        // Touch cancel clears all remaining active touches.
        tracker.clear_touches();
        assert_eq!(tracker.on_touch_motion(12, &open), None);
        assert_eq!(tracker.on_touch_up(12, &open), None);
    }
}
