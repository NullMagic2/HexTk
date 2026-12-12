# XFCE roadmap for Hexface and HexTk

Updated 12 December 2026

## X11 and native Wayland

Make **Wayland** the primary long-term target. Keep **Hexface (X11)** available alongside
**Hexface (Wayland)** at login. Share Rust behavior and preferences through HexTk.
Preserve the selected session across upgrades and report unavailable backends explicitly.

| Goal | X11 | Native Wayland | Next work |
| --- | ---: | ---: | --- |
| DP01 · HexTk adapters | 100% | 50% | Extend desktop surfaces and input to application windows, dialogs and text input. |
| DP02 · Compositor | 100% | 0% | Replace Sway with the Rust Hexface compositor. |
| DP03 · Window management | 100% | 0% | Reuse floating placement, decorations, focus, workspaces and restore. |
| DP04 · Snapping | 100% | 0% | Port the layout solver, previews, picker, resistance and output transfers. |
| DP05 · Fractional scaling | 100% | 50% | Extend per-output desktop scaling to all windows, panels and input. |
| DP06 · Unified color | 100% | 50% | Connect ICC profiles and calibration to the native compositor. |
| DP07 · Panel and plugins | 100% | 0% | Replace Swaybar with the Rust bottom panel and its plugins. |
| DP08 · Settings | 100% | 0% | Connect display and device preferences to the compositor’s controls. |
| DP09 · Desktop | 100% | 50% | Finish layout import, positions, spanning, media, thumbnails and accessibility. |
| DP10 · Login and session | 100% | 50% | Extend managed desktop startup to panel supervision, save, restore and logout. |
| **Implementation across ten goals** | **100%** | **25%** | **Testing excluded** |

Each goal earns 100% for an implemented path, 50% for partial support or 0% for planned work.
These are equally weighted implementation estimates for this scope. Sway and Swaybar remain
development tools. Their features earn no Hexface implementation credit.

**XW01 · Optional XWayland compatibility.** A separate guest can run under Sway. Add guest
startup, window management, scaling, clipboard and drag transfers to the Hexface compositor.
Track this separately from native scores.

### Delivery and acceptance

1. Pin remaining protocol and plugin baselines under U08. Preserve the X11 session and extend HexTk.
2. Build the compositor and window manager, then integrate snapping, scaling and color.
3. Port the panel, plugins, settings and remaining desktop and session features.
4. Check X11 without a Wayland socket and native Wayland without DISPLAY, Sway or XWayland.
   Repeat with optional XWayland guests. Qualify mixed displays and real login before changing defaults.

The Hexface repository tracks these goals in `reports/xfce-rust-behavior-matrix.html#platform-roadmap`.
The X11 baseline below uses its original local identifiers.

## X11 HiDPI and snapping baseline

Minimum X11 scope, recorded 28 November 2026. Testing excluded.

| Area | Implementation · tests excluded |
| --- | ---: |
| **Desktop-wide X11 HiDPI** · H01–H10 + D01–D06 | **100%** |
| HexTk behavior · H01–H10 | **100%** |
| Desktop integration · D01–D06 | **100%** |
| **Window snapping** · S01–S08 | **100%** |

## HexTk behavior

| ID | Behavior | Implementation | Description |
| --- | --- | ---: | --- |
| H01 | Exact fractional scales | 100% | Rational backing scales and integer compatibility values are implemented. |
| H02 | Monitor following and hotplug | 100% | Windows follow output scale, including output removal/reconnect policy. |
| H03 | Logical and physical geometry | 100% | Logical client sizes, shared root coordinates and constrained-window bounds are separated. |
| H04 | Widget and frame propagation | 100% | Exact notifications reach subtrees and obsolete drawing contexts are retired. |
| H05 | Backing resources on the active rendering path | 100% | The active CPU/Vulkan raster → X11 upload path retires backing access on scale/size/reparent changes, guards acquisition/upload identity and retains full redraw after cancellation. |
| H06 | Native-detail desktop icons | 100% | Named icons and icon sets retain logical size while supplying native-resolution rasters. |
| H07 | Shared theme, font and asset behavior | 100% | Widget contexts inherit runtime CSS, fonts, resource images and the icon theme before realization and after reparent/screen changes. Density-qualified CSS assets preserve logical sizes; live theme revisions trigger redraw. The settings utility needs no manual style-tree binding. |
| H08 | Menus, tooltips and popovers used by the desktop | 100% | Menus/submenus follow moving and scrolling anchors and reflow on output changes. Native clipping, image replacement, tooltip retirement and popover re-anchoring use shared scale/placement rules. |
| H09 | Mouse/keyboard and descendant coordinates | 100% | Pointer conversion, descendant offsets and cross-window grab rewrites exist. |
| H10 | Cursors, drag and text-entry positioning | 100% | Default/device/action cursors use exact output density. Drag icons, widget rasters and hotspots follow the pointer output and hotplug. Entry/TextView publish logical carets with live native-client anchors. Themed cursors select native-detail source rasters for each output. |

