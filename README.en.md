<img width="256" height="256" alt="Cursor Trail" src="assets/cursortrail-logo.svg" />

# Cursor Trail

**Current version: 2.1.1**

[Русский](README.md)

Cursor Trail is a native Windows application written in Rust, with a customizable cursor trail and a true Acrylic background for its settings window.

The renderer uses **Direct2D → DXGI → DirectComposition**. The GPU draws and composites the transparent overlay without copying full-screen bitmaps through the CPU. Frame submission stops once the trail disappears. Settings use egui/eframe, with no browser or Python runtime.

The settings window and its graphics context are created when needed and released when closed. The background engine and tray keep running. Local measurements and comparison conditions are documented in [PERFORMANCE.md](PERFORMANCE.md).

## Download 2.1.1

- [Windows x64 installer](https://github.com/zxckurayami/CursorTrail/releases/download/v2.1.1/CursorTrail-Installer-2.1.1-x64.exe).
- [Windows x64 portable archive](https://github.com/zxckurayami/CursorTrail/releases/download/v2.1.1/CursorTrail-2.1.1-x64.zip): extract the entire folder and run `Cursor Trail.exe`.
- [SHA-256 checksums](https://github.com/zxckurayami/CursorTrail/releases/download/v2.1.1/SHA256SUMS.txt), [all releases](https://github.com/zxckurayami/CursorTrail/releases) and [changelog](CHANGELOG.md).

## Features

- Trail length and width, multi-color gradients, HEX editing and a color picker.
- Smooth fading, opacity, glow and outlines.
- RGB animation, pixel trails and sakura using the original flower image.
- An autonomous preview using the same engine as the desktop trail; the pointer does not affect its path.
- Save, load and delete profiles; import settings from version 1.x.
- System tray, autostart through a Windows shortcut and a single running application instance.
- Light, dark and system themes; English, Russian, Chinese and Japanese interfaces.
- Smooth transitions between settings tabs and a rounded tray menu with true background blur.
- Separate transparent surfaces for monitors, physical coordinates and Per-Monitor DPI v2.

The trail head updates at the rendering rate, while history advances by time with a base step of 60 Hz. Trail length remains consistent at 120/144/240 Hz. Curves are smoothed and taper toward the tail. Sakura uses a cached GPU texture instead of drawing an emoji again every frame.

## Usage

Run `Cursor Trail.exe`. The application lives in the system tray: left-click opens settings, while right-click opens settings, autostart and exit commands. Closing settings keeps the trail running. Click **Apply** or press `Ctrl+S` to save changes. Drag the title bar to move the window; drag its bottom-right corner to resize it.

As in version 1.x, applying changes on the Line and Effects tabs updates the selected profile. On the Profiles tab, **Apply** activates the selected saved profile; **Save profile** stores the current style under the entered name.

The installer is built as `dist/CursorTrail-Installer-2.1.1-x64.exe`; the portable build is placed in `dist/native/Cursor Trail/`. Updating through the installer preserves the existing `settings.json` and profiles.

## Updates

Open Settings → Updates and select Check for updates. Download the available version, then select Restart and update. Cursor Trail verifies the installer against the SHA-256 digest from GitHub and updates the current application folder. Settings and profiles are preserved in both installed and portable builds.

## True background blur

Settings, the installer and uninstaller use system Desktop Acrylic through DWM on Windows 11 build 22621 or newer. A `SetWindowCompositionAttribute` compatibility path is provided for Windows 10. The tray menu uses Accent Acrylic through this API to retain blur while its window stays inactive. The material blurs content **behind the window**. DWM clips both the material and contents to native rounded window corners, without a rectangular background showing through. The trail overlay remains transparent, lets clicks pass through and stays clear of settings.

The tray menu follows the application theme and language and opens without taking focus from the Windows hidden-icons panel. Arrow keys and Tab move the selection, Enter and Space activate the selected action, and Escape or an outside click closes the menu. Menu items use native Windows buttons; the autostart label reports its current state.

Windows may disable Acrylic when transparency effects are off, in power-saving mode or under graphics restrictions. A readable background remains available. The app was checked on Windows 11 build 26200; Windows 10 and physical multi-monitor configurations still require testing on the corresponding hardware.

Tab transitions take about 480 ms: the destination appears immediately with a gentle ease-out and a small upward movement, inspired by KuroLauncher. They follow the Windows animation setting. Edited values, each tab's scroll position and the preview's motion are preserved when switching tabs.

Switching between light and dark themes smoothly transitions colors over 640 ms, including in system mode. Disabling Windows animations also disables theme transitions.

## Settings and compatibility

Working settings are stored in `%LOCALAPPDATA%/CursorTrail/settings.json`, so saving does not require administrator privileges. On first launch, the application imports `settings.json` from beside the EXE, then from the working directory; the original file is left intact. Existing user settings are not replaced by another import.

Field names and legacy 14-value profile arrays remain compatible with the Python version. Additional `theme_mode` and `profile_theme_modes` fields preserve system theme preferences. Unknown fields are retained. Saving uses a temporary file followed by replacement; malformed JSON is not overwritten.

## Build from source

Requires Windows x64, Rust 1.88+ with the MSVC toolchain, and Visual Studio Build Tools with C++ components and the Windows SDK.

```powershell
cargo run -- --settings
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
powershell -ExecutionPolicy Bypass -File scripts/build.ps1
```

Building the installer also uses the .NET Framework C# compiler included with Windows. Python is not needed to run the application or build the installer.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/build.ps1 -Installer
```

Diagnostics:

```powershell
& '.\target\release\CursorTrail.exe' --smoke-test
& '.\target\release\CursorTrail.exe' --settings --settings-path '.\build\test-settings.json'
```

`--smoke-test` creates a real GPU surface, submits lines, pixels and sakura, and checks HRESULT results and mouse pass-through. `--quit-after N` ends a diagnostic run after N seconds. Errors are written to `%LOCALAPPDATA%/CursorTrail/error.log`.

## Project structure

| File | Purpose |
| --- | --- |
| `src/engine.rs` | Window-independent simulation of the trail and particles |
| `src/renderer.rs` | GPU rendering, monitors, transparent overlay and device recovery |
| `src/ui.rs` | Settings, colors, profiles, preview and localization |
| `src/preview_motion.rs` | Continuous autonomous preview path |
| `src/platform.rs` | Acrylic, tray and autostart |
| `src/tray_popup.rs` | Acrylic tray menu, native buttons and keyboard navigation |
| `src/settings.rs` | JSON, import and profile compatibility |
| `scripts/build.ps1` | Release build and packaging |
| `assets/cursortrail-logo.svg`, `scripts/export_icons.py` | Vector master and icon export for Windows and DPI |

Obsolete Python/Qt sources and 1.x build output have been removed. The settings and profile format remains compatible with those versions.
