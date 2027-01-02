# HexTk

**HexTk (Hex Toolkit)** is a lightweight pure-Rust GUI toolkit implementing GTK 3-style
widgets and desktop behavior on Linux (Wayland, X11, XWayland) and Windows (Win32), with direct system Vulkan and OpenGL/EGL/WGL 2D
hardware acceleration, smooth CPU fallback, exact fractional HiDPI scaling, and built-in
audio playback, capture, routing and mixing—with no native GTK dependency and no runtime shader-compiler crates.

## Highlights in 0.8.5

### Revision 13

- Enable [Markdown in TextView](#markdown-in-textview) with `view.set_markdown(true)?`.
  Choose which features to render and style them with CSS. Plain text remains the default.
- TextView repaints smaller regions when typing or selecting text and tracks the
  pointer relative to the text window.
- Maximize and restore skip redundant opacity checks and covered backgrounds.
  Vulkan preserves rounded window corners when an interior widget draws last.
- Changing the desktop cursor theme no longer triggers a conflicting borrow.

### Revision 12

- Use `CellView::compact` for a themed icon and label or `CellView::detailed`
  for a thumbnail, two text lines and optional trailing metadata. Pass the
  same cell area to `ComboBox::new_with_area` to reuse a row layout.
- Browse files with `PlacesSidebar`, `IconView`, `FilePreview` and the
  embedded file chooser. Recent file dialogs support thumbnail toggling.
- Selected objects use the Tide highlight in Classic Light and Classic Dark.
  Repaints stay local to the affected rows and respect reduced motion.
- New and updated widgets include Assistant, AboutDialog, ShortcutsWindow,
  ColorFan and ColorEditor. Dialog actions are centered by default.
- Run the [incremental rendering checks](roadmaps/incremental_rendering.md)
  with `cargo test --locked --features render-diagnostics --test widget_damage --test cell_view -- --test-threads=1`.

### Sound and platform support

- **Transparent Multi-Tier Sound Acceleration Architecture (SA01–SA08):**
  - Enabled by default (`AudioAccelPolicy::Auto`) with one-call global & per-feature runtime toggles (`set_sound_acceleration`, `toggle_sound_acceleration`, `set_simd_acceleration`, `set_gpu_audio_acceleration`, `set_hardware_dsp_offload`, `set_spatial_hardware_acceleration`, `set_sound_acceleration_policy`), reactive `Observable<AudioAccelStatus>`, and zero-allocation lock-free `AudioAccelTelemetry`.
  - **Explicit Multi-Arch SIMD DSP (`hextk-audio/src/simd/`, `audio_resample.rs`, `biquad.rs`):** Runtime-dispatched `AVX2+FMA`, `SSE4.2`, and `ARM NEON` kernels (`<= 1e-6` RMS vs scalar) for multi-stream mixing, linear gain ramping, stereo interleave/deinterleave, PCM encoding, 64-tap windowed-sinc resampling, and 8-lane `BiquadBank` EQ & distance air-absorption filtering.
  - **Windows WASAPI Exclusive Mode & Hardware DSP Offload (`src/win32/wasapi.rs`, `hextk-audio/src/wasapi_offload.rs`):** Dynamic COM `IAudioClient2`/`IAudioClient3`/`ISimpleAudioVolume` + MMCSS `"Pro Audio"`, sub-3 ms event-driven exclusive mode with alignment retry, hardware offload buffer negotiation, and automatic shared-mode hot-unplug fallback.
  - **Linux ALSA Compress Offload & Intel SOF DSP (`hextk-audio/src/compress_offload/`, `audio_inventory.rs`):** Zero-crate Linux UAPI bindings for `/dev/snd/comprC*D*` (`PCM`, `MP3`, `AAC`, `Vorbis`, `FLAC`, `ALAC`, `Opus`), `O_NONBLOCK` `poll()` pacing, hardware `TSTAMP`/`AVAIL`, zero-xrun gapless track handoff (`NEXT_TRACK` + `PARTIAL_DRAIN`), and Intel SOF / AMD ACP / ASoC DSP topology & hardware kcontrol discovery with automatic PCM fallback.
  - **Vulkan Compute Audio Engine (`src/gpu/audio_compute.rs`, `hextk-audio/src/gpu_dsp.rs`):** Zero-shader-compiler static SPIR-V compute shaders (`mix_voices`, `fft_convolve` stereo reverb up to 4 s @ 48 kHz, and `hrtf_spatial`), dedicated compute queue selection, strict 60% real-time block-budget guard, and 64-sample cosine crossfade fallback to CPU SIMD on deadline overrun or `VK_ERROR_DEVICE_LOST`.
  - **3D Spatial Audio & OpenAL / Windows Spatial Bridge (`hextk-audio/src/{spatial,hrtf,openal_bridge}.rs`, `src/win32/spatial_audio.rs`):** Unified `AudioScene` / `AudioListener` / `AudioSource3D` with embedded minimum-phase KEMAR HRIR + Woodworth ITD, Doppler shift, directional cones, distance rolloff, air absorption, and seamless live switching across built-in SIMD/GPU HRTF, dynamic `libopenal.so.1`/`OpenAL32.dll` (`ALC_SOFT_HRTF` + `AL_EXT_EFX`), and Windows Spatial Audio (`ISpatialAudioClient` / Windows Sonic / Dolby Atmos).
  - **Verification & Demo:** Verified offline across all SA01–SA08 suites (36/36 tests, 0 warnings, 0 heap allocations on RT paths audited via counting `#[global_allocator]`, 60 s fault-injection soak) plus `hextk-audio/examples/spatial_gpu_mixer.rs`.
- **Calendar Subpixel Layout & RTL Polish:**
  - Improved subpixel text centering (`place_f64`), compact spacing, and RTL/hidden-section/disabled calendar tests in `src/calendar.rs`.

## Highlights in 0.8.1

- **Native Windows (Win32) Backend Parity:**
  - Full pure-Rust Win32 backend (`src/win32/`): native Win32 windows, CSD chrome, DirectComposition, GDI fallback, OpenGL (WGL) and Vulkan (`VK_KHR_win32_surface`) 2D rendering, WASAPI audio, OLE clipboard & drag-and-drop, IME, multi-monitor DPI scaling, cursors, shell/URI/places integration, and live Windows theme sync.
  - Added `packaging/windows/` SDK builder + smoke scripts, `.github/workflows/windows-ci.yml`, and `tests/windows_parity.rs`.
- **Backend-Agnostic Wayland & X11 Drag-and-Drop:**
  - `WidgetDropTracker` now consumes `WaylandDndEvent` natively alongside X11 `XDND`, and `widget.drag_begin_with_coordinates` serves `Deferred` offers on Wayland without X11 `AcquireDragGrab`.
  - Exposed public incoming Wayland DnD hooks on `GdkNativeDisplay`, `GdkWindowDisplay`, and `GdkWindow`, public `GdkDropSelectionService::{new, for_wayland}` + `accept_wayland_drop_enter`, and zero-boilerplate `GdkDragOffer::{from_bytes, from_bytes_typed, from_text, from_uri_list}` constructors.
- **Per-VM Clipboard Sharing Toggle API:**
  - Added one-call per-VM clipboard sharing controls (`toggle_clipboard`, `set_session_clipboard_enabled`, `toggle_session_clipboard`, `set_clipboard_sharing_enabled`, `toggle_clipboard_sharing`) across `TransferSession`, `SessionHub`, `SelectionBroker`, and `RemoteSurfaceView` / `VmSurfaceView` with preserved directions and instant revocation.
- **Widget & Theme Polish:**
  - Refined `Calendar` layout, hover/today/focus rendering, and CSS theme/settings integration.

## Highlights in 0.8.0

- **True Multithreaded Architecture (MT01–MT08):**
  - Ergonomic typed thread-pool and task grammar (`hextk::thread!`, `hextk::spawn!`, `hextk::channel()`, `Observable<T>`, `Shared<T>`, `ListModel<T>`) with dedicated `Audio`, `Gpu`, `Compute`, `FileIo`, and `Network` pools.
  - Dedicated Render Thread (`RenderThread`), lock-free immutable `LayoutSnapshot` parallel layout solver, double-buffered compositor, and thread-per-window `UiIsland`s with automatic main-thread stall detection.
- **Agnostic Guest ↔ Host Data Transfer & Zero-Copy DMABUF Display (VM01–VM10):**
  - Non-starving Wayland queue drain, lazy `O_NONBLOCK` `AsyncPipeStream` clipboard/DnD, and streaming X11 `INCR` in core `hex-toolkit`.
  - New optional sibling crate `hextk-transfer`: hypervisor-agnostic `TransferPeer` & global/per-session `SharingPolicy` (`SessionHub`), headless `SelectionBroker` (`ext-data-control-v1` / `zwlr-data-control-v1` / X11 `XFIXES`), zero-temp-file pluggable `MimeTranscoder` (UTF-16/CRLF, HTML fragments, 4K BGRA/DIB ↔ PNG in `< 30 ms`), metadata-first FUSE3 + XDG `FileTransfer` `TransferPortal` (25 GB / 5,000 files in `< 4 ms`), symmetric lazy `HostRangeReader` + `TransferHandle` progress/ETA, and `SandboxQuotas` + hardened FUSE3 (`ro,nosuid,nodev,noexec`).
  - New optional sibling crate `hextk-vm-view`: agnostic `ScanoutSource` / `InputSink`, stateless `SCM_RIGHTS` `hextk-display-ipc` (`< 2 ms` crash/restart re-attach), zero-copy `RemoteSurfaceView` / `VmSurfaceView` (Wayland `zwp_linux_dmabuf_v1` + `wp_viewporter` + X11 DRI3/EGLImage + pointer capture), and policy-gated native `wl_surface` / `XDND v5` `SurfaceDndBridge`.
- **Transparent Rounded Corners & Stability Fixes:**
  - All 4 rounded CSD/CSS window corners are fully transparent across Wayland, composited X11, Vulkan 2D, OpenGL/EGL, and Wayland CSD shadows with zero premultiplied RGB halos.
  - Fixed `Window::key_table` `RefCell` borrow panic and vacated `prev_clip` partial-damage invalidation in `frame.rs`.

## Highlights in 0.6.0

- **Revision 10** fixes black Vulkan windows after snapping or maximizing.
  Wayland overlays stay visible while the underlying content repaints.
  Notebook tabs draw separately on wide panes, and resizing unwrapped text
  can reuse the existing layout. Vulkan tracks damage for each display
  buffer and uses incremental presentation where supported.

- **File dialogs** have an editable location bar. Click it or use Ctrl+L to
  select the path, Ctrl+C to copy, Enter to open, and Escape to cancel.
  Alt+Left and Alt+Right navigate history. Alt+Up opens the parent directory.
- **Tree views** show disclosure arrows and connected branches by default.
  Use `set_show_expanders(false)` or `set_enable_tree_lines(false)` to hide them.
- **Dialog windows** have rounded corners and a shaded default title bar
  with an icon. Maximized and fullscreen windows keep square edges.

- **Window painting** preserves rounded popup corners on Wayland and X11.
  Wayland child updates share a frame, and notebook page switches map the
  replacement before hiding the old page.

- **Word navigation** in entries and text views works with Alt+Left and
  Alt+Right on X11 and Wayland. Hold an arrow to repeat, or add Shift to
  select by word. Alt+arrows stop at the current line’s edges, including
  wrapped lines. Ctrl+arrows can cross lines. In text views
  with a hidden caret, Alt+Left or Alt+Right also reveals the caret.

- **Text rendering** uses native Rust grayscale masks shared by widget drawing,
  the GPU glyph atlas and offscreen text. Glyph placement follows the
  [GTK 4.22 renderer](https://gitlab.gnome.org/GNOME/gtk/-/blob/4.22.4/gsk/gpu/gskgpunodeprocessor.c#L3388).
  It rounds horizontal positions to quarter device pixels, and vertical positions
  to full pixels for hinted text or quarter pixels for unhinted text. HexTk
  fits detached marks and integrates outline coverage itself. Bitmap glyphs
  retain their image data. No GTK, Cairo or FreeType linkage is required.

- **Widgets** include frames, grids, notebook pages, toolbars and chooser dialogs.
- **Built-in sound** includes the PCM and tone helpers, a virtual mixer, Linux device
  access and PulseAudio integration. Applications explicitly open the selected backend.
  No audio service or hardware is required to construct widgets or use the virtual mixer.
  The PCM convenience helpers still invoke system playback tools. The PulseAudio
  command adapter uses `pactl`.
- The existing playback API uses `AudioError`. Mixer operations return `MixerError`.

- **Hardware 2D GPU widget acceleration (Vulkan default → OpenGL/EGL → CPU):**
  - Precompiled Vulkan 1.0 SPIR-V 2D pipeline (SDF rounded boxes, solid rectangles,
    persistent `2048×2048` glyph atlas, and `2048×2048` RGBA image atlas) with partial-damage
    dynamic scissor updates.
  - Matching OpenGL/EGL 2D FBO renderer and fast analytical CPU fallback.
- **Programmatic hardware acceleration API:** Switch backends live at runtime (globally or
  per-window) without restarting via `set_gpu_preference`, `gpu_preference`,
  `reset_gpu_preference`, `available_gpu_backends`, and `Window::set_gpu_preference`.
- **Refined widget UX & paint latency:**
  - Uniform rounded hover accents, focus-gated input triggers, instant blur dismissal for
    popups, and seamless hover-switching across menubar menus.
  - Immediate Frame-0 painting on map and CSS-synced X11 window backgrounds to eliminate
    black/blank flashes during window and menu transitions.
- **High DPI:** Rational per-output scales, logical/physical coordinate handling, and
  density-aware rendering.

## Desktop and HexTk version

```rust
use hex_toolkit::{DisplayBackend, HEXTK_VERSION, is_hexface, session_backend};

let hexface = is_hexface();
let session = session_backend();
let wayland = session == Some(DisplayBackend::Wayland);
let x11 = session == Some(DisplayBackend::X11);
println!("HexTk {HEXTK_VERSION}");
```

These queries work before opening a window. A headless or unknown session
returns `None`. Use `window.display_backend()` on a native window or
`display.backend()` on a connected display to identify the protocol the
application actually uses. With XWayland, the desktop session is Wayland
while the connection uses X11.

## Programmatic GPU Acceleration

HexTk defaults to hardware **Vulkan**, falls back to hardware **OpenGL/EGL**, and falls back
smoothly to **CPU** rendering when no hardware GPU is available. You can override the backend
via `HEXTK_GPU=auto|vulkan|opengl|cpu` or programmatically at runtime:

```rust
use hex_toolkit::{
    available_gpu_backends, gpu_preference, reset_gpu_preference, set_gpu_preference,
    GpuBackendKind, GpuPreference,
};

// Switch process-wide at runtime (open windows switch on their next frame):
set_gpu_preference(GpuPreference::Vulkan); // Vulkan (CPU fallback if unavailable)
set_gpu_preference(GpuPreference::OpenGl); // OpenGL/EGL (CPU fallback if unavailable)
set_gpu_preference(GpuPreference::Auto);   // Auto hardware GPU: Vulkan -> OpenGL/EGL -> CPU
set_gpu_preference(GpuPreference::Cpu);    // Smooth CPU rendering
reset_gpu_preference();                    // Return to HEXTK_GPU env / Auto

// Inspect available backends or override a single window:
let backends = available_gpu_backends();
window.set_gpu_preference(Some(GpuPreference::OpenGl));
let active: GpuBackendKind = window.active_gpu_backend();
```

## Multithreading & Concurrency Grammar

HexTk ships with a built-in pure-Rust multithreading architecture (`#![deny(unsafe_code)]`) covering
specialized CPU / File I/O / Network worker pools, frame-coalesced reactive bindings (`Observable<T>`,
`UiProxy<W>`), a dedicated 120 Hz `RenderWorker` compositor + `GpuCanvas`, parallel `LayoutSnapshot`
solving, off-thread `UiStream<T>` / `ModelSnapshot<T>` data pipelines, Thread-per-Window `UiIsland`s,
and a dev-mode UI stall detector (`HEXTK_STALL_WARN_MS=16`). See
[roadmaps/multithreading.md](roadmaps/multithreading.md) and the runnable programs in `examples/`.

```rust
use hex_toolkit::prelude::*;

// Debounced latest-wins background I/O task with weak-safe UI delivery:
let _handle = io!(
    scope: &window,
    key: "search",
    debounce: 40.ms(),
    timeout: 250.ms(),
    use query => |ctx| {
        run_search(&query, &ctx)
    }
    ui(&context, &results_label) => |hits| {
        let _ = results_label.set_text(&hits);
    }
);

// Display-paced custom GPU thread feeding a GpuCanvas:
let producer = canvas.producer();
let _gpu = thread!("gpu-viz", scope: &window, move surface = producer => |ctx| {
    while ctx.every_frame(&surface) {
        surface.present(render_frame());
    }
});

// Independent top-level window on its own UI OS thread:
let island = Window::spawn_on_own_thread("inspector", |window, session| {
    // Runs on a dedicated MainContext/MainLoop isolated from other windows.
})?;
```

## Getting Started

Install Rust 1.88+ (Rust 2024 edition), then clone and build:

```sh
git clone https://github.com/NullMagic2/HexTk.git
cd HexTk
cargo build --locked
cargo test --locked
```

The Cargo package is named `hex-toolkit`; its library crate is imported as `hex_toolkit`.

Use `cargo run --release` in your application to measure window performance.
For responsive development builds with debug checks enabled, this repository
optimizes the toolkit at level 1. Cargo reads profiles from the workspace root,
so applications building HexTk from source can put the same setting in their
own root `Cargo.toml`.

```toml
[profile.dev.package.hex-toolkit]
opt-level = 1
```

## Ubuntu, Linux Mint and Debian packages

Download the matching amd64 package from the [revision 13 release](https://github.com/NullMagic2/HexTk/releases/tag/v0.8.5-13).
All three packages include an offline Rust SDK. The Ubuntu package also
includes a prebuilt library for the matching system compiler.

For Ubuntu 26.04, run the following in the download directory.

```sh
sudo apt install ./libhextk-dev_0.8.5-13.ubuntu1_amd64.deb
```

For Linux Mint or Debian, use the file ending in `.mint1_amd64.deb` or
`.debian1_amd64.deb` respectively.

### Use the prebuilt library

On Ubuntu 26.04 amd64 with the matching system rustc 1.93.1, add this dependency
to your application's Cargo.toml under `[dependencies]`:

```toml
hex-toolkit = { path = "/usr/lib/x86_64-linux-gnu/hextk" }
```

If your project already depends on the registry version `hex-toolkit = "=0.8.5"`,
use the supplied Cargo configuration instead. This also covers transitive
registry dependencies. It does not override an explicit source checkout path.

```sh
cargo --config /usr/lib/x86_64-linux-gnu/hextk/prebuilt.toml build
```

Cargo compiles a small re-export module. The toolkit and dependencies link
from the installed `.rlib` files even with an empty target directory.
The exact compiler build is recorded in `/usr/lib/x86_64-linux-gnu/hextk/rustc.txt`.
Use the source SDK for a different compiler, target or feature selection.

### Build from source

Copy `/usr/share/doc/libhextk-dev/examples/cargo-config.toml` into your project's
`.cargo/config.toml` and add `hex-toolkit = "=0.8.5"` to `Cargo.toml` to build completely
offline against `/usr/share/hextk/rust-vendor`.

## License

Licensed under the LGPL-2.0-or-later. See [LICENSE](LICENSE) and [COPYING](COPYING).

## Unix print dialog

`PrintUnixDialog::new(None, Some(&parent))` lists accepting queues using
`lpstat` from Ubuntu's `cups-client`. For asynchronous discovery or a custom
backend, pass a list of `UnixPrinter` values to `PrintUnixDialog::with_printers`.
With no destination, Print is disabled. Set manual capabilities for operations
the application supplies, such as preview. The controls use one-based page
numbers and return zero-based inclusive ranges in `PrintSettings`.

Keep the dialog owner alive while showing `dialog()`. On `ResponseId::OK`,
read `get_selected_printer()`, `get_settings()` and `get_page_setup()` for
the application's print backend. Handle `ResponseId::APPLY` as preview and
discard edits on cancel. The widget itself never submits a job.

## Dialog buttons

HexTk centers dialog actions by default, with Cancel last (for example,
Open then Cancel in a left-to-right interface). Use `ResponseId::CANCEL` for this
behavior regardless of the button label or translation. Adding buttons still
returns them in caller order. Set the default response independently.

## Icon grids

Use `IconView::new_with_icons(store.model(), 0, 1)?` with two string columns.
Column 0 holds labels and column 1 holds icon names such as `folder-pictures`.
Tiles wrap to fit the available width. Long names stay on one line and the
tooltip shows the full name. The file chooser uses the same grid for its
medium and large views.

Classic Light uses Yaru by default. Classic Dark prefers Yaru-dark for its
lighter orange folders and falls back to Yaru when needed. A window's explicit
icon theme takes precedence in a standard grid. For a custom provider, call
`set_icon_provider` on the renderer returned by `grid.pixbuf_renderer()`.

## File and folder pickers

Embed `FileChooserWidget` directly and supply your own actions, or use a
`FileChooserDialog` for a window with response buttons. `dialog.chooser_widget()`
returns the embedded browser. It shares the folder and selection with
`dialog.chooser()`. Use `FileChooserAction::Open` to pick files or
`FileChooserAction::SelectFolder` to list only folders. Both open in Home
when no initial folder is specified.

Click the location bar or press Ctrl+L to select the full path in a native
`Entry`. Edit any part of the path with the usual cut, copy and paste
shortcuts. Ctrl+L reselects the current text, Enter navigates and Escape
discards the edit. Access the field with `widget.location_entry()`.

Use the toolbar or Ctrl+wheel to switch between Details, Medium icons and
Large icons. The Details view includes an image preview available through
`widget.file_preview()`. Ctrl+H toggles hidden items. Right-click a row for
file actions or empty space for view options. Use Ctrl+Shift+N to create a
folder when folder creation is enabled.

Use the same `FilePreview` independently with `FilePreview::new()?`.
Pass decoded image data to `preview.set_pixels(Some(pixels))?` and use
`preview.clear()?` to remove it. The preview centers the image, scales it
down to fit and shows its original dimensions. Reusing the same
`Arc<ImagePixels>` skips repainting. The `filepreview` style node retains
the `.file-preview` class.

Single selection is the default. To accept several files, configure the chooser
before showing the dialog and read `get_filenames()` on acceptance.

```rust
let picker = dialog.chooser();
picker.set_select_multiple(true)?;
picker.add_pattern_filter("Rust project", "*.rs;*.toml")?;
picker.add_pattern_filter("Images", "*.png;*.jpg;*.jpeg")?;
picker.add_pattern_filter("All files", "*")?;
```

Each group appears in the filter list. The first group is initially active.
Directories remain available for navigation. Use `add_filter` with a
`FileFilter` for MIME rules. Save and Create Folder accept a single target.

## Notebook tabs and text zoom

Notebook tabs have rounded top corners and separate inactive, hover and selected
colors. Override `notebook tab`, `notebook tab:hover` and `notebook tab:checked`
in application CSS to customize them.

Focused TextView widgets use Ctrl++ or Ctrl+= to zoom in, Ctrl+- to zoom
out and Ctrl+0 to reset. The keypad equivalents also work. Zoom is local
to each view, including read-only views, and leaves the buffer unchanged.
Use `get_zoom()`, `set_zoom(percent)` and the `zoom` property notification
to synchronize related views such as a line number gutter.

### Markdown in TextView

Plain text is the default. Call `view.set_markdown(true)?` to enable headings,
bold, italics, display-only links and pipe tables. Call `view.set_markdown(false)?`
to return to the source view. The view remembers the options. Two views can
share the same buffer and use different formatting. Editing, selection offsets,
copying and saving still use the original Markdown.

For a subset, start with `MarkdownOptions::none()`. Setting options also enables
Markdown. Start with `MarkdownOptions::default()` to adjust just one feature.

```rust
use hex_toolkit::{LinkMode, MarkdownOptions, MarkerMode, TextView};

let view = TextView::new()?;
view.widget().get_style_context()?.add_class("notes")?;
view.set_markdown_options(
    MarkdownOptions::none()
        .headings(1..=3)
        .bold(true)
        .italic(true)
        .tables(true)
        .links(LinkMode::DisplayOnly)
        .markers(MarkerMode::ShowOnActiveLine),
)?;
```

The default marker mode reveals syntax on the insertion line in editable
views. Use `MarkerMode::Hidden` for a preview or `MarkerMode::Visible` to
keep syntax on every line. Use `LinkMode::Disabled` to leave links as source.
Links never fetch or open a URL.

Style individual elements in your HexTk stylesheet. These selectors apply
only to views with the `notes` class.

```css
textview.notes heading.h1 { font-size: 24px; font-weight: 700; }
textview.notes heading.h2 { font-size: 19px; }
textview.notes strong { font-weight: 600; }
textview.notes emphasis { font-style: italic; }
textview.notes link { color: #2268bd; }
textview.notes table th { background-color: #dae5f6; }
textview.notes table td { padding: 4px 8px; }
```

To load these rules on one view, save them as `notes.css` next to the Rust
source and attach a provider to the view.

```rust
let css = hex_toolkit::css::CssProvider::new();
css.load_from_data(include_str!("notes.css"), 800)?;
view.widget().get_style_context()?.add_css_provider(&css, 800);
```

Heading classes run from `.h1` to `.h6`. Text styles support foreground and
background colors, font family, size, weight and style. Headings and table
rows also support padding. Tables use single-line rows with shared column
stops and horizontal insets. Long rows can extend past the viewport. The
formatter leaves unsupported syntax, including HTML tags, in the source.

## HexTk-Wayland

The base toolkit includes native Wayland and X11 window backends. The independent
[HexTk-Wayland component](https://github.com/NullMagic2/Hexface/tree/main/hextk-wayland) provides lower-level client and desktop
protocol APIs for applications that use them directly. It has its own manifest,
tests and [Ubuntu amd64 release](https://github.com/NullMagic2/Hexface/releases/tag/hextk-wayland-v0.6.0).
Install the matching [base SDK](https://github.com/NullMagic2/HexTk/releases/tag/v0.6.0-10)
alongside it and rebuild dependent applications.
