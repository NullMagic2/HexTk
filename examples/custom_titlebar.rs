//! Module: hex_toolkit.examples.custom_titlebar
//! Purpose: Construct custom chrome with application widgets and weak action hooks.
//! Created: 2026-10-06
//! Architecture: HeaderBar owns side/center widgets; Window owns chrome and content.
//! This construction example creates no native window or rendering event loop.

use hex_toolkit::{Button, HeaderBar, Label, OwnedWidget, Window, WindowControlRequest};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let window = Window::new();
    let titlebar = HeaderBar::new()?;
    titlebar.set_subtitle(Some("Custom application titlebar"))?;

    let menu = Button::new("Menu");
    menu.widget().set_visible(true)?;
    titlebar.pack_start(&OwnedWidget::new(menu))?;

    let close = Button::new("Close");
    close.widget().set_visible(true)?;
    let weak_titlebar = titlebar.downgrade();
    close.connect_clicked(move |_| {
        if let Some(titlebar) = weak_titlebar.upgrade() {
            let _ = titlebar.request_window_action(WindowControlRequest::Close);
        }
    })?;
    titlebar.pack_end(&OwnedWidget::new(close))?;

    titlebar.connect_window_request(|request| {
        println!("Application window-control request: {:?}", request.action);
    });
    titlebar.widget().set_visible(true)?;
    window.set_titlebar(Some(&OwnedWidget::new(titlebar)))?;
    window.set_title(Some("Hex Toolkit"))?;

    let content = Label::new("Application content stays below the custom titlebar.");
    content.widget().set_visible(true)?;
    window.set_child(Some(&OwnedWidget::new(content)))?;
    window.widget().set_visible(true)?;
    Ok(())
}
