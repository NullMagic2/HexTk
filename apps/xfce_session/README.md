# Native HexTk desktop components

The selected Xfce X11 session uses a Rust HexTk component host for its desktop UI. This is
the native port selected for D03, with D04 component adoption included. It avoids the global
integer window-scale constraint of retained GTK UI. The selected session uses the native Rust
HexTk window manager alongside the headless Xfce settings and session services.

| Desktop path | Native implementation |
| --- | --- |
| Window manager | Per-output native-density frames, titlebar controls, move/resize, task activation, workspaces, maximize/fullscreen and logical-size restoration. |
| Panel | Per-output panel, application menu, workspace chooser, show desktop, task activation/minimize/maximize/close, clock and session actions. |
| Desktop | Per-output background, file/folder icons, default-application file launches and context menu. |
| Application finder / Run | Search installed desktop entries, launch without fake file arguments, and run explicitly entered commands with quoted arguments. Command execution does not evaluate shell substitutions. |
| Settings | Shared display-scaling dialog, settings dashboard, appearance editor, panel height and desktop color/directory preferences. |
| Required session dialogs | Native logout, restart and shutdown confirmations, using Xfce's session service. |
| Notifications | Native bubbles, replacement, icons/image data, actions, dismissal, expiry, bounded output placement and overflow queuing. |

All these paths use the existing exact-scale widget, font, icon, menu and input services.
Panel/desktop surfaces keep physical output bounds while allocating logical content. Notifications
use bounded physical viewports; dialogs scroll when their contents exceed the available space.
The component host consumes the controller's published output metadata rather than maintaining
another continuous scale writer. Shared appearance and desktop preferences are observed live.

The WM consumes the same output metadata and appearance profile. Frame extents, cursor rasters
and title text follow exact output scales. Native panels publish physical reservations, including
internal edges in vertically stacked layouts; other docks use standard EWMH struts. The WM
publishes standard workareas plus per-output workareas that HexTk monitors and popup placement
consume. Maximization fits decorations inside that output's usable area and honors application
size limits. Fullscreen uses the whole output. Live scale, panel and output changes reflow these
states; restoration retains the saved logical client size. Core X11 save sets preserve application
windows if the WM exits unexpectedly.

Build both companion executables offline:

```sh
cargo build --offline --bin hextk-desktop-session --bin hextk-display-scaling
```

Install into a dedicated configuration root. The project staging installation uses
`work/desktop-session/config` and `work/desktop-session/prefix`; it does not activate the host login.
For an independent installation, choose absolute paths for the configuration root and prefix:

```sh
XDG_CONFIG_HOME=/absolute/native-profile \
  target/debug/hextk-desktop-session --install --prefix /absolute/native-prefix
```

Installation publishes stable executables, native settings launchers, helper commands, a session
descriptor and a private Xfce failsafe selection. The companion scale controller is installed
together, preserving any existing disabled login-restoration choice. Foreign files and symlinks
are refused. Upgrades preserve preferences and the selected Xfconf session configuration,
including its normal rewrite by Xfconf.

Launch the installed selection from an X11 login environment:

```sh
/absolute/native-prefix/bin/hextk-desktop-session --start-session
```

The starter restores its recorded XDG configuration/data roots and prepends its own helper
directory to the child session's PATH. The host and helpers use the recorded scale preferences.
Before launching Xfce it refuses an already managed display, creates a session bus when needed,
and starts the elected scale controller if login restoration is enabled. It supervises that child
and restarts it after a crash. The generated autostart entry detects this supervised session and
does not launch a duplicate watcher. A disabled restoration choice stays disabled.
The private `xfwm4` helper selects the native WM role of the installed Rust executable; it does
not load or patch the system Xfwm4. Existing managed installations gain this helper on upgrade,
while foreign commands and user-rewritten session configuration remain protected.
The session descriptor is staged under the data root's `xsessions` directory; deployment into a
display manager's session search path is a separate installation choice. Do not start a second
session inside an existing desktop on the same display.

