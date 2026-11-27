//! Module: hex_toolkit.bin.hextk_desktop_session
//! Purpose: Run the native desktop components that replace selected GTK Xfce UI paths.
//! Created: 2026-11-26
//! Architecture: The shared application owns panel, desktop, settings and dialog windows;
//! HexTk's existing X11 backend owns fractional rendering and input.

#[path = "../../apps/xfce_session/mod.rs"]
mod desktop;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    desktop::run()
}
