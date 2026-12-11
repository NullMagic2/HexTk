<!--
Module: hex_toolkit.documentation.architecture
Purpose: Explain the pure Rust GTK3 conversion and its module boundaries.
Created: 2026-10-05
Architecture: Adapted from the FreeDOS PC-98 project's two-section architecture
format. STYLE_GUIDE.md owns coding rules; the generated HTML owns progress.
Note: Do not modify OVERVIEW unless explicitly requested by the user.
-->

## OVERVIEW

Hex Toolkit is an incomplete GTK3-compatible library implemented in pure Rust.
It contains no retained GTK C code, GTK/GLib bindings or legacy GTK fallback.
Modules separate widget ownership, layout, callbacks, asynchronous work and rendering.
Unsafe external Vulkan and Linux audio driver calls stay in documented private boundaries.

Rendering defaults to Vulkan when available, with parallel recording and explicit fallback identity.
Color profiles, fractional geometry, Windows dialog order and guarded scrolling share typed APIs.
Own mixer and asynchronous audio controls include PulseAudio compatibility and optional PCM ramps.
Full GTK3 classes, accessibility, text shaping, native integration and platform parity remain unfinished.

Testing is paused: new source remains uncompiled and receives no testing credit.
The report fingerprints source and separates implementation from historical executed evidence.
C-runtime replacement is deferred; Rust dependencies still use external OS/runtime services.
Keep OVERVIEW at 2–3 paragraphs of four source lines each; change this format only when requested.

## TREE