## Desktop integration

| ID | Behavior | Implementation | Description |
| --- | --- | ---: | --- |
| D01 | Scale controller and settings | 100% | Per-connector preferences, explicit reset, publication to HexTk clients and a native settings utility exist. |
| D02 | Persistent installation and login startup | 100% | A named native executable installs with stable XDG settings/login launchers. Upgrades preserve preferences and disabled startup; managed removal disables restoration and retains preferences. |
| D03 | Exact-scale policy across the selected desktop UI | 100% | The chosen HexTk port replaces the affected GTK desktop UI with native fractional/mixed-output paths. Shared appearance, native-detail cursor assets, live policy changes and reconnects use HexTk services. The optional xfsettingsd bridge retains global compatibility settings for external clients. |
| D04 | Core desktop components consume the policy | 100% | The installed native session supplies per-output panels, tasks/workspaces, desktop files, application menus/finder/Run, display/appearance/preferences dialogs, session confirmations and notifications. Stable helper commands select these paths at login. Minimum desktop scope; optional legacy plugins and third-party applications retain their own toolkit behavior. |
| D05 | WM decorations and workareas | 100% | The selected session installs the native Rust WM. Frames, title text and cursors follow exact output scales and shared appearance. Physical panel reservations and EWMH struts feed per-output workareas consumed by HexTk. Maximize honors decorations and application size limits; fullscreen uses output bounds. Live scale/panel changes, logical restore sizes and output removal/reconnect are handled. |
| D06 | One coherent policy owner | 100% | One elected controller publishes across all X screens. Canonical configuration ownership, kernel locks and publication fencing prevent conflicting HexTk writers. Settings and CLI edits merge without losing unrelated changes. Standbys take over after owner failure; the selected session supervises and restarts its controller while preserving disabled startup. New clients and reconnects consume reconciled policy, including removal of obsolete overrides. |

## Window snapping

| ID | Behavior | Implementation | Description |
| --- | --- | ---: | --- |
| S01 | Wire snapping into the X11 WM | 100% | The selected native WM owns a shared Rust snap controller. Checked requests use physical frame placement; move candidates commit on primary release and cancel safely. Existing maximize decorations share the dispatcher. Client lifecycle, resize conflicts and stale targets are handled; native request/state properties expose the integration. |
| S02 | Layouts and placement constraints | 100% | Left/right/top/bottom halves, four quarters and maximize use the selected output's physical workarea after panel reservations. Shared split edges handle odd dimensions without gaps. Target-density decorations and legal client minimum/maximum, base/increment and aspect sizes fit inside each region. Constrained corners retain their selected edges; impossible fits leave placement unchanged. Native requests and capability discovery expose every layout. |
| S03 | Edge/corner dragging | 100% | Native titlebar moves detect physical output edges with density-scaled activation, edge and corner bands. Corners take priority; the pointer output chooses the constrained workarea layout across shared seams. Leaving a target or an impossible fit withdraws the candidate; release rechecks root coordinates and only the primary button commits. Escape/cancel restores the drag snapshot. Checked pointer/keyboard leases, resize exclusion and topology/lifecycle cancellation prevent stale placement and leaked grabs. |
| S04 | Snap preview | 100% | A hollow native-density outline shows the exact constrained frame that release will place, preserving the visible center. Narrow override-redirect strips use target-scale strokes without compositor dependence or full-window backing. Stable targets reuse resources; exposure and managed restacking preserve visibility. Target changes and every drag exit retire the outline before releasing input ownership. |
| S05 | Keyboard snapping | 100% | Super+Arrow selects and moves between the baseline half, quarter and maximize layouts for the active eligible client. Super+Shift+Arrow reapplies its layout on the nearest directional output using shared constraints and density. Observed lock modifiers and mapping refresh preserve exact binding ownership; extra Control/Alt and ambiguous Super roles are not captured. Conflicts remain with their existing owner, and shutdown retires only granted bindings. |
| S06 | Layout picker | 100% | Hover or secondary-click the maximize control, or use Super+Z, to open a native-density picker for all nine layouts. It fits the usable output area, disables impossible regions and routes pointer or keyboard choices through shared placement constraints. Escape/outside dismissal, ordinary maximize clicks, owner/display changes and shutdown retire the popup and its checked input lease. |
| S07 | Unsnap and restore geometry | 100% | First floating geometry retains its original density and output origin through repeated layouts, maximize and fullscreen. Explicit/EWMH restore and repeated Super+Down resolve it directly at the current scale, honor current hints and workareas, and preserve history if fitting fails. Drag-out waits for movement and keeps the titlebar under the pointer; Escape restores prior placement/history. Committed floating moves and border resizes establish a new baseline. |
| S08 | Mixed-output transitions and hotplug | 100% | Named layouts retain connector identity and re-fit after scale, position, panel/workarea, appearance and legal size-hint changes. HexTk clients preserve WM physical snap bounds during DPI reconciliation. Directional transfers and deterministic disconnect recovery retain floating history; reconnect keeps the recovered binding. Minimized and fullscreen paths preserve state. Impossible layouts recover as reachable floating windows with valid minimum, base, increment and aspect sizes. |

