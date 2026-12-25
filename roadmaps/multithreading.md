<!--
Module: hex_toolkit.documentation.multithreading_roadmap
Purpose: Document the completed MT01-MT08 multithreading architecture and API surface.
Created: 2026-12-25
Architecture: Summarizes the end-to-end pure-Rust concurrency, reactive bindings, dedicated
render thread, compositor animations, parallel layout, off-thread data models, UI islands,
and dev-mode stall diagnostics implemented across hex-toolkit.
-->

# HexTk Multithreading Architecture (MT01–MT08)

HexTk implements a zero-C, `#![deny(unsafe_code)]` multithreading architecture designed so user
applications keep every UI thread smooth at 120+ Hz without manual thread-pool plumbing, global
widget locks, or legacy GDK/GLib locking shims.

## Milestone Summary

| Milestone | Module(s) | Core Responsibility |
| --- | --- | --- |
| **MT01** | `src/concurrency.rs` | Persistent CPU, File I/O, and Network worker pools, panic isolation, `TaskScope`, `CancelToken`, `ThreadContext`, and default macro grammar (`thread!`, `work!`, `io!`, `net!`, `parallel!`). |
| **MT02** | `src/observable.rs` | Thread-safe frame-coalesced `Observable<T>` bindings and `Send + Sync` `UiProxy<W>` backed by per-`MainContext` weak `WidgetRegistry` + batched `UiCommandQueue`. |
| **MT03** | `src/gpu/render_thread.rs`, `src/gpu/canvas.rs` | Dedicated Render Thread (`RenderWorker<E>`, `RenderSurfaceHandle`) consuming `Send + Sync` `GpuDrawList` frames with damage coalescing and synchronous teardown fencing, plus `GpuCanvas` + `FrameProducer` for custom GPU threads. |
| **MT04** | `src/gpu/compositor.rs` | Retained `SceneTree` and incremental `SceneDiff` updates running autonomous 120 Hz compositor animations (`KineticScroll2D`, opacity, transform, border-radius, caret blink) and zero-UI-wakeup `CanvasStreamBinding`. |
| **MT05** | `src/layout_snapshot.rs`, `src/text_layout.rs`, `src/text_run.rs`, `src/text_renderer.rs`, `src/style_values.rs` | Sharded thread-safe font/glyph/mask/style caches, parallel paragraph text shaping, and flat-arena `LayoutSnapshot` parallel measure/allocate (`solve_parallel` bit-identical to `solve_sequential`). |
| **MT06** | `src/data_models.rs`, `src/tree_view.rs`, `src/column_store.rs`, `src/text_buffer.rs` | Frame-coalesced `UiStream<T>` (`TreeView::stream_rows`), immutable `ModelSnapshot<T>` + off-thread parallel filter/sort (`build_filtered_sorted_offload`), O(1) `SnapshotStore<T>`, and revision-checked `TextSnapshot` highlighting. |
| **MT07** | `src/island.rs`, `src/window.rs`, `src/window_group.rs` | Thread-per-Window UI Islands (`UiIsland`, `IslandHandle`, `Window::spawn_on_own_thread`, `WindowGroup::spawn_island`), `IslandEventRouter` demultiplexing, and cross-island broadcasts for `set_theme`, `set_effect_settings`, `set_motion_settings`, and `set_gpu_preference`. |
| **MT08** | `src/stall_detector.rs`, `examples/`, `tests/stress_mt08.rs` | Lock-free dev-mode UI-thread stall detector (`HEXTK_STALL_WARN_MS`), legacy `gdk_cairo.rs` audit, runnable examples, and multi-subsystem stress verification. |

## MT01: Specialized Pools & Default Concurrency Grammar

HexTk separates workloads into three persistent, panic-isolated worker lanes plus dedicated OS
threads:

- **CPU Pool (`WorkLane::Cpu`)**: Sized to available CPU cores for parallel compute, layout,
  shaping, sorting, and filtering (`work!`, `parallel!`, `offload`).
- **File I/O Pool (`WorkLane::FileIo`)**: Bounded worker pool for blocking disk reads/writes and
  debounced local queries (`io!`, `offload_io`).
- **Network / IPC Pool (`WorkLane::NetIo`)**: Separate worker pool for sockets, D-Bus, and timeout
  watchers so network latency never starves disk I/O or CPU jobs (`net!`, `offload_net`).
- **Dedicated Threads (`thread!`)**: Named OS threads with priority hints (`realtime`, `high`,
  `low`), interruptible `ThreadContext::sleep`, drift-free `ctx.every(10.ms())`, and display-paced
  `ctx.every_frame(&producer)`.

Lifetime and staleness safety are built into the grammar:

- `scope: &widget_or_scope` attaches tasks and threads to a `TaskScope` (every widget/window
  implements `AsTaskScope`), automatically cancelling work when the widget or window is destroyed.
- `key: "search"` enforces latest-wins semantics, cancelling prior in-flight work under the same
  key and dropping stale results before UI delivery.
- `debounce: 40.ms()` and `timeout: 250.ms()` cancel superseded or stalled operations cleanly.
- `ui(&context, &widget) => |value| { ... }` and `err(&context, &status) => |err| { ... }` marshal
  continuations safely onto the widget's owning `MainContext` via weak references.

## MT02: Reactive Bindings (`Observable<T>`) & `UiProxy<W>`