Xfce starts the native WM and headless settings service first, then autostarts the native host. This
ordering avoids Xfce 4.20's D-Bus registration crash during failsafe client initialization.
The host reuses HexTk's native session-client support for end-session queries and termination.
The selected configuration masks the old panel, desktop and notification UI hosts.

Scale and appearance editors submit serialized merges to the shared policy protocol. Only the
elected controller publishes continuously; native components and the WM consume its output
metadata and canonical appearance profile. Additional standalone watchers follow the same owner
and can take over if it exits. Start a new installed session after upgrading to replace running
executables with the new versions.

`--appearance`, `--settings`, `--settings-manager`, `--applications`, `--panel-preferences`,
`--desktop-preferences` and `--logout-dialog` open individual native paths. `--help` lists
diagnostic options, including bounded lifetime and a native component status file.
`--window-manager` runs the WM directly on an otherwise unmanaged X11 display. It refuses a
display already owned by another WM; use an isolated server for development.

Use the same installation roots with `--uninstall` to remove only owned native selection files.
Output, appearance and desktop preferences are retained. The companion controller remains a
separately managed D02 installation and can be removed with its own uninstall command.

## Native snap controller

The WM owns a shared Rust snap controller. `DesktopWindowManager::request_snap` accepts an
explicit physical outer-frame rectangle, a named layout on a selected output, clear, restore,
or maximize-toggle command. The existing
maximize decoration uses this entry. Explicit placement uses the WM's output selection,
reservations, decorations and size hints; unsuitable clients or targets are rejected.

During a titlebar move, physical output edges automatically select a constrained layout.
Target detection uses the pointer's physical root coordinates and output density, independently
of which output contains most of the moving window. The selected layout still uses the usable
workarea after panel reservations. Crossing a shared output seam replaces the candidate;
leaving the edge band or finding an impossible fit withdraws it.

| Pointer target | Drag result |
| --- | --- |
| Left / right edge | Left / right half |
| Top edge | Maximize |
| Bottom edge | Bottom half |
| Output corner | Corresponding quarter, taking priority over adjacent edge layouts |

Edge bands are 8 logical pixels and corner bands 32 logical pixels at the target density.
Corner targeting still requires an edge hit. A move must travel at least 4 logical pixels on
either axis at its starting density before automatic targeting activates; clicks and tiny
jitter do not snap. Only primary-button release commits. The release coordinates are checked
again, so an obsolete motion candidate cannot commit after the pointer leaves its target.

Escape and the native move-cancel request discard the candidate and restore the starting
geometry, maximize state and prior snap placement. Pointer and keyboard grabs share the
backend's checked lease; refusal rolls back acquisition, and every exit retires ownership.
Resizing never arms an edge target. Output/workarea or appearance replacement cancels an active
drag; hiding, withdrawal and WM shutdown also discard pending targets. Explicit tool requests
remain available during a move until the next actual drag motion.

Snapping captures the first floating client rectangle, its exact scale and output origin.
Changing layouts, maximizing or entering/exiting fullscreen retains that snapshot. Restore
converts directly from its original density to the current output, rechecks current application
size hints and clamps the frame into the usable workarea. An impossible fit preserves history
and geometry. Standard EWMH restore and the maximize restore control use the same saved geometry.
Clear deliberately accepts the current geometry as the new baseline instead of restoring it.

A titlebar click or tiny jitter preserves the snapped/maximized state. Once movement crosses
the activation distance, drag-out restores the saved size under the pointer, retaining the
horizontal grip fraction and density-scaled titlebar offset. Crossing output densities derives
the size again from the original snapshot. Escape restores the prior placement, maximize state
and floating history. A committed floating move or border resize establishes a new baseline;
resnapping during a drag preserves the earlier floating snapshot. Cancelling a resize retains it.

