# HexTk incremental rendering (RD01–RD08)

**Goal** — A local change should cost only the layout, painting and presentation needed to
display it correctly. Applications should get this behavior with the default settings.
Start with the existing frame clock, region tracking and renderers. Keep diagnostics out
of the normal drawing path and avoid polling or adding a second rendering system.

| ID | Milestone | Depends on | Status |
| --- | --- | --- | --- |
| RD01 | [Establish a reproducible baseline](#rd01-results) | — | Complete |
| RD02 | [Combine redraw requests per window and frame](#rd02-results) | RD01 | Complete |
| RD03 | [Separate painting, measurement and allocation](#rd03-results) | RD02 | Complete |
| RD04 | [Limit layout and style changes to affected widgets](#rd04-results) | RD03 | Complete |
| RD05 | [Skip covered backgrounds safely](#rd05-results) | RD02 | Complete |
| RD06 | [Eliminate redundant widget updates](#rd06-results) | RD04 | Complete |
| RD07 | [Verify native presentation and idle behavior](#rd07-results) | RD04, RD05, RD06 | Complete |
| RD08 | [Require regression checks for every base widget](#rd08-results) | RD07 | Complete |

Existing optimizations are starting points. Close each milestone with a linked test and
before/after evidence. If the existing code already passes, keep it and record the result.

## RD01 — Establish a reproducible baseline

- [x] Extend the [repaint checks](../drawing_tests/widget_damage.rs) to record requests, draw callbacks,
  measure and allocation calls, damaged area, changed pixels and native presentations separately.
  Count overlapping rectangles once per surface per frame. Record build, backend, scale and theme.
- [x] Compare the settled partial frame with a forced full render of the same state. Exclude
  that reference render from the measurements. Report unavailable native metrics as unmeasured.
- [x] Reproduce `file_preview_repaints_only_changed_content` at 1×. A 160 × 100 replacement
  damages one rectangle of 16,000 pixels. An 8 × 6 edit damages 48 pixels. Repeating the image
  damages zero pixels. All three require zero window allocations.

### RD01 results

The [FilePreview fixture](../drawing_tests/widget_damage.rs) uses a 660 × 420 offscreen CPU window
at 1× with the split at 200, in Classic Light and Classic Dark. The run used the unoptimized
Cargo test profile on Linux with Rust 1.93.1. Every settled partial image matched its full
render pixel for pixel. All steps had **zero window allocations**. Native presentations
were unmeasured (`null` in the output), pending RD07.

| Operation | Paint requests | Layout requests | Measures | Allocations | Draw callbacks | Paints | Clips | Damaged px | Changed px, light / dark |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Load 160 × 100 | 4 | 8 | 4 | 3 | 8 | 1 | 2 | 17,386 | 16,332 / 16,332 |
| Repeat same buffer | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Replace 160 × 100 | 1 | 0 | 0 | 0 | 4 | 1 | 1 | 16,000 | 15,960 / 15,960 |
| Equal pixels in a new buffer | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Edit 8 × 6 | 1 | 0 | 0 | 0 | 4 | 1 | 1 | 48 | 48 / 48 |
| Replace with 90 × 300 | 4 | 8 | 4 | 3 | 14 | 1 | 4 | 33,772 | 25,605 / 32,817 |
| Clear | 4 | 8 | 4 | 3 | 8 | 1 | 2 | 26,472 | 25,557 / 25,557 |
| Clear again | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |

The same-size replacement gives one paint with four widget draw dispatches. Its damage
rectangle includes the rounded corners. The number of changed pixels depends on the
previous image and background. Use these values for this fixture only.

**Run the baseline fixture** from the repository root. The table records the original RD01
measurements. Later milestones can change the results. The first test emits one JSON record
per operation and theme, prefixed with `RD01`. The second checks the counters themselves.

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --features render-diagnostics --test widget_damage -- file_preview_repaints_only_changed_content render_counts_keep_surfaces_and_frames_separate --nocapture --test-threads=1
```

The [opt-in counters](../src/widget/frame.rs) count UI-thread requests to the frame clock
before coalescing, uncached axis measurements, class allocations and widget draw dispatches.
Each nonempty offscreen paint contributes its surface's final region once. In the calibration
test, four requests across two surfaces and two frames yield three paints and 350 damaged
pixels (150 + 100 + 100). The reference draws and initial setup are outside each sample.
Default builds compile out the counters.

Before RD01 the test tracked root clips and window allocations in one theme. It now applies
the theme to the whole widget tree, compares even unchanged inputs against a full render
and reports work separately. The existing 16,000, 48 and zero pixel damage checks still pass.

## RD02 — Combine redraw requests per window and frame

- [x] Audit [frame scheduling](../src/widget/frame.rs). Clip requests before scheduling work,
  merge overlaps and preserve gaps between distant regions. Ignore empty or fully clipped requests.
- [x] Test a burst of repeated and overlapping requests plus two distant edits. Expect one pending
  paint phase per affected window, no repaint between edits and no work in an untouched window.
  A request raised during painting must survive for the next frame and then settle.

### RD02 results

Each frame binding now forwards only the first paint request until paint starts. Subsequent
updates still contribute damage. Clearing the pending flag before callbacks lets a redraw
requested during painting run on the next frame. The existing surface region merges overlaps
without painting the space between distant edits. Empty or fully clipped widget regions
leave the frame clock and retained pixels alone.

| Scenario | Clock requests before | Clock requests after | Offscreen paints after | Damaged px after |
| --- | ---: | ---: | ---: | ---: |
| Empty region and two out-of-bounds edits | 3 | 0 | 0 | 0 |
| 67 requests plus one from a draw callback | 68 | 2 | 2 | 176 |
| FilePreview load | 4 | 1 | 1 | 17,386 |
| FilePreview change of dimensions | 4 | 1 | 1 | 33,772 |
| FilePreview clear | 4 | 1 | 1 | 26,472 |

The burst painted 170 pixels in three clips, then 6 pixels on the next frame and settled.
The paint counts and damaged areas were already correct before RD02. The improvement is
less scheduling work. All 16 FilePreview samples retained their RD01 pixel and layout counts.

The shared-clock test records two paint tree walks in frame one and one in frame two.
The untouched offscreen window skips traversal in the second frame. Native windows
still service direct exposure requests. The native menu test passed on Xvfb. Presentation
counts remain unmeasured until RD07.

Run the [RD02 checks](../drawing_tests/widget_damage.rs) with the baseline fixture.

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --features render-diagnostics --test widget_damage -- paint_burst clipped_requests render_counts file_preview_repaints --nocapture --test-threads=1
```

## RD03 — Separate painting, measurement and allocation

- [x] Keep `queue_draw()` local to the widget and `queue_draw_area()` local to its clip.
  Remove unconditional whole-widget paints from `queue_resize()` and `queue_allocate()`
  where the layout result and explicit visual changes provide sufficient damage information.
- [x] Verify that paint-only updates skip layout, allocation-only moves skip measurement and
  expose both old and new bounds. Unchanged geometry alone should cause no paint. A content
  change with unchanged geometry must still appear.

### RD03 results

`queue_resize()` requests measurement and layout. `queue_allocate()` reuses valid size
requests. Allocation damages changed bounds. Custom widgets that also change their
appearance should call `queue_draw_area()` for the affected pixels or `queue_draw()`
for the entire widget, even when they have already requested layout.

The [frame test](../drawing_tests/widget_damage.rs) moves a realized 12 × 20 widget inside a
96 × 20 offscreen CPU window at 1×. Counts cover one settled update in the debug build.

| Operation | RD02 damaged px | RD03 damaged px | RD03 measures | RD03 allocations | RD03 paints |
| --- | ---: | ---: | ---: | ---: | ---: |
| Draw a 3 × 4 area | 12 | 12 | 0 | 0 | 1 |
| Draw the widget | 240 | 240 | 0 | 0 | 1 |
| Allocate at unchanged bounds | 240 | 0 | 0 | 1 | 0 |
| Request size at unchanged bounds | 240 | 0 | 6 | 3 | 0 |
| Move between disjoint bounds | 480 | 480 | 0 | 1 | 1 |

A 3 × 4 paint combined with a size request still damages only 12 pixels. The move
repaints both positions and skips the gap. The moved widget and a same-size text
replacement match forced full renders. Reversing a progress bar updates its fill.
The 16 FilePreview samples retain their RD02 counts.

The [calendar check](../drawing_tests/calendar_editor.rs) verifies that adjacent dates share
one clip, separated dates keep two clips and focus stays within one day. The
[native popup check](../drawing_tests/classic_action_buttons.rs) on Xvfb verified that
reopening paints the frame and row hover paints just the affected row. Native
presentation counts remain unmeasured until RD07.

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --features render-diagnostics --test widget_damage -- layout_and_paint progress_vertical_endpoints file_preview_repaints --nocapture --test-threads=1
```

## RD04 — Limit layout and style changes to affected widgets

- [x] Check size dependencies before propagating layout requests through fixed-size containers.
  Preserve propagation when a child's preferred size can change an ancestor's layout.
- [x] Test Notebook tab hover, selection, a fixed-size preview and a growing label. Hover must
  leave page content untouched. Switching pages must skip unrelated hidden pages. A growing
  label must still move dependent siblings. Check genuine theme and scale changes separately.

### RD04 results

The [frame tests](../drawing_tests/widget_damage.rs) count requests sent to the frame clock,
measurements and allocations separately. Each row compares RD03 with RD04 in a 1×
offscreen CPU debug build. A layout request can validate style without running layout.

| Update | Layout requests | Measurements | Allocations |
| --- | ---: | ---: | ---: |
| Four tab pointer movements | 0 → 0 | 0 → 0 | 0 → 0 |
| Switch to a new page | 3 → 1 | 2 → 4 | 6 → 6 |
| Return to the first page | 4 → 1 | 0 → 2 | 5 → 5 |
| FilePreview load, resize or clear, each | 8 → 1 | 4 → 4 | 3 → 3 |
| Longer label | 3 → 1 | 6 → 6 | 4 → 4 |
| Text color with a cached text context | 4 → 1 | 6 → 0 | 3 → 0 |
| Larger font | 4 → 2 | 6 → 6 | 4 → 4 |

Tab hover painted two header regions totaling 2,624 pixels and left all pages untouched.
Each switch remeasures the notebook on both axes so a wrapped page can change its
sizing rules. Hidden pages receive no allocations. Each selection painted once and
matched a full render. Longer text and larger fonts moved the adjacent label.

FilePreview declares that children cannot change its preferred size. With a frame clock,
child layout stops there. All 16 Classic Light and Dark preview samples retained the
same pixel damage, paint counts and zero window allocations. Repeated resize requests
on one of two roots sharing a clock caused one layout tree walk. Separate tests cover
live theme changes and 1× → 2× → 1× scaling. Five native X11 checks passed under Xvfb.
Native presentation counts remain unmeasured until RD07.

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --features render-diagnostics --test widget_damage -- rd04_ notebook_hover file_preview_repaints render_counts_keep progress_follows_bound_theme --nocapture --test-threads=1
```

## RD05 — Skip covered backgrounds safely

- [x] Audit the existing `covers_clip` checks in Window, Paned and WidgetBox. Skip a backdrop
  only when an opaque child is known to cover the entire damaged region.
- [x] Count background draws for opaque coverage and require zero redundant fills. Compare
  transparent, rounded, overlapping and custom-drawn children against full renders in both
  Classic themes. Moving or clearing a child must restore the exposed background.

### RD05 results

The [coverage tests](../drawing_tests/covered_backgrounds.rs) compare each update with a fresh
full render in Classic Light and Classic Dark. The reference uses unhandled draw hooks
to force background painting. Counts below are background passes per update on the 1×
CPU surface. They exclude window trim, the splitter handle and native buffer clears.

| Damage or child | RD04 Window | RD05 Window | RD04 Paned | RD05 Paned |
| --- | ---: | ---: | ---: | ---: |
| Opaque interior | 0 | 0 | 1 | 1 |
| Opaque full width, full height or full window | 1 | 0 | 1 | 1 |
| Opaque child in a CSS window | 1 | 0 | 1 | 1 |
| Opaque pane inside another pane | 0 | 0 | 2 | 1 |
| Rounded or translucent pane | 1 | 1 | 1 | 1 |
| Overlapping panes with only partial opaque coverage | 1 | 1 | 2 | 2 |

WidgetBox has no backdrop of its own. Its existing check requires one child to cover
the entire clip. Paned keeps its background for children in separate native windows.
Fractional scales and transformed drawing retain the conservative background path.

Moving a 36 × 20 child between disjoint positions damages 1,440 pixels in one paint.
Removing it from an offset row previously left stale pixels on the clocked surface.
The parent now repaints the 720 exposed pixels in one paint. Both match a full render.

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --features render-diagnostics --test covered_backgrounds -- --nocapture
```

## RD06 — Eliminate redundant widget updates

- [x] Use cheap value or identity checks before invalidating. Preserve required notifications
  and object replacement semantics. Avoid scanning entire images or widget trees on each update.
- [x] Replay identical values, repeated pointer positions and unchanged selections. Require zero
  new paint or layout work. For real changes, verify that only affected rows, tabs, swatches or
  image regions redraw. Remove local workarounds only where the shared behavior passes the test.

### RD06 results

The [frame tests](../drawing_tests/widget_damage.rs) replay the same operations on the 1×
offscreen CPU renderer. Pixel counts measure the area repainted per operation.
The list uses a 240 × 240 window with five rows. Each partial update matches a
full render, including moves across two untouched rows.

| Operation | RD05 pixels | RD06 pixels |
| --- | ---: | ---: |
| Enter one row | 57,600 | 8,568 |
| Move between distant rows | 57,600 | 17,136 |
| Click the selected row | 57,600 | 8,568 |
| Activate it again with the same focus | 8,568 | 0 |
| Set the same image buffer | 2,304 | 0 |
| Clear an already cleared image | 48 | 0 |

Repeating label text and attributes went from four measurements and two allocations
to zero. Repeated markup, pointer positions, row selection, current tab, swatch color
and shape, and preview contents all recorded zero paint and layout requests.
Activation and property notifications still fire. Real hover and selection changes
can schedule style validation but performed no measurements or allocations in the list.

[Image](../src/image.rs) now recognizes repeated pixel buffers by identity, so
FilePreview no longer needs its own check. Distinct native-size thumbnail buffers
are compared only up to 65,536 pixels. Larger replacements repaint the thumbnail
without a full pixel comparison. Both Classic themes retained the new buffer for
an identical 160 × 100 copy and repainted only 48 pixels for an 8 × 6 edit.
Native presentation counts remain part of RD07.

```sh
CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --offline --features render-diagnostics --test widget_damage -- rd06_ notebook_hover chooser_selection file_preview_repaints --nocapture --test-threads=1
```

## RD07 — Verify native presentation and idle behavior

- [x] Trace actual submissions at the native window and [render thread](../src/gpu/render_thread.rs)
  boundaries. Exercise CPU and accelerated rendering on X11 and Wayland where available. Record
  unsupported combinations explicitly. Report timings separately from deterministic work counts.
- [x] Require at most one presentation per affected surface per frame, zero for untouched surfaces
  and zero scheduled frames during 350 ms of settled idle time. Test popups as separate surfaces.
  Confirm that animation stops scheduling work after it ends and that the final update appears
  without another input event.

### RD07 results

The [native test](../drawing_tests/native_presentation.rs) runs a real event loop with two
windows and a separate native popup. The optional `render-diagnostics` feature counts
frame schedules, submissions per window and frame, CPU upload rectangles, Wayland
shared-memory commits and successful render-thread presents. Direct X11 CPU uploads
have no separate swap count. These measurements stop at the native API boundary.

| Operation | Before | After |
| --- | ---: | ---: |
| Wayland CPU commits for two disjoint clips | 2 | 1 |
| CPU rectangles uploaded for those clips | 2 | 2 |
| Submissions to the untouched window during animation | 0 | 0 |
| Final submission when stopping the spinner | 1 | 1 |

HexTk now uses its existing Wayland frame batch for disjoint CPU uploads to one
surface. The two small updates stay separate in memory. The compositor receives
one complete buffer. The [render-thread tests](../drawing_tests/render_thread.rs) also
verify that failed calls and intermediate GPU passes do not count as presents.

| Display | CPU | OpenGL | Vulkan |
| --- | --- | --- | --- |
| X11 via Xvfb | Passed | Passed, llvmpipe | Passed, llvmpipe |
| Wayland via headless Sway | Passed | Passed, llvmpipe | CPU fallback |

Mesa reported no hardware acceleration. Wayland Vulkan surface capability lookup
failed with `-1000000000`. The fallback passed the CPU checks. No physical GPU
or monitor scanout was tested. Popups used CPU rendering on both displays.

Across the six runs, a popup label change submitted one popup frame and zero
parent frames. Stopping the spinner submitted the final frame without another
input event. Readback matched the original pixels on X11 and Wayland SHM.
Wayland OpenGL exposes no swapchain readback through `read_image`, so the test
checks the stopped widget draw and successful render-thread presentation there.
Over 350 ms of settled idle time, all three windows had zero new schedules,
frames, submissions and presents. The 300 ms animation interval is an observation
window. Frame rate and elapsed time are not pass criteria.

Run once per renderer with `HEXTK_GPU=cpu`, `opengl` or `vulkan`. Use a running
isolated compositor for the Wayland command and check the reported active renderer.

```sh
export CARGO_PROFILE_DEV_DEBUG=0
GDK_BACKEND=x11 xvfb-run -a cargo test --locked --offline --features render-diagnostics --test native_presentation -- --ignored --nocapture
GDK_BACKEND=wayland cargo test --locked --offline --features render-diagnostics --test native_presentation -- --ignored --nocapture
cargo test --locked --offline --features render-diagnostics --test render_thread -- --test-threads=1
```

## RD08 — Require regression checks for every base widget

- [x] Map each base widget to a registered test for idle, repeated input and a representative
  visual change. Check damage bounds, unnecessary sibling draws, layout calls and visual parity.
  Run deterministic checks in CI and report native coverage separately.
- [x] Fail ordinary local interactions that cause full-window paints or unnecessary layout.
  Document legitimate broad changes such as first exposure, resize, theme changes and lost
  backing buffers. Review exceptions individually and remove redundant widget-specific code.

### RD08 results

The [base list](../drawing_tests/bases.rs) contains one named case per standardized
widget in the 68-base inventory. When promoting a widget, add its case here. Run
`widget_damage` with the filter `bases::` to isolate these checks. The shared
[fixture](../drawing_tests/widget_damage.rs) compares settled partial paints against
forced full paints on offscreen CPU surfaces. Reference paints are outside the counts.

- Embedded widgets enter and leave hover beside an unrelated sibling. Repeating each
  state and ticking at idle must do no work. The sibling must stay untouched. Static
  transitions allow one local paint. ToggleButton may finish its 110 ms transition
  in up to seven 20 ms ticks.
- Windows repair a deliberately corrupted 20 × 20 region after two matching requests
  in one frame. Exactly one 400-pixel clip must restore the original image. Reapplying
  the current opacity and settling must do no work.
- Before the fix, Button hover measured four times and allocated twice on a clocked
  offscreen tree. With style validation enabled there, local state changes require
  zero measurements and allocations. A style check can still schedule a layout phase.
  Scale now shares computed parent styles and builds mark groups only for populated
  sides. Its case runs on the default test thread stack.
- Full paints remain legitimate for first exposure, resize, theme or scale changes,
  and recovery after losing the backing buffer. RD07 tracks native presentation
  separately. Offscreen clips do not measure compositor or GPU work.

The RD08 rerun on Xvfb and headless Sway used the CPU renderer. Two disjoint
clips produced one frame, one submission and two uploads on each backend. Both
stayed idle for 350 ms. Wayland reported one presentation. X11 exposes no
presentation count in this probe.

Behavior and runtime tests live in `tests/`. Painting, damage and presentation suites
live in `drawing_tests/`. The `unit/` subdirectories keep private tests close to their
owning modules through test-only paths. Register integration targets in `Cargo.toml`
because automatic discovery is disabled. The Linux CI job runs the following gate.

```sh
cargo test --locked --features render-diagnostics --test widget_damage --test frame_damage --test covered_backgrounds --test file_preview --test parallel_layout -- --test-threads=1
```
