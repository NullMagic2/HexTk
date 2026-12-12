<!--
Module: hex_toolkit.documentation.wayland
Purpose: Describe the native Wayland platform API and its qualified boundaries.
Created: 2026-12-10
Architecture: Public Rust services own protocol objects and SHM; a compositor owns presentation.
-->
# Native Wayland desktop services

`hex_toolkit::wayland` provides native Linux desktop and application clients without libwayland,
GTK or layer-shell bindings. It connects to a named compositor Unix socket, discovers
and admits protocol versions before creating surfaces, and reports the actual registry.
The desktop API includes background surfaces, seats and native popup grabs, core
clipboard/data-device transfers, optional window/workspace observations and declared
working-color presentation. General widget toplevel windows remain a separate API.
The current descriptor transport uses the existing Linux x86-64 system-runtime boundary.

`Client::connect_environment` requires `XDG_RUNTIME_DIR` and `WAYLAND_DISPLAY` and never
consults `DISPLAY`. `Client::from_stream` admits an explicitly owned test/session stream.
Both require a private runtime directory and finite I/O deadlines. Inherited
`WAYLAND_SOCKET` ownership is refused explicitly. Required protocols are `wl_compositor`
version 4, `wl_shm` with ARGB8888, and `zwlr_layer_shell_v1`. Missing or invalid required
support returns an error before background surfaces are created.

## Application windows

Use `Client::connect_application` for a normal application. This path requires
`xdg_wm_base`, a compositor, shared memory and an admitted output. It does not
bind the desktop layer shell. Call `create_toplevel` with a title, application
ID and preferred logical size. Wait for a current `Event::Configure` before
painting. A compositor can choose the size and placement. Surface enter events
update the output identity and invalidate previous presentation receipts.

An incoming activation token can be passed to `activate_toplevel`. To launch
another application, use `launch_token` with a recent focused seat press and
pass the result only to the child through `XDG_ACTIVATION_TOKEN`. Missing
activation support yields no token. The compositor determines focus.
`create_popup` accepts a configured application parent and a current press.
Retiring the parent retires its popup children first.

This API accepts client-rendered frames. Porting the general widget window
adapter and integrating an external accessibility bridge are separate tasks.

## Desktop backgrounds

Each admitted output has a distinct compositor identity. `create_background` selects
the background layer, all four anchors, full-output exclusive-zone behavior and no
keyboard/input region. Its first commit has no buffer. A configure is acknowledged
before a `Configure` receipt can authorize presentation. Logical dimensions, physical
buffer dimensions, scale in 120ths and transform are distinct fields. Fractional
presentation uses `wp_fractional_scale_v1` with `wp_viewporter`, buffer scale 1 and a
logical viewport destination; absent optional protocols retain integer-scale behavior
without claiming fractional availability. Logical positions come from xdg-output,
with unknown positions preserved rather than invented from X11 root coordinates.

Only the latest output/configure/scale generation can authorize `present`. Clients
supply premultiplied native ARGB8888 pixels in buffer orientation. `Geometry::buffer_point`
maps surface-oriented pixels through rotations and reflections. Buffers and transferred
file descriptors have bounded storage and stay owned until compositor release. Saturated
buffer budgets return `WouldBlock`; no unreleased buffer is reused. Output removal,
closed surfaces and disconnection retire old receipts. Reconnection requires a fresh
client and registry admission. No automatic connection replay or X11 fallback occurs.

The standalone protocol tests use an independent Python socket fixture. The explicit
private-compositor test additionally observes real headless Sway/Grim pixels across
100/125/150/175/200 percent, mixed outputs, rotations and reflection. It runs without
DISPLAY or XWayland. Test tools are external qualification fixtures, not SDK dependencies.
Physical hardware, full widget/input support and a native Hexface compositor are not
inferred from those observations.

`interactive_surface` opts a background into pointer events and layer-shell version 4
on-demand keyboard focus. Input receipts identify one connection, seat, surface, focus
generation and press serial. Root popups require a fresh receipt; nested popups inherit
only an active compositor popup grab. Positioners let the compositor slide, flip and
resize menus. Destroying a root retires its descendants before its own popup role.
Keyboard maps arrive through owned descriptors and are read from offset zero. Only
resolved symbol groups are admitted; unknown expressions expose unavailable keys rather
than substituting a US layout. Full XKB compose/IME interpretation remains separate.

Core `wl_data_device_manager` version 3 provides clipboard and DND data. Sources retain
literal MIME payloads; bounded nonblocking descriptor streams retire on cancellation,
offer replacement, seat/device changes, focus loss, timeout or surface retirement.
Data receipts cannot cross client connections. A native drag additionally requires its
still-active first-button implicit grab. Receiving a payload does not prove that a file
operation completed: the caller must invoke `finish_drop` only after its operation's
completion authority permits it. The SDK never deletes source files. DirectSave, primary
selection, privileged clipboard management and XWayland bridging are not implied.

Optional `zwlr_foreign_toplevel_manager_v1` version 3 and `ext_workspace_manager_v1`
version 1 supply atomic `done` snapshots. Private handle receipts fence actions against
closed objects, manager replacement and connection identity. Workspace capabilities are
checked against both published and currently staged policy. Sending a request does not
change observed state or prove compositor acceptance. Missing geometry, workspace
membership and universal workareas remain unknown; no synthetic EWMH state is supplied.

Optional color-management-v1 declares one shared working sRGB description only after
the compositor admits its primaries, transfer and relative-colorimetric intent. The
compositor owns output profiles and final conversion. Color receipts fence configured
surface, working-description and output-description generations. Missing/rejected color
support falls back recoverably to compositor-default interpretation with unified color
support unavailable. Opaque output description identities and protocol checks do not
qualify physical calibration or a compositor's ICC transform.

Protocol references: [Wayland core](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml),
[layer shell](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/master/unstable/wlr-layer-shell-unstable-v1.xml),
[fractional scale](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/staging/fractional-scale/fractional-scale-v1.xml),
[viewporter](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/viewporter/viewporter.xml).

Additional protocol references: [xdg-shell](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/xdg-shell/xdg-shell.xml),
[foreign toplevel](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/master/unstable/wlr-foreign-toplevel-management-unstable-v1.xml),
[ext workspace](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/staging/ext-workspace/ext-workspace-v1.xml),
[color management](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/staging/color-management/color-management-v1.xml).

SDK core tests remain in this repository. Native panel UI tests use the separate
Hexface application and are opt-in: set HEXFACE_BIN_DIR to that application's
installed-SDK build directory, then run the explicitly ignored panel integration
scenarios. An SDK build or a passing Wayland fixture does not qualify every desktop
application UI behavior.