```text
hex-toolkit/
├── ARCHITECTURE.md       This overview and annotated tree
├── STYLE_GUIDE.md        Adapted reusable coding and documentation rules
├── Cargo.toml           Rust 2024 library manifest; audited Rust dependencies
├── Cargo.lock           Audited lock graph; latest additions await Cargo resolution
├── COPYING              Upstream LGPL license text, not implementation code
├── src/
│   ├── lib.rs           Public library exports and unsafe default denial
│   ├── identity.rs      Private checked owner identity allocation
│   ├── localization.rs Shared language/filename charset caches, bounded runtime conversion, numeric decimals, locale collation and GNU MO/paper metadata
│   ├── variant.rs      Owned action values, bounded variant text syntax and container type inference
│   ├── signal.rs        Typed disconnectable callbacks, blocking, stoppable emission and reentrant handler snapshots
│   ├── gdk_keymap.rs   Owned XKB/core mappings, consumed modifiers, native keymap queries and direction changes
│   ├── settings.rs     Display-shared settings, queued inputs, source priorities and widget consumers
│   ├── toolkit_init.rs gtk_init family, default display opening, settings/theme installation and gtk_test helpers
│   ├── places_sidebar.rs Owned location rows, filters, shortcuts, open actions and ordered drag/drop handlers
│   ├── numerable_icon.rs Owned icon badges, profiled raster composition and weak Image consumers
│   ├── shortcuts_window.rs Shortcut/search bodies, owner-window accelerator watches and close/search actions
│   ├── handle_box.rs   Actual dock/floating child ownership, local snapping and class callbacks
│   ├── icon_theme.rs   Explicit theme assets, symbolic PNG recoloring and asynchronous owned decoding
│   ├── legacy_style.rs Screen/RC styles, replaceable primitives, shared CSS gadget clips/icon images/shadows, frames/arrows, split-cursor policy and typed icon pixels
│   ├── accessibility.rs Owning container cells, model-qualified renderer cells, cache/class dispatch and relations
│   ├── gdk_values.rs    Explicit atom tables and owned 16-bit legacy color values
│   ├── gdk_desktop.rs   Weak native binding, inherited cursor themes, scale-specific cached cursor refresh and seat grab release
│   ├── gdk_offscreen.rs  Owned offscreen pixels/surfaces, embedding links and shared effective ancestry
│   ├── gdk_window.rs    Logical/root ownership, X11 shapes/hints/backgrounds, raster frames, input simulation and event filters
│   ├── invisible.rs     Owning InputOnly selection roots, actual native screen and lifecycle
│   ├── gdk_program.rs   Explicit program options, backend admission and native window defaults
│   ├── gdk_cairo.rs     Pure Rust raster contexts, shared byte-alpha conversion, frame-qualified paths/clips/sources and surfaces
│   ├── gdk_gl.rs        Explicit shared GL contexts and isolated system EGL pbuffer ownership
│   ├── gl_area.rs       Actual GL framebuffer widgets, callbacks and profiled readback composition
│   ├── gdk_drag.rs      XDND, RGBA-first owned drag windows, icon frames, data reads and completion
│   ├── application.rs   Application/window ownership, menus, accelerators and asynchronous session controls
│   ├── app_chooser.rs   Explicit application catalogs and concrete chooser controls
│   ├── clipboard.rs     Display-qualified providers, native target/locale queries and nested main-loop waits
│   ├── status_icon.rs   StatusNotifier snapshots, native Plug tray observations and caller-thread events
│   ├── popover.rs       Anchored content, mapped strong default restoration, modal grabs and Stack-backed submenu pages
│   ├── menu_button.rs   Toggle popup control over actual Menu/Popover bodies
│   ├── printing.rs      Callback pagination, real preview observers, deferred pages and PDF export
│   ├── gdk_device.rs    Native imports, root/window core/XI2 observations, no-output motion queries, seat grabs, tools and pads
│   ├── switch.rs        Delayed backend requests, caller-clock handle travel and geometry
│   ├── progress_bar.rs  Fraction/text/activity state, cadence and styled source geometry
│   ├── check_button.rs  Shared toggle body with mixed state and check/radio indicator presentation
│   ├── lock_button.rs   Observable permissions, cancellable asynchronous requests and actual Button updates
│   ├── link_button.rs   Actual Button, URI/visited state, handled link hooks and explicit open completion
│   ├── search_entry.rs  Entry realization, inherited search bindings, caller-clock debounce and search actions
│   ├── search_bar.rs    Revealer property phases, canonical notifications, weak Entry hooks and toolbar layout
│   ├── calendar.rs      Explicit dates/cells, details, keyboard focus and callback geometry
│   ├── local_time.rs    TZ/TZif local time and glibc LC_TIME data for today and week start
│   ├── radio_button.rs  Weak exclusive groups and recursive peer selection
│   ├── menu.rs          Owning shells/items, popup input/touch/keyboard state, mnemonic ancestry, grab-transfer windows, retained placement, attachments and tearoff sessions
│   ├── cell_renderer.rs Typed cell classes, ordered solid/gradient paints, text/toggle rendering, Entry editing and model attributes
│   ├── cell_area.rs     Shared renderer ownership, mixed-paint contexts/focus, Entry editors and model-backed CellView
│   ├── tool_item.rs     Concrete tool controls, shared packing, actual Button content trees, shell policies and palette drag binding
│   ├── info_bar.rs      Owned actions, message CSS/accessibility, primary-press defaults and close dispatch
│   ├── action_bar.rs    Owned start/end actions and replaceable centered content
│   ├── statusbar.rs     Context-qualified message stacks, real Label updates and class callbacks
│   ├── tree_view_column.rs Actual headers, packed cells, model sorting and cell geometry
│   ├── spin_button.rs   Numeric Entry, locale/Unicode conversion, update policies and activation class prefixes before inherited default routing
│   ├── dialog.rs        Owned dialogs, settings-bound headers/actions, native routing and recursive waits
│   ├── mount_operation.rs Owned password/question/process prompts, parent/screen services and asynchronous replies
│   ├── about_dialog.rs  Owned metadata, lazily built credit/license pages and explicit URI requests
│   ├── dialog_actions.rs Semantic action order and lower-right logical button layout
│   ├── dialog_buttons.rs Actual owning buttons, explicit responses, local input and paint captures
│   ├── context.rs       Local futures, main loops, nested waits, priority sources, timer/wait cancellation, event histories and native window registrations
│   ├── desktop_bus.rs   Safe bounded D-Bus wire messages and explicit session transport
│   ├── uri_launcher.rs Asynchronous portal URI opening, parent identity, response codes and Close on cancellation
│   ├── desktop_notifications.rs Owned notification images/actions, futures and global/product suppression
│   ├── system_tray.rs   Native StatusNotifierItem registration, properties and deferred input
│   ├── layout.rs        Native Rust natural-allocation behavior port
│   ├── widget/          Base widget state, Label/Button bodies and grouped WidgetState behavior
│   │   ├── mod.rs       Base state, lifecycle, class construction, parent claims and shared widget types
│   │   ├── label.rs     Concrete Label class, render services, measurement and mnemonic registration
│   │   ├── button.rs    Concrete Button/ToggleButton classes, caption/image content and activation
│   │   ├── signals.rs   Event dispatch, notify/child-notify, properties, actions and accelerators
│   │   ├── focus.rs     Focus, default, keyboard navigation, activation and mnemonics
│   │   ├── tooltip.rs   Tooltips, keyboard tooltip service, help and lazy accessibility objects
│   │   ├── state.rs     State flags, sensitivity, visibility, opacity and child visibility
│   │   ├── frame.rs     Size requests, allocation, layout queueing, frame clock and drawing
│   │   ├── native.rs    Native realization, windows, screens, input masks and parenting
│   │   ├── style.rs     Style classes, CSS nodes, style contexts, text contexts and layouts
│   │   └── dnd.rs       Selections, drag sources/destinations and drop data
│   ├── event_controller.rs Owned controllers, descendant/sibling native coordinate mapping and grab/sensitivity crossing delivery
│   ├── gesture.rs       Weak grouped sequence recognition, drag/pan/zoom and caller clocks
│   ├── list_box.rs      Owned rows, actual layout/cursor actions and ListModel factory binding
│   ├── flow_box.rs      Actual wrapping child layout, cursor actions and model factories
│   ├── color_chooser.rs Actual color controls, shared Settings palettes and screen-aware save hooks
│   ├── scale_button.rs Owned numeric popup controls, page-step buttons and explicit icon provider
│   ├── alignment.rs     Actual child class measurement/allocation, padding and fill policies
│   ├── unicode_normalization.rs Pinned Unicode normalization, composition and full case folding
│   ├── keysym.rs        Attributed legacy/Unicode symbols and qualified paired case conversion
│   ├── accelerator.rs   Key syntax, native group-aware bindings, callback groups and shortcut sections
│   ├── resources/gestures/ Unmodified upstream gesture PNG data, decoded and recolored by Rust
│   ├── action.rs        Actions/groups, Activatable factories, weak proxy records, incremental UI merges, hidden boundaries and tearoff/filler controls
│   ├── widget_tree.rs   Owned ordered hierarchy, reparenting and inherited properties
│   ├── widget_object.rs Shared Rc bodies, weak recovery, declared activation signals/typed receipts, action interfaces and child traversal
│   ├── widget_inspection.rs GTK-compatible inspection utilities over actual shared widget value interfaces
│   ├── xml.rs          Shared bounded XML arena, entities and streaming rich-text markup
│   ├── builder.rs      UI XML/files, custom Buildable hooks, object registries and callback symbols
│   ├── builder_classes.rs Built-in Builder class table: constructors, properties, children and signals
│   ├── widget_paint.rs  Scalar/shaped selection, Label placement/mnemonic visibility, link colors, clipped profiled raster images and mapped batches
│   ├── widget_box.rs    Box packing/CSS order, awaitable center replacement and committed allocations
│   ├── widget_box_measure.rs Contextual ordinary/center provider queries, per-operation caches and Box geometry
│   ├── fixed.rs          Fixed children and virtual Layout canvas with fractional scroll adjustments
│   ├── overlay.rs        Owning stacked children, main-only requests and pass-through picking
│   ├── event_box.rs      Owned child/X11 lifecycle and child geometry; windowed painting remains partial
│   ├── notebook.rs       Owning content/tab pages, class/page callbacks and header/content geometry
│   ├── container.rs      Class-dispatched real child admissions, packing, focus and border allocation
│   ├── assistant.rs      Concrete wizard pages, guarded flow and Windows-order action buttons
│   ├── tree_view.rs      Model-backed rows/headers, stable selection and deferred/animated scrolling
│   ├── icon_view.rs      FlowBox/CellArea item bodies and model-qualified selection/layout
│   ├── font_chooser.rs   Font catalogs, chooser controls, dialog headers and retained CSS on real FontButton caption Labels
│   ├── drawing_area.rs   Guarded draw callbacks, owned mixed paints/strokes and linear-sample scene preparation
│   ├── css.rs           Bounded CSS, sibling/negation selectors, scoped border/outline/image values, icon sources/transforms and URL identities
│   ├── css_image.rs     CSS image values: url, gradients, cross-fade, icon-theme images and layered backgrounds
│   ├── css_animation.rs CSS transitions and @keyframes animations on the frame clock
│   ├── resource_registry.rs Per-thread g_resources list: registered bundles plus builtin toolkit resources
│   ├── style_context.rs Acyclic CSS parents, menu gadget siblings, settings/DPI font values, frozen captures and change watches
│   ├── style_values.rs  Symbolic expressions, isolated Windows color reads and typed state styles
│   ├── widget_layout.rs Shared layout policy and GTK base signed geometry adjustments
│   ├── grid.rs          Owning grid/table layouts, typed properties and per-track geometry
│   ├── grid_layout.rs   Static GTK-derived track requests, allocation, baselines and RTL
│   ├── grid_measure.rs  Contextual provider passes, base policy and per-operation child caches
│   ├── paned.rs         Owned panes, async parenting, focus history, divider CSS and native viewports
│   ├── paned_layout.rs  GTK divider computation and independent viewport/content geometry
│   ├── paned_measure.rs Explicit contextual pane requests, base adjustment and allocation commits
│   ├── revealer.rs      Concrete child ownership and explicit caller-frame transitions
│   ├── revealer_layout.rs Padding/bin geometry, contextual requests and Revealer allocation commits
│   ├── stack.rs         Owning page class, measurement/allocation, weak focus restoration and scaled live transition captures
│   ├── stack_switcher.rs Actual radio controls, weak Stack binding and page metadata/selection sync
│   ├── stack_sidebar.rs Scrolling page labels and bidirectional Stack selection
│   ├── tooltip.rs       Owned Label/Image/custom tooltip content and pointer-area policy
│   ├── misc.rs          Shared alignment/padding and actual directional Arrow geometry
│   ├── button_box.rs    Button grouping, normalized requests and real child class allocations
│   ├── model_button.rs Concrete menu-style content and explicit checked/iconic indicator painting
│   ├── vector_path.rs   Bounded curves, rectangular clipping, filled-path intersection, flattening and exact line predicates
│   ├── font.rs          Owned TTC/OTC faces, static OpenType maps/metrics, numbered composite attachments and bounded quadratic/CFF1 cubic paths
│   ├── font_kerning.rs  Owned legacy horizontal pair/class tables and ordered adjustments
│   ├── text_run.rs      Scalar/exact-font shaping, shared line spacing/justification, empty tabs and glyph fills
│   ├── window.rs        Owning chrome, weak initial focus, clear/install focus phases, device deliveries, direct/action activation, Label/mnemonic visibility timers and native window controls
│   ├── inspector.rs     GTK's interactive debugger window, its warning dialog and debug settings
│   ├── window_group.rs  Window domains, retained ordinary/device grabs, ordered native crossings and child-first stack notifications
│   ├── header_bar.rs    Custom widgets, synced titles, source decoration plans and explicit control requests
│   ├── text_layout.rs   Shared itemization, aligned tabs, decorations, wrapping, source maps and fixed-unit cursor rectangles
│   ├── vector_render.rs Bounded solid/gradient/cropped image paints, interpolation policies and ordered bins
│   ├── vector_queue.rs  Typed render workers, RGBA/ICC/DMA_BUF ownership, three-slot scheduling and latest-pending supersession
│   ├── vector_cpu.rs    Parallel paint/image sampling, valid-circle roots, profile resolve and optional CPU ICC encoding
│   ├── vector_transform.rs Affine paths and linear/radial fields with rational scene scaling
│   ├── vector_stroke.rs Bounded cap/join/dash union geometry for one NonZero fill
│   ├── frame.rs         Owning Frame/AspectFrame slots, border CSS, layout and drawing
│   ├── frame_layout.rs  Source-derived frame geometry and contextual requests
│   ├── viewport.rs      Owned outer/view/bin windows, child/adjustment lifecycle and scroll geometry
│   ├── scroll_event.rs  Weak local scroll controller, bounded sequence history and velocity hooks
│   ├── scrolled_window.rs Coherent viewport/scrollbar ownership, visibility settling, touch gestures and kinetic motion
│   ├── kinetic_scroll.rs Fractional caller-clock decay/edge return, overshoot and position/velocity caps
│   ├── size_group.rs    Typed properties/notifications, weak memberships and transitive peer requests
│   ├── adjustment.rs    Finite numeric state, page clamping and typed observers
│   ├── range.rs         Nonanimated range actions, direction and weak source forwarding
│   ├── scale.rs         Concrete scale numeric policies, marks and source value/slider geometry
│   ├── scale_input.rs   Explicit pointer/key mapping, source frames and weak drags with grab offsets
│   ├── scrollbar.rs     Concrete source thumb/stepper geometry, shared axes and local input with Range drag leases
│   ├── separator.rs     Windowless separator classes, CSS measurement and clipped vector painting
│   ├── expander.rs      Concrete title/content ownership, disclosure gating, box-gadget layout and triangle frames
│   ├── spinner.rs       Windowless styled widget class, caller clock frames and shared faded vector spokes
│   ├── level_bar.rs     Finite levels/offsets, conservative layout intent and physical block rectangles
│   ├── editable.rs      Shared UTF-8 buffers, buffer replacement, independent endpoints and committed callbacks
│   ├── text_buffer.rs   Tagged edits, live range-copy callbacks, gravity marks and resolved attributes
│   ├── text_buffer_format.rs Native rich-text tagset encoding/decoding, live tags and embedded images
│   ├── cursor_blink.rs  Shared Entry/TextView caller-loop caret cadence, runtime loop timers and inactivity policy
│   ├── text_bidi.rs       Shared Unicode16 bidi classes, paragraph resolution and visual runs
│   ├── text_boundaries.rs Unicode16 letter/number categories and cursor/word/sentence/line maps
│   ├── im_context.rs    Owning IM classes, bounded compose includes and real Entry bindings
│   ├── im_context/compose_data.rs Builtin compose sequences generated from libX11's Compose table
│   ├── text_view.rs     Buffer-backed editing, run-last editable actions, visual text/image/anchor spans and per-font decorations
│   ├── text_attributes.rs Raw colors, resolved tag styles, exact-font metrics and line-owned decorations
│   ├── text_markup.rs   Shared markup decoding, style/link spans and mnemonic positions
│   ├── text_tag.rs      Ordered factories, original admissions, detailed notify queues and table priorities
│   ├── entry.rs         Shared editing, retained run-last activation/default classes, timed caret paint, IM attributes, shaped tabs and clipboard/popup services
│   ├── tree_path.rs     Owned row-index values and checked navigation
│   ├── list_model.rs    Typed flat rows, stable handles and committed order changes
│   ├── column_store.rs  Dynamic columns, persistent iterators, shared locale sorting, sort reorders and public row notifications
│   ├── tree_model.rs    Typed hierarchy, cached sibling positions, subtrees and strong row references
│   ├── tree_model_sort.rs Eager sibling sorting, stable source/proxy mappings and owned historical snapshots
│   ├── tree_model_filter.rs Predicate visibility, virtual roots, column services and eagerly rebuilt projections
│   ├── selection_data.rs Bounded text/URI/atom/PNG values, multibyte/extended Compound Text with owned private Big5 mappings and portal URI reads
│   ├── list_selection.rs Stable-handle selection policy and weak source reconciliation
│   ├── combo_box.rs     Stable selections, actual CellViews, owned Menu trees and explicit native popup binding
│   ├── entry_completion.rs Owned model matches, actions, renderer bindings and Entry prefix dispatch
│   ├── emoji_completion.rs Entry emoji completion popover over GTK's emoji names
│   ├── emoji_completion/emoji_data.rs Builtin English emoji table from GTK's emoji resource
│   ├── text_handle.rs   Touch selection handles in shaped popup windows
│   ├── magnifier.rs     Text magnifier shown above the touch selection handles
│   ├── icon_set.rs      Icon source policies, semantic sizes, premultiplied byte effects and owned variant factories
│   ├── print_settings.rs Printing values, native/supplied paper defaults, raw-byte files and page data
│   ├── recent.rs        Recent metadata, encoded filename display, caller-loop XBEL storage, chooser dialogs and Action menus
│   ├── file_filter.rs   Ordered file/recent rules, MIME relationships, UTF-8 globs and XDG MIME databases
│   ├── file_chooser.rs  Owned chooser controls, async files/folder creation and native-dialog semantics
│   ├── widget_path.rs   CSS ancestry/types/classes/state, regions and immutable sibling paths
│   ├── gdk_event.rs     Typed events, no-output motion requests, native serial-qualified hint rearming and explicit queues
│   ├── geometry.rs      Bounded dimensions and checked half-open pixel rectangles
│   ├── damage.rs        Inline conservative fractional invalidation and explicit full cap
│   ├── surface.rs       Owned CPU pixels/alpha masks, bounded byte blur, clipped compositing and blits
│   ├── png.rs           Bounded static PNG codecs, Adam7, DEFLATE and RGB ICC subset conversion
│   ├── jpeg.rs          Baseline and progressive JPEG decoding and baseline encoding
│   ├── image_save.rs    BMP, TIFF and ICO writers for pixbuf saving
│   ├── gif.rs           Animated GIF decoding
│   ├── xpm.rs           XPM image decoding
│   ├── svg.rs           SVG rendering on the vector backend with symbolic icon recoloring
│   ├── pixdata.rs       Bounded raw/RLE GdkPixdata headers, row storage and owned RGB(A) resource pixels
│   ├── image.rs         Owned raster widgets, pixops scaling, PNG/Pixdata loading, URL caches and profiled painting
│   ├── box_layout.rs    Visible child measurement and bounded box allocation
│   ├── input.rs         Weak targets, click-focus capture, focused text actions and original Label copy preparation
│   ├── color.rs         Bounded fractional RGB parsing, profile tagging, D65 transforms and blending
│   ├── icc.rs           Bounded RGB matrix/TRC profiles, relative D50 transforms and inverse-work metadata
│   ├── managed_renderer.rs Explicit final policy, bounded exact-profile packing cache and separate default readback
│   ├── scaling.rs       Exact fractional scale, edge snapping and outward damage
│   ├── vulkan.rs        Driver lifetimes, staged transfer/compute rendering, worker recording and reusable upload/readback pairs
│   ├── vulkan/compute.rs Cached shader pipeline, ordered layers and reusable device-local uploads/readback
│   ├── vulkan/vector_compute.rs SPIR-V cache, shared cropped image sampling, paired geometry/ICC uploads and parallel recording
│   ├── vulkan/dma_buf.rs Exact-format GPU export, owned ICC profiles, descriptors and retirement
│   ├── vulkan/presentation.rs Retained window/display surfaces, orientation/alpha policy and native timing
│   ├── vulkan/presentation/vector.rs Same-device staged/direct uploads, allocation fallback, caches and quarantine
│   ├── vulkan/presentation/color.rs Bounded exact ICC matrix/TRC shader payload and output identity
│   ├── vulkan/presentation/vector/flights.rs Three independent GPU slots, shared shader words and optional timing
│   ├── vulkan/tiles.rs  Safe bounded sparse tile indices and explicit flat policy
│   ├── renderer.rs      Default Vulkan, worker shader preparation, CPU fallback, explicit GPU ICC and scale
│   ├── frame_queue.rs   Persistent render thread, owned futures and backpressure
│   ├── presentation_worker.rs Automatic native pacing, three-flight request limit, FIFO control barriers and retained close outcomes
│   ├── frame_pacing.rs  Rational pacing, phased frame clocks and bounded presentation timing history
│   ├── audio.rs         Distinct virtual/HDA speaker layouts, own mixer and deferred controls
│   ├── audio_inventory.rs Identity/hotplug discovery and explicit asynchronous per-card activity qualification
│   ├── audio_policy.rs  V1/V2/V3 preferences, exact HDA rear-center identities and explicit inventory resolution
│   ├── audio_direct.rs  Scoped modes, guarded commits, explicit control locks and retired-service handoff
│   ├── audio_service.rs Same-user bounded Unix IPC, generation-owned streams and optional Rust mixing backend
│   ├── audio_realtime.rs Exclusive native FLOAT/ring sample steps, preallocated static DSP and explicit control handoff
│   ├── audio_stream.rs  Preallocated PCM rings, owned FLOAT frame-block pools and nonconsuming readiness
│   ├── audio_process.rs Shared significant-bit encoding, preallocated routes/gains and owned mixing progress
│   ├── audio_resample.rs Rational sinc conversion, explicit history transitions and numerical spectral admission
│   ├── audio_device.rs  Explicit native controls, descriptor-owned element locks, paired PCM/ELD observations and the caller control-node ABI seam
│   ├── audio_receiver.rs Bounded ELD parsing, jack availability, significant precision and receiver qualification
│   ├── audio_device_worker.rs Serialized native control queries/locks on one worker thread with owned futures
│   ├── audio_device/linux_uapi.rs Private Linux x86-64 control/discovery, native-or-node control dispatch, Unix credentials and kernel netlink ABI
│   ├── native_mixer.rs  Explicit gain and independent/shared/global mute bindings with guarded paired readbacks
│   ├── native_routes.rs Explicit enum recipes, paired reads/writes, labels/readbacks and shared event taint
│   ├── audio_channel_map.rs Native fixed/variable/paired TLV maps and preserved flags
│   ├── audio_pcm.rs     RW/flat mmap PCM, raw transfers, qualified DMA progress, signed nominal latency and the caller PCM-node ABI seam
│   ├── audio_pcm_worker/streaming.rs Finite interleaved/planar owned PCM and interrupt cancellation
│   ├── audio_pcm_worker/notified.rs Unique ring endpoints and wake-driven publication/capacity
│   ├── audio_pcm_worker/admission.rs Immediate worker-admission closure observers
│   ├── audio_pcm_worker/bridge.rs Interleaved/planar FLOAT and integer codecs, resampling and owned recovery
│   ├── audio_pcm_worker/mixer.rs Weak controls, finite/raw/notified repeated native mixes and recovery
│   ├── audio_pcm_worker.rs Bounded FIFO device worker, once-only futures and readiness-driven native transfers
│   ├── audio_session.rs Exact PCM setup, bound mixer/route attachments, sequential native writes and original errors
│   ├── audio_route_plan.rs Exact mode/map recipes, explicit target preparation and retained stage outcomes
│   ├── audio_route_executor.rs Actual ordered asynchronous route stages and owned recovery
│   ├── audio_pcm/linux_uapi.rs Private Linux x86-64 PCM ABI, ring mappings, synchronized pointer commits and native-or-node dispatch with padding-checked records
│   ├── xembed.rs        Bound plug/socket bodies, native ancestry queries and ordered embedding callbacks
│   ├── x11.rs           Safe wire requests, preserving size/close/input hints, ICC discovery and GPU imports
│   ├── x11/linux_uapi.rs Private Linux x86-64 ancillary descriptor-transfer ABI
│   ├── x11/composite.rs Manual native redirection, Damage repair and retained asynchronous retirement
│   ├── x11/input.rs     XI2 discovery, device classes/properties, pointer queries/warps and core-channel device grabs
│   ├── x11/cursor.rs    Shared ARGB/bitmap/glyph cursors, policy-qualified capabilities, owned animations, cursor leases and XFixes replacement
│   ├── x11/drag_grab.rs Scoped original-core drag grants, exact passive keys and mandatory retirement
│   ├── x11/error_trap.rs Nested native request/error intervals, checked barriers and retained asynchronous status
│   ├── x11/outputs.rs    RandR/ICC discovery, exact per-output policy, change tracking and renderer binding
│   ├── x11/xsettings.rs  Shared bounded native settings protocol, exact desktop names and owner-qualified snapshots
│   ├── x11/report.rs     Reported hint, window-control, focus, GPU-query and DRI3 requests with barrier evidence
│   ├── x11_selection.rs Typed text/URI/target reads, Label copy, Entry paste and MULTIPLE/INCR worker
│   ├── x11_selection/multiple.rs Requestor MULTIPLE preflight, correlation, children and retirement; owner serve reports
│   ├── x11_selection/typed.rs Decoded reads, UTF8/Label/Entry offers, Label copy claim and Entry paste futures
│   ├── x11_worker.rs    Owned native/ICC futures, FIFO job scheduling and mandatory destruction/unmap cleanup
│   ├── x11_window.rs    Window lifecycle, scaled defaults, advisory size/close/input hints and HeaderBar input
│   ├── x11_pixel.rs     Actual-visual TrueColor/ARGB tiles, safe byte encoding and native readback
│   ├── x11_output.rs    Raster/GPU output, tracked monitor ICC binding/rebinding, capacity waits and Present histories
│   ├── x11_input.rs     Native key/wheel/text routing, select-all stages and explicit focused clipboard actions
│   ├── x11_keyboard.rs  Bounded core keys/modifiers, Unicode actions and opt-in selection shortcuts
│   ├── pulse_audio.rs   Scoped mixer/application streams, guarded moves and bounded Unix event subscription
│   └── pulse_native.rs  Explicit cookie-authenticated native Unix framing, direct controls and copied PCM flow
├── vendor/harfrust/     Reviewed std-only Rust shaping, exact license and source provenance
├── tests/
│   ├── core.rs           Core integration-test entrypoint
│   ├── core/             Callbacks, async, allocation, adjustment and frame policies
│   ├── widgets.rs        Widget integration-test entrypoint
│   ├── widgets/          Widget state, input, Box layout and Windows dialog actions
│   ├── audio.rs          Audio integration-test entrypoint
│   ├── audio/            Virtual mixer, PCM transport and injected PulseAudio fixtures
│   ├── graphics.rs       Graphics integration-test entrypoint
│   └── graphics/         Pixel/color/scaling, renderer, Vulkan and safe tile policies
├── examples/
│   ├── custom_titlebar.rs Construction-only titlebar widgets and weak control requests
│   ├── custom_titlebar.ui Builder window content/titlebar and ordered side widgets
│   ├── async_response.rs  Executable console callback/future example
│   ├── notification_policy.rs Local suppressed submission and caller-owned preference JSON
│   ├── render_frame.rs    Actual headless rendering at 125% logical scale
│   ├── frame_benchmark.rs Release headless transfer latency workloads
│   ├── blend_benchmark.rs Release automatic ordered-blending completion timings
│   ├── sparse_benchmark.rs Release sparse ordered shader timings and output checksum
│   └── paced_frames.rs   Synthetic deadlines connected to real headless rendering
├── reference/
│   ├── ARCHITECTURE.md.original.txt   Unmodified borrowed document
│   ├── STYLE_GUIDE.md.original.txt    Unmodified borrowed document
│   ├── gesture-artwork-provenance.json Pinned upstream artwork URLs and hashes
│   └── provenance.json               Source locations and integrity hashes
├── tools/               Review merge, test verification and report regeneration
│   ├── merge_contract_reviews.py Explicit existing-row decisions and finite source hashes
│   ├── verify_contracts.py Xvfb test runs mapped to contract checks and catalog evidence
│   └── refresh_progress.py Current matrices, source identity and verified-check counts
├── reports/
│   ├── behavior_catalog.json         Generated upstream inventory plus enhancements
│   ├── test_contracts.json           Explicit test-to-acceptance mappings
│   ├── test_suite_inventory.json     Retained fixtures, consolidation and historical evidence
│   ├── test_results.json             Source fingerprints and actual execution evidence
│   ├── verified_summary.json         Verified-check counts for the current source fingerprint
│   ├── implementation_snapshot.json  Current source-only counts and untested fingerprint
│   ├── dependency_audit.json         Rust dependencies and source/build hashes
│   ├── performance.json              Fingerprinted transfer measurements and limits
│   ├── blend_performance.json        CPU/shader blend timings and precision context
│   ├── sparse_performance.json       Flat/tiled shader samples and output agreement
│   ├── audio-driver-design.html      Dedicated direct-device architecture proposal
│   ├── audio-driver-contracts.json   29 implementation contracts and 90 paused checks including hardware qualification
│   ├── gdk-platform-contracts.json   Reviewed status and native limits for the requested eight GDK scopes
│   ├── runs/                         Execution logs grouped by source fingerprint
│   └── progress.html                 Generated implementation/testing matrices
├── hex-toolkit-report.html           Generated workspace report with reports-relative data links
└── target/                           Generated build outputs, excluded from source packages

Workspace report generation: tools/refresh_progress.py reads source metadata, review
decisions and the verified-check summary. Testing credit comes only from
tools/verify_contracts.py, which runs cargo test on a private Xvfb display with a scratch
HOME and maps passing tests to checks through reports/test_contracts.json.
tools/merge_contract_reviews.py applies only explicitly reviewed existing catalog rows
whose declared source dependencies still match their recorded fingerprints.
```


## Shared desktop development services

The library exports typed desktop panel layout/reservation/visibility, settings-provider
leases, Xfconf values and locks, managed installation policy, and scale/appearance publication.
These reusable services live under src/ and are part of libhextk-dev. Hexface application
policy consumes the installed SDK separately. Source releases retain the library manifest;
the Debian directory-source manifest disables automatic executable/test discovery and
resolves its locked dependencies from the installed vendor directory.

Native Wayland services own background surfaces, fractional output geometry, current-seat
popups, bounded data-device streams, optional toplevel/workspace observations and declared
working-color presentation. Compositor policy and output conversion remain external
authorities. See docs/wayland.md for supported protocols and receipt/lifetime boundaries.