A pending target has a hollow blue outline with a contrasting outer edge. Its physical bounds
are exactly the constrained frame that release will place, including the chosen output's
decoration and client-size limits. The three-logical-pixel stroke is rasterized at native target
density. A few narrow override-redirect windows leave the center uncovered and avoid requiring
a compositor or a full-window backing allocation. They never become managed clients or receive
focus; the drag retains input ownership until the outline is destroyed.

Unchanged targets reuse their pixels and native windows. Target changes replace the outline,
exposure repaints it, and managed restacking keeps it above client frames and panels. Leaving a
target, cancellation, release, constraints becoming impossible, hiding, topology changes and
client destruction remove it. If visual allocation fails, the target is withdrawn while the
ordinary move remains usable. `_HEXTK_WM_SNAP_PREVIEW` on the root reports
`version, client, x, y, width, height, scale numerator, scale denominator`, followed by the strip
window IDs; the property is absent when there is no preview.

The native WM also supplies keyboard placement for the active, mapped and visible client.
Docks, desktop surfaces, fullscreen and minimized windows are ignored. Pointer drags retain
their own keyboard lease and do not accept these actions.

| Shortcut | Placement |
| --- | --- |
| Super + Left / Right | Corresponding half; in a top/bottom half or quarter, select that side's quarter. |
| Super + Up | A side half or bottom quarter moves to its top quarter; bottom half moves to top half; otherwise maximize. |
| Super + Down | A side half or top quarter moves to its bottom quarter; bottom half restores the floating window; otherwise bottom half. |
| Super + Shift + Arrow | Reapply the current named layout on the nearest spatial output in that direction. Without a named layout, use the arrow's left/right half, maximize or bottom half. No wrapping. |
| Super + Z | Open the layout picker for the active eligible window. |

Hover the native maximize control for half a second, or click it with the secondary mouse
button, to open the same picker. Its nine region thumbnails render at the owner's output
density. The panel fits the usable workarea and moves above the control or shrinks its rows
when there is insufficient space below. It borrows the owner's native-density cursor and
does not become a task-list client.

Choose a region with the primary button, or navigate with arrows, Tab/Shift+Tab, Home and End,
then press Enter or Space. Regions that cannot satisfy the application's size constraints are
gray and cannot be chosen; keyboard navigation skips them. Escape or an outside primary click
dismisses the picker without changing placement. Clicking the maximize control while its picker
is open retains ordinary maximize/restore behavior. Owner hiding/destruction, geometry or hint
changes, display changes and shutdown close the panel and release its input lease.
`_HEXTK_WM_SNAP_PICKER` on the root reports `version, owner, popup, x, y, width, height, scale
numerator, scale denominator, selected cell plus one, enabled-cell mask`; cells follow the layout
ID order below, and zero selection means none. The property is absent while the picker is closed.

Keyboard actions use the same target-density decoration, workarea and client constraints as
dragging. Impossible fits preserve the existing placement. Output shortcuts reapply a layout;
logical unsnap restoration retains the first floating snapshot. Layouts also reflow after display and workarea changes.
Caps/Num/Scroll/Shift Lock variants follow the observed modifier map; extra Control or Alt do
not match. Ambiguous Super modifier roles are left unbound. Core first-column standard arrow
and Z keysyms and an unambiguous Super modifier are required, with at most 256 planned exact grabs.
Mapping changes retire obsolete grants, retain unchanged grants and retry conflicts without
stealing another client's bindings. Shutdown releases only recorded grants. The root's
`_HEXTK_WM_SNAP_KEYS` CARDINAL property reports `version, granted count, conflict count` and
is removed on clean shutdown.

