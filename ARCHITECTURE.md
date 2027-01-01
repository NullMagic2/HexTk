# HexTk Architecture

## Overview

HexTk is a pure-Rust GUI toolkit implementing GTK3-style widgets with direct Vulkan/OpenGL 2D GPU presentation and CPU fallback — zero GTK/GLib C bindings. `unsafe` is denied by default (`#![deny(unsafe_code)]`) and isolated strictly to documented system loader / kernel ABI boundaries.

The repository is structured into focused crates:

- **`hex-toolkit`** (`src/`): Core GUI toolkit — windowing, X11/Wayland presentation, live-toggleable Vulkan/OpenGL/CPU rendering, centralized `Theme` & `StyleEngine`, toggleable `EffectSettings` & `MotionSettings`, CSS engine, text layout, full GTK3+ widget set, dialogs, choosers, and core volume/PulseAudio native types (`audio`, `pulse_native`).
- **`hextk-audio`** (`hextk-audio/`): Optional native Linux audio subsystem — direct ALSA PCM/control drivers, software mixing/resampling, realtime float rings, speaker routing, and local audio IPC.
- **`hextk-print`** (`hextk-print/`): Optional GTK3-compatible printing subsystem — `PrintOperation`, `PrintUnixDialog`, `PageSetupUnixDialog`, `PrintSettings`, and `PaperSize`.
- **`hextk-transfer`** (`hextk-transfer/`, planned): Optional hypervisor-agnostic clipboard & lazy file-streaming crate — Wayland `ext`/`zwlr-data-control-v1` + X11 `XFIXES`/`INCR` `SelectionBroker` with global & per-session `SharingPolicy` toggles, MIME codecs, and FUSE3/XDG `TransferPortal`.
- **`hextk-vm-view`** (`hextk-vm-view/`, planned): Optional zero-copy `DMA-BUF` scanout viewer widget (`VmSurfaceView`) via generic `ScanoutSource` trait + native `wl_surface`/XDND Drag-and-Drop.
- **`hextk-wayland`** (`../hextk-wayland/`): Optional Wayland desktop/layer-shell extension crate.

## Module Map

```text
hex-toolkit/
├── Cargo.toml             Library manifest (Rust 2024)
├── ARCHITECTURE.md        This document
├── STYLE_GUIDE.md         Coding & module rules
├── hextk-audio/           Optional audio engine crate (ALSA PCM, mixer, routing, IPC)
├── hextk-print/           Optional printing crate (PrintOperation, PrintUnixDialog, PrintSettings)
└── src/
    ├── lib.rs             Public API facade
    ├── error.rs, handle.rs, theme.rs, effects.rs, motion.rs
    │                      Unified ToolkitError, WeakHandle<T>, Theme/StyleEngine, EffectSettings, MotionSettings
    ├── context.rs, signal.rs, identity.rs, linux_poll.rs
    │                      Event loop, typed signals, owner IDs, poll wrapper
    ├── geometry.rs, scaling.rs, color.rs, icc.rs, surface.rs
    │                      Physical/logical geometry, HiDPI scaling, color & CPU surfaces
    ├── css.rs, css_image.rs, css_paint.rs, css_animation.rs, style_context.rs, style_values.rs
    │                      CSS parser, cascade, animations, and shared box/icon painting
    ├── font.rs, fontconfig.rs, system_fonts.rs, text_*.rs
    │                      Font discovery, HarfRust shaping, bidi/line layout, and text buffers
    ├── vector_*.rs, svg.rs, png.rs, jpeg.rs, image.rs, icon_*.rs
    │                      Vector rasterization, SVG/PNG/JPEG decoding, and icon themes
    ├── gpu/               Vulkan + OpenGL/EGL 2D scene renderer, RenderWorker thread, GpuCanvas, retained SceneTree compositor & CPU fallback
    ├── concurrency.rs, observable.rs, layout_snapshot.rs, data_models.rs, island.rs, stall_detector.rs
    │                      CPU/File/Net pools & macros, Observable/UiProxy, parallel LayoutSnapshot, UiStream/ModelSnapshot, UI Islands & stall diagnostics
    ├── x11.rs, x11/, wayland/, gdk_*.rs, xembed.rs, clipboard.rs, desktop_bus.rs
    │                      X11/Wayland platform backends, input, DnD, clipboard, and D-Bus
    ├── window.rs, dialog.rs, dialog_actions.rs, header_bar.rs, menu.rs, popover.rs
    │                      Toplevel windows, dialogs, header bars, menus, and popovers
    ├── widget/, widget_box*.rs, widget_layout.rs, widget_object*, widget_paint.rs
    │                      Core widget tree, box/grid/flow/paned layouts, and paint capture
    ├── entry.rs, entry/, text_view.rs, file_chooser.rs, color_chooser.rs, font_chooser.rs
    │                      Inputs, text view, and active choosers
    ├── audio.rs, pulse_native.rs
    │                      Core volume/mute types and PulseAudio native Unix protocol
    └── accessibility.rs, application.rs, settings.rs, toolkit_init.rs, frame_pacing.rs
                           AT-SPI accessibility, app lifecycle, settings, and frame clock
```

