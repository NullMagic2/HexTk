<!--
Module: hex_toolkit.documentation.wayland
Purpose: Describe the native Wayland platform API and its qualified boundaries.
Created: 2026-12-10
Architecture: Public Rust services own protocol objects and SHM; a compositor owns presentation.
-->
# Native Wayland background and output services

`hex_toolkit::wayland` provides a Linux native background client without libwayland,
GTK or layer-shell bindings. It connects to a named compositor Unix socket, discovers
and admits protocol versions before creating surfaces, and reports the actual registry.
This is a background/output platform API. General widget windows, seat/popup dispatch,
clipboard/DND, window/workspace policy and compositor color management remain separate.
The current descriptor transport uses the existing Linux x86-64 system-runtime boundary.

`Client::connect_environment` requires `XDG_RUNTIME_DIR` and `WAYLAND_DISPLAY` and never
consults `DISPLAY`. `Client::from_stream` admits an explicitly owned test/session stream.
Both require a private runtime directory and finite I/O deadlines. Inherited
`WAYLAND_SOCKET` ownership is refused explicitly. Required protocols are `wl_compositor`
version 4, `wl_shm` with ARGB8888, and `zwlr_layer_shell_v1`. Missing or invalid required
support returns an error before background surfaces are created.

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

Protocol references: [Wayland core](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml),
[layer shell](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/master/unstable/wlr-layer-shell-unstable-v1.xml),
[fractional scale](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/staging/fractional-scale/fractional-scale-v1.xml),
[viewporter](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/viewporter/viewporter.xml).