- `Observable<T>` stores an `Arc<T>` with an atomic dirty bit per subscriber. High-frequency
  writes from audio or sensor threads coalesce to at most one UI wake per turn and stop
  automatically when the target widget drops or `BindingHandle::unbind()` is called.
- `UiProxy<W>` is a `Send + Sync` handle backed by a per-`MainContext` weak `WidgetRegistry` and
  batched `UiCommandQueue`. Background threads never lock widgets; commands apply on the owning UI
  thread and return `Err(WidgetGone)` once the widget is destroyed.

## MT03: Dedicated Render Thread & `GpuCanvas`

- `GpuDrawList` and `GpuDrawOp` are `Send + Sync`, decoupling widget paint capture on the UI thread
  from Vulkan/OpenGL/CPU execution on `RenderWorker<E>`.
- Rapid submissions coalesce superseded frames while preserving damage regions. Dropping a
  `RenderSurfaceHandle` synchronously fences surface teardown on the render thread before the
  native window is destroyed.
- `GpuCanvas` exposes a `Send + Sync` `FrameProducer` supporting `CanvasFrame::Dmabuf` and
  `CanvasFrame::Rgba`. Custom GPU threads pace to display refresh via `ctx.every_frame(&surface)`
  and exit immediately when the canvas or window closes.

## MT04: Retained `SceneTree` & 120 Hz Compositor Animations

- `RenderWorker` hosts a retained `SceneTree` updated incrementally with `SceneDiff` and
  `LayerPropsPatch` (transform, opacity, clip, scroll offset, border radius).
- Compositor-safe properties and `KineticScroll2D`, `Opacity`, `Transform`, `BorderRadius`, and
  `CaretBlinkSpec` animate autonomously at 120 Hz on the render thread—even if the UI thread stalls
  for 150+ ms—while emitting only coarse `Started`/`Completed` lifecycle events.
- `CanvasStreamBinding` composites `FrameProducer` frames directly on the render thread with zero
  UI-thread wakeups.
- Global `MotionSettings::reduced()` snaps transitions immediately on the compositor.

## MT05: Sharded Caches, Parallel Text Shaping & `LayoutSnapshot`

- Glyph shaping, glyph coverage masks, font metrics, and `StylePropertyRegistry` caches are
  thread-safe and sharded for concurrent read/write access across CPU pool workers.
- `ShapedTextLayout::from_text` distributes multi-paragraph shaping across the CPU worker pool
  with output matching sequential paragraph shaping.
- `LayoutSnapshot` / `LayoutSnapshotBuilder` decouples container measurement and allocation from
  `Rc<RefCell<Widget>>` into a contiguous `Send + Sync` flat arena supporting `Box`, `Grid`,
  `FlowBox`, and `Paned`. `solve_parallel` executes independent subtrees on the CPU pool with
  bit-identical results to `solve_sequential`.

## MT06: Off-Thread Data Models & `TextSnapshot`

- `UiStream<T>` (`TreeView::stream_rows`, `UiStream::scoped`, `UiStream::channel`) coalesces high
  volume row ingestion into bounded per-frame batches (`DEFAULT_STREAM_MAX_BATCH_SIZE = 4_096`)
  and closes immediately when the owning widget or `TaskScope` is destroyed.
- `ModelSnapshot<T>` and `ModelIndexSnapshot` share immutable `Arc` row slices across threads.
  `build_filtered_offload`, `build_sorted_offload`, and `build_filtered_sorted_offload` compute
  views on the CPU worker pool, and `SnapshotStore<T>::swap_index` publishes them in O(1) with
  generation checks rejecting stale indices.
- `TextBuffer::text_snapshot()` returns a cached `Arc<TextSnapshot>` for off-thread syntax
  highlighting or analysis, applied back via revision-checked `TextStyleRange` updates.

## MT07: Thread-per-Window UI Islands

- Each UI OS thread owns one consolidated `UiIsland` holding its `MainContext`, `MainLoop`,
  `TaskScope`, style/effect/motion engines, and live window list.
- `Window::spawn_on_own_thread` and `WindowGroup::spawn_island` launch independent top-level
  windows on separate OS threads so a stall in one window never freezes another.
- `IslandEventRouter` demultiplexes native X11/Wayland/custom surface events directly to the
  owning island (`SurfaceRouteGuard` unregisters automatically on close).
- Global `set_theme`, `set_effect_settings`, `set_motion_settings`, and `set_gpu_preference`
  broadcast automatically to every active island.

## MT08: Dev-Mode Stall Detector & Verification

- `src/stall_detector.rs` provides a zero-overhead lock-free stall detector controlled by
  `HEXTK_STALL_WARN_MS` (or programmatically via `set_stall_warn_threshold_ms` and
  `set_stall_observer`).
- When disabled (`None` or `0`), `StallGuard::enter` performs a single relaxed atomic load and
  never calls `Instant::now()`.
- Hooked into `MainLoop::dispatch_source`, `MainContext::poll_task`, and `Signal::emit` to flag
  blocking UI callbacks and suggest `hex_toolkit::offload(...)`, `work!`, or `io!`.
- Runnable examples live under `examples/` (`audio_gpu_visualizer`, `async_search_debounce`,
  `streaming_100k_table`, `multi_island_windows`), and multi-subsystem stress tests live in
  `tests/stress_mt08.rs`.