## Incremental rendering

The [rendering roadmap](roadmaps/incremental_rendering.md) tracks RD01–RD08, the work to
make local updates the default across HexTk. It defines separate checks for layout work,
repaint regions, draw callbacks and native window presentations.

## Multithreading Architecture

HexTk provides a pure-Rust, `#![deny(unsafe_code)]` concurrency architecture (documented in detail in [roadmaps/multithreading.md](roadmaps/multithreading.md)):

- **Specialized Worker Pools & Default Macro Grammar (`concurrency.rs`)**: Persistent, panic-isolated CPU (`work!`, `parallel!`, `offload`), File I/O (`io!`, `offload_io`), and Network/IPC (`net!`, `offload_net`) pools plus scoped dedicated OS threads (`thread!`). Supports automatic `TaskScope` teardown, latest-wins `key`, `debounce`, `timeout`, and weak-checked `ui(...)` / `err(...)` continuations.
- **Reactive Bindings & Safe Proxies (`observable.rs`)**: Atomic-dirty frame-coalesced `Observable<T>` bindings and `Send + Sync` `UiProxy<W>` handles backed by a per-`MainContext` weak `WidgetRegistry` and batched `UiCommandQueue`.
- **Dedicated Render Thread & Retained Compositor (`gpu/render_thread.rs`, `gpu/canvas.rs`, `gpu/compositor.rs`)**: `RenderWorker<E>` executes `Send + Sync` `GpuDrawList`s and retained `SceneTree` diffs off the UI thread, driving 120 Hz autonomous animations (`KineticScroll2D`, opacity, transform, border-radius, caret blink) and zero-UI-wakeup `GpuCanvas` / `FrameProducer` streaming (`ctx.every_frame(&surface)`).
- **Parallel Layout & Off-Thread Data Models (`layout_snapshot.rs`, `data_models.rs`)**: Flat-arena `LayoutSnapshot` parallel measure/allocate, sharded glyph/mask/style caches, parallel paragraph shaping, frame-coalesced `UiStream<T>`, off-thread parallel `ModelSnapshot<T>` filtering/sorting with O(1) `SnapshotStore<T>` swaps, and revision-checked `TextSnapshot` highlighting.
- **Thread-per-Window UI Islands & Stall Diagnostics (`island.rs`, `stall_detector.rs`)**: `Window::spawn_on_own_thread` and `WindowGroup::spawn_island` isolate windows onto independent OS threads with `IslandEventRouter` demultiplexing and process-wide theme/effect/motion/GPU broadcasts. `HEXTK_STALL_WARN_MS` enables zero-overhead-when-disabled dev-mode stall warnings on `MainLoop` and `Signal` callbacks.
