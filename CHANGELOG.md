# Changelog

All notable changes to wlboard are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [0.5.0] - 2026-12-18

### Security
- The uinput udev rule now grants access only to the active seat (`TAG+="uaccess"`); members of the `input` group no longer get virtual-keyboard access to every session.
- "Enable SDDM" no longer falls back to a `setup-sddm.sh` relative to the current directory before running it as root through `pkexec`.
- External helpers (`kbuildsycoca6`, `dbus-send`, `wl-paste`/`wl-copy`, `xclip`/`xsel`) run with timeouts and are killed if they hang, and the slow ones run off the UI thread.

### Fixed
- Crash when resizing the keyboard near the right or bottom screen edge.
- Crash when typing non-ASCII text into a hex color field.
- Physical-keyboard and touch input on Wayland now go to the window that has focus. Pressing Delete in Settings can no longer delete a key in the Panel Editor.
- A config with a missing field no longer resets the whole config, and saves are now crash-safe (fsync before rename).
- The numpad panel types on Sway/Hyprland: the generated XKB keymap now includes all keypad keys and NumLock.
- Saved overrides of built-in panels no longer appear twice, `compact_tv` overrides are honored, and non-ASCII panel and preset names can be saved.
- Panel names keep their spaces while typing; edits are committed on Enter or when the field loses focus.
- A latched Shift (or other one-shot modifier) is released before shortcut and text-snippet keys, so Copy no longer becomes Ctrl+Shift+C.
- CapsLock only affects keys with a real upper case, fixing wrong glyphs for Arabic, Hebrew and French keys.
- Text snippets and wlboard's own text fields type correctly on non-US layouts (QWERTZ, AZERTY, Cyrillic, ...).
- KDE integration keeps your existing layout list in `kxkbrc` and restores the previous `InputMethod` in `kwinrc` when turned off.
- Keys held in Lockscreen/SDDM input-method mode are released when the panel hides.
- SDDM and input-method scripts work for installs outside `/usr` (for example the tarball in `/usr/local`).

### Added
- Debugging switches: `--backend auto|null|uinput|vk`, `--force-input-method`, `--no-system-integration` and `--log-file`, each with a `WLBOARD_*` environment variable.
- Persistent log file at `~/.local/state/wlboard/wlboard.log`, rotated at 1 MiB, with panic backtraces.
- Release binaries keep their symbol table, so crash backtraces show function names.

### Changed
- Faster redraws: shaped text is cached instead of being reshaped on every frame.
- A latched or locked modifier no longer wakes the CPU 2.5 times per second.
- Large internal refactor with no intended behavior change: a shared `AppCore` for the Wayland and X11 backends, one shared text-field widget, the Settings and Panel Editor views split into modules, and dead code removed.
- Test suite grew from 32 to 105 tests. CI and release workflows moved to Node 24 actions, with pinned tool checksums and `--locked` builds.

## Earlier versions

See the [GitHub releases](https://github.com/olekkut/wlboard/releases) for 0.1.0–0.4.0.

[0.5.0]: https://github.com/olekkut/wlboard/compare/v0.4.0...v0.5.0
