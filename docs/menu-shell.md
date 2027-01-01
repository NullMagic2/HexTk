# MenuShell

MenuShell is the structural base for MenuBar and Menu. It owns the ordered
menu items and coordinates input, selection, popup ancestry and activation.
The host owns measurement, placement and painting. The shell has no separate
surface or theme.

## Using the base

Use `bar.shell()` or `menu.shell()` for an existing widget. The handle keeps
the concrete host alive. Use `shell.downgrade()` in callbacks that the shell
or its children retain. The shell and host share one WidgetState.

```rust
use hex_toolkit::{Menu, MenuBar, MenuEnvironment, MenuItem, ToolkitError};

fn file_menu(env: &MenuEnvironment) -> Result<MenuBar, ToolkitError> {
    let bar = MenuBar::new(env);
    let file = MenuItem::new_with_mnemonic("_File")?;
    let commands = Menu::new(env)?;
    let open = MenuItem::new_with_mnemonic("_Open…")?;
    commands.shell().append(&open)?;
    file.set_submenu(Some(&commands))?;
    bar.shell().append(&file)?;
    open.widget().show()?;
    bar.widget().show_all()?;
    Ok(bar)
}
```

Use the application's MenuEnvironment for native popup windows. Use
`MenuShell::new` for a standalone structural tree. To customize a policy,
implement MenuShellClass and pass it to `MenuShell::with_class`. In an
override, call the matching base method (for example `select_item_default`)
to retain standard behavior without dispatching the same override again.

## Behavior

- A row belongs to one shell. Insertion rejects an existing parent or a cycle.
  Removing, hiding or disabling the selected row clears its highlight.
- Keyboard selection skips separators, hidden rows and unavailable actions.
  Arrow navigation wraps. Home and End select the first and last eligible rows.
  A signed movement counts eligible rows. A zero movement preserves selection.
- A submenu keeps its ancestor rows selected. Escape and the parent arrow
  close a nested submenu and leave its parent active. Escape at the first
  popup dismisses the cascade. The parent arrow follows text direction.
- A command fires once on activation. Closing the cascade releases input
  grabs. Callbacks may change selection while a previous row is deselected.
- Base status in the inventory records a documented implementation backed by
  focused tests. Code reuse is listed separately.

## Verification

Run `cargo test --test menu_shell` for the standalone and host contracts.
Run `xvfb-run -a cargo test --test menu_shell -- --ignored` for the native
File → Export as → JPEG cascade. The test drives keyboard events through
MenuShell, checks the mapped popup windows, reopens a dismissed submenu
and verifies the callback count and input release. The gallery previews
illustrate the selected path in Classic Light and Dark.