## Movement, hotplug and session behavior

| Path | Move between outputs | Output removal / reconnect | Login / new clients | Implementation boundary |
| --- | :---: | :---: | :---: | --- |
| HexTk window monitor following | Implemented | Implemented | Implemented | Existing toolkit discovery and shared native publication. |
| Visible default/custom tooltip tracking | Implemented | Implemented | — | Pending/visible windows retire on hide or destroy and reclamp on output-layout changes. |
| Popovers and required submenus | Implemented | Implemented | — | Menus/submenus and popovers consume per-output workareas and follow client geometry, output changes and scroll clipping. |
| Mouse/keyboard and descendant coordinates | Implemented | Implemented | — | Existing coordinate/grab machinery. |
| Inherited desktop cursors, drag and IME positioning | Implemented | Implemented | — | Native toolkit paths include stationary managed-drag refresh, fractional offscreen painting and IM anchor conversion. The selected native desktop consumes these paths. |
| Scale controller / installation | Implemented | Implemented | Implemented | Stable executable, settings launcher and XDG login entry share canonical preferences. One elected publisher reconciles policy; serialized editors, standby takeover and supervised restart preserve ownership. |
| External GTK/Xfce compatibility settings | Global settings | Shared settings refresh | Implemented | Optional shared appearance and uniform integer window scaling. External GTK applications keep global/integer rendering; the selected core desktop uses HexTk instead. |
| Core desktop components | Implemented | Implemented | Implemented | Installed native panel/desktop, menus, settings, required dialogs and notifications consume the exact-scale policy and native WM workareas. |
| WM decorations, reserved areas and window states | Implemented | Implemented | Implemented | Native frames and per-output panel reservations reflow with scale and topology. Maximize/fullscreen and logical-size restoration share physical placement; X11 save sets preserve clients if the WM exits. |
| Snapped windows | Implemented | Implemented | — | Named placements re-fit on their connector, transfer through the shared placement solver and recover to a fitting survivor on disconnect. Reconnect retains the replacement binding; floating history, minimized state and suspended fullscreen layouts survive. |

## Snapping behavior

| Interaction | Required result | State | Requirement |
| --- | --- | --- | --- |
| Submit an explicit native snap request | Validate and place a physical frame, or arm a move candidate for release through the shared WM controller. | Implemented | S01 |
| Drag to an edge or corner | Arm a constrained half/quarter or maximize target on the pointer output and commit on primary release; leaving or cancelling discards it. | Implemented | S02–S03 |
| Preview a pending drag target | Show the exact constrained physical frame at native target density; update or retire it with the pending drag state. | Implemented | S04 |
| Use keyboard snap controls | Super+Arrow navigates baseline layouts; Super+Shift+Arrow reapplies the layout on a directional output, respecting constraints and existing shortcut owners. | Implemented | S05 |
| Choose a layout from the maximize control | Open by hover, secondary click or Super+Z; choose an available region using pointer or keyboard and apply the shared constrained geometry. | Implemented | S06 |
| Unsnap or drag out | Restore the first floating geometry at the current density, preserving the titlebar grip during drag-out and prior state on cancellation; enforce current hints and workareas. | Implemented | S07 |
| Snap beside a panel or constrained application | Named layouts respect output workareas, target-density decorations and legal client size constraints; impossible fits are rejected. | Implemented | S02 |
| Move to a differently scaled output | Re-fit the selected layout with target-density decorations, workareas and hints; HexTk retains WM physical bounds and the first floating restore snapshot. | Implemented | S08 |
| Disconnect the snap output | Choose a fitting survivor and retain the layout; otherwise recover reachable floating geometry with retained restore history. Reconnect keeps the recovered connector; minimized/fullscreen state is preserved. | Implemented | S08 |
