# X11 HiDPI · Window snapping

> **Scope:** Minimum X11 work for desktop-wide HiDPI and window snapping.  
> **Progress:** Delivered **100%** · Partial **50%** · Planned **0%**. Testing excluded.  
> **Updated:** 26 November 2026.

## Implementation progress

| Area | Implementation · tests excluded |
| --- | ---: |
| **Desktop-wide X11 HiDPI** · H01–H10 + D01–D06 | **94%** |
| HexTk behavior · H01–H10 | **100%** |
| Desktop integration · D01–D06 | **83%** |
| **Window snapping** · S01–S08 | **0%** |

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
| D05 | WM decorations and workareas | 50% | Toolkit WM bridges exist. Finish per-output decoration geometry, reserved panel areas and maximize/fullscreen/workarea integration in the selected WM. |
| D06 | One coherent policy owner | 50% | Preference storage/publication exist. Define the session controller and writer ownership so settings updates, new clients and reconnects converge without conflicting writers. |

## Window snapping

| ID | Behavior | Implementation | Description |
| --- | --- | ---: | --- |
| S01 | Wire snapping into the X11 WM | 0% | Implement the snap policy/controller and connect it to the selected WM input, placement and decoration hooks. |
| S02 | Layouts and placement constraints | 0% | Provide halves, quarters and maximize layouts using per-output workareas, window size limits, decorations and reserved panel space. |
| S03 | Edge/corner dragging | 0% | Detect edge/corner targets and commit placement on release using correct root/device coordinates. |
| S04 | Snap preview | 0% | Show a correctly scaled preview of the placement that will be committed. |
| S05 | Keyboard snapping | 0% | Provide keyboard placement and movement between the baseline layouts. |
| S06 | Layout picker | 0% | Provide the baseline maximize-control/layout picker and apply the chosen region. |
| S07 | Unsnap and restore geometry | 0% | Restore prior geometry on unsnap/drag-out and preserve its logical size across scale changes. |
| S08 | Mixed-output transitions and hotplug | 0% | Move snapped windows between differently scaled outputs and recover valid placement when an output disappears. |

## Movement, hotplug and session behavior

| Path | Move between outputs | Output removal / reconnect | Login / new clients | Implementation boundary |
| --- | :---: | :---: | :---: | --- |
| HexTk window monitor following | Implemented | Implemented | Implemented | Existing toolkit discovery and shared native publication. |
| Visible default/custom tooltip tracking | Implemented | Implemented | — | Pending/visible windows retire on hide or destroy and reclamp on output-layout changes. |
| Popovers and required submenus | Implemented | Implemented | — | Menus/submenus reflow on output changes; popovers follow client geometry and scroll clipping. WM recovery remains D05. |
| Mouse/keyboard and descendant coordinates | Implemented | Implemented | — | Existing coordinate/grab machinery. |
| Inherited desktop cursors, drag and IME positioning | Implemented | Implemented | — | Native toolkit paths include stationary managed-drag refresh, fractional offscreen painting and IM anchor conversion. The selected native desktop consumes these paths. |
| Scale controller / installation | Implemented | Implemented | Implemented | Stable executable, settings launcher and XDG login entry are installed together. Cross-component writer ownership remains D06. |
| External GTK/Xfce compatibility settings | Global settings | Shared settings refresh | Implemented | Optional shared appearance and uniform integer window scaling. External GTK applications keep global/integer rendering; the selected core desktop uses HexTk instead. |
| Core desktop components | Implemented | Implemented | Implemented | Installed native panel/desktop, menus, settings, required dialogs and notifications consume the exact-scale policy (D03/D04). WM decoration/workarea completion remains D05. |
| Snapped windows | Open | Open | — | Implement placement and restore policy in the WM. |

## Snapping behavior

| Interaction | Required result | State | Requirement |
| --- | --- | --- | --- |
| Drag to an edge or corner | Preview and commit a half/quarter layout on the selected output. | Open | S02–S04 |
| Use keyboard snap controls | Place or move a window through the baseline layouts. | Open | S05 |
| Choose a layout from the maximize control | Select a baseline region and apply its constrained geometry. | Open | S06 |
| Unsnap or drag out | Restore the saved logical window size/position appropriately. | Open | S07 |
| Snap beside a panel or constrained application | Respect reserved areas, decorations and minimum/maximum sizes. | Open | S02 |
| Move to a differently scaled output | Recompute physical placement while preserving logical restore geometry. | Open | S08 |
| Disconnect the snap output | Recover a valid visible placement on a remaining output. | Open | S08 |