Named placements retain their connector and layout through live density, workarea, appearance
and output-position changes. Reflow uses the current scale, decorations and application limits;
it leaves the original floating snapshot intact. Native HexTk windows read the published snap
state before scale reconciliation, retain WM physical bounds and refresh scaled size hints
without discarding a valid layout. Super+Shift+Arrow explicitly transfers the
layout using the same placement path. Minimized windows stay minimized, and fullscreen windows
retain their pending layout for exit from fullscreen.

If the connector disappears or can no longer fit the layout, recovery tries the nearest fitting
output, with deterministic geometry/primary/name ordering. A recovered window stays on its
replacement connector when the old display reconnects. If no output can fit, the window becomes
floating with a reachable titlebar and retained restore history. When even floating geometry
cannot fit, recovery finds a legal size honoring minimum, base, increment and aspect limits,
exposing the top-left grip while the window extends beyond the workarea. Invalid or natively
unrepresentable hints use bounded normal geometry. Custom physical frame requests return to
floating geometry when display geometry changes, since they carry no named layout intent.

Native clients can send a format-32 `_HEXTK_WM_SNAP` ClientMessage to the root, with the managed
client as its window and the normal substructure notify/redirect delivery masks. The root
advertises protocol version 1 in a CARDINAL property of that name and lists the request/state
atoms in `_NET_SUPPORTED`.
The root's `_HEXTK_WM_SNAP_LAYOUTS` CARDINAL property advertises the protocol version followed
by supported layout IDs; clients can check it before submitting the layout request.

| Request | Five 32-bit words |
| --- | --- |
| Clear placement, retaining current geometry | `0, 0, 0, 0, 0` |
| Explicit outer frame in physical root pixels | `1, x, y, width, height` |
| Toggle existing maximization | `2, 0, 0, 0, 0` |
| Named layout on the output containing a root point | `3, layout ID, root x, root y, 0` |
| Restore the saved floating geometry | `4, 0, 0, 0, 0` |

| Layout IDs | Regions in the selected output's usable area |
| --- | --- |
| 1 / 2 | Left / right half |
| 3 / 4 | Top / bottom half |
| 5 / 6 | Top-left / top-right quarter |
| 7 / 8 | Bottom-left / bottom-right quarter |
| 9 | Maximize, with both EWMH maximized states |

Layouts divide physical workareas after panel reservations. Shared split edges allocate odd
pixels to the right or bottom without gaps. Decorations use the target output's exact density
and stay inside the region. Client sizes honor minimum, maximum, base, increment and aspect
hints; the largest legal client area is selected. Constrained right/bottom layouts retain their
selected edges, leaving any spare space on the opposite side. An impossible fit is rejected
without changing the existing placement. Aspect calculations distinguish an explicitly supplied
base from a minimum-size fallback, following [ICCCM WM_NORMAL_HINTS](https://xorg.freedesktop.org/archive/current/doc/xorg-docs/icccm/icccm.html#WM_NORMAL_HINTS_Property).

Coordinates are signed two's-complement words within core X11's signed 16-bit position range;
sizes are positive and fit unsigned 16-bit geometry. The Rust request encoder checks these
limits. `_HEXTK_WM_SNAP_STATE` on the client reports six CARDINAL words:
`version, state, x, y, width, height`. State 0 is free, 1 is a pending candidate and 2 is placed;
free geometry words are zero. The visible outline follows pending controller state. The WM removes
this property on withdrawal. Invalid requests leave existing geometry intact.

The port covers the roadmap's minimum desktop paths. It does not provide the old C panel-plugin
ABI or complete Xfce feature parity. Optional plugins, arbitrary third-party applications and
their toolkit scaling behavior remain their own implementations. The native WM provides the
minimum session window-management paths rather than complete Xfwm4 feature parity. D05's
decoration/workarea paths, D06's session-wide policy ownership, S01's snap-controller hooks and
S02's constrained baseline layouts, S03's native edge/corner dragging, S04's exact target
preview, S05's keyboard placement, S06's layout picker and S07's floating restoration are
implemented, including S08's layout-preserving output transitions and hotplug recovery.
