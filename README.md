# HexTk

**HexTk (Hex Toolkit)** is a GUI toolkit written in Rust, reimplementing GTK 3-style
widgets and desktop behavior through native Rust APIs. It brings together widget layout,
rendering, text, input and Linux desktop integration, with exact fractional scaling as a
shared part of the toolkit.

HexTk is in active development. GTK 3 behavioral compatibility, accessibility and platform
coverage are still evolving. The toolkit supports X11 widgets and native Wayland desktop and application surfaces.

## What it provides

- **Widgets and layouts:** windows, dialogs, menus, buttons, text controls, lists, trees,
  containers and UI construction from XML.
- **Styling and rendering:** CSS-based styling, fonts and text shaping, vector and image
  composition, CPU rendering and a Vulkan renderer.
- **High DPI:** rational per-output scales, logical and physical coordinate handling,
  density-aware assets, live scale changes, output hotplug and coordinated desktop policy ownership.
- **Desktop integration:** native X11 windows and input, clipboard and drag-and-drop,
  D-Bus services, notifications and session integration.
- **Desktop applications:** a display-scaling utility and a native component host for an
  Xfce-based session, including panels, desktop icons, settings and notifications.

The toolkit implementation and vendored shaping code are Rust. It uses operating-system
services and graphics drivers at explicit platform boundaries.

## Getting started

Install a current Rust toolchain with Cargo, then clone and build the project:

```sh
git clone https://github.com/NullMagic2/HexTk.git
cd HexTk
cargo build --locked
```

The Cargo package is named `hex-toolkit`; its library is imported as `hex_toolkit`.
[Cargo.toml](Cargo.toml) lists the dependencies, including the vendored `harfrust` source.

Run a small console example of callbacks and asynchronous dialog responses:

```sh
cargo run --locked --example async_response
```

Explore the native applications through their command-line help:

```sh
cargo run --locked --bin hextk-display-scaling -- --help
cargo run --locked --bin hextk-desktop-session -- --help
```

Native GUI applications need an X11 display. The selected Xfce session uses HexTk's native
Rust window manager together with `xfsettingsd` and `xfce4-session`. See the application guides for installation, session
selection and the boundaries of compatibility with other toolkits.

## Explore the project

| Path | Contents |
| --- | --- |
| [src/](src/) | Toolkit, rendering and platform integration. |
| [examples/](examples/) | Examples of toolkit APIs, rendering and desktop components. |
| [Display scaling](apps/display_scaling/README.md) | Per-output settings, installation and optional Xfce settings bridge. |
| [Native desktop session](apps/xfce_session/README.md) | Native desktop components and selected Xfce session setup. |
| [tests/](tests/) | Behavioral, compatibility and native integration tests. |
| [roadmaps/](roadmaps/) | Planned behavior and implementation progress. |
| [reports/](reports/) | Detailed implementation reports, audits and recorded verification. |
| [reference/](reference/) | Source provenance and third-party notices. |

## Development

[ARCHITECTURE.md](ARCHITECTURE.md) describes the module boundaries.
[STYLE_GUIDE.md](STYLE_GUIDE.md) documents the coding and contribution conventions.

Tests are organized under `tests/`. Native integration suites use private X servers and
session buses; their host tools include Xvfb or dummy-video Xorg, D-Bus, X11 utilities and,
for isolated desktop sessions, bubblewrap and Xfce services. Check each suite's prerequisites
before running it. [tools/verify_contracts.py](tools/verify_contracts.py) provides the existing
isolated verification workflow and report mapping.

## License

HexTk is licensed under **LGPL-2.0-or-later**; see [LICENSE](LICENSE).
The original license text is also retained in [COPYING](COPYING).
Third-party notices and provenance are retained in [reference/](reference/) and
[vendor/harfrust/](vendor/harfrust/).

The [native Wayland desktop API](docs/wayland.md) provides Rust xdg-shell application windows, layer surfaces, fractional output scaling, seat-authorized popups, bounded clipboard/DND streams, optional toplevel/workspace observations and declared working-color presentation. The compositor owns focus, policy and final output conversion. General widget toplevel windows and a native Hexface compositor remain separate work.

Shared desktop SDK services include typed Xfconf settings and locks, panel layout and
reservations, provider ownership, managed installation and scale publication. Hexface
consumes these library services from the installed development package; its current
application source lives in the separate [Hexface repository](https://github.com/NullMagic2/Hexface).
