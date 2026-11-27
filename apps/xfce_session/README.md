# Native HexTk desktop components

The selected Xfce X11 session uses a Rust HexTk component host for its desktop UI. This is
the native port selected for D03, with D04 component adoption included. It avoids the global
integer window-scale constraint of retained GTK UI. Xfwm4 and the headless Xfce settings and
session services remain in their existing roles.

| Desktop path | Native implementation |
| --- | --- |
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
The session descriptor is staged under the data root's `xsessions` directory; deployment into a
display manager's session search path is a separate installation choice. Do not start a second
session inside an existing desktop on the same display.

Xfce starts the WM and headless settings service first, then autostarts the native host. This
ordering avoids Xfce 4.20's D-Bus registration crash during failsafe client initialization.
The host reuses HexTk's native session-client support for end-session queries and termination.
The selected configuration masks the old panel, desktop and notification UI hosts.

`--appearance`, `--settings`, `--settings-manager`, `--applications`, `--panel-preferences`,
`--desktop-preferences` and `--logout-dialog` open individual native paths. `--help` lists
diagnostic options, including bounded lifetime and a native component status file.

Use the same installation roots with `--uninstall` to remove only owned native selection files.
Output, appearance and desktop preferences are retained. The companion controller remains a
separately managed D02 installation and can be removed with its own uninstall command.

The port covers the roadmap's minimum desktop paths. It does not provide the old C panel-plugin
ABI or complete Xfce feature parity. Optional plugins, arbitrary third-party applications and
their toolkit scaling behavior remain their own implementations. WM decoration/workarea
completion is D05; session-wide writer ownership is D06; window snapping remains S01–S08.
