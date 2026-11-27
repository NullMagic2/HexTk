//! Module: hex_toolkit.examples.display_scaling
//! Purpose: Run the native display-scaling controller and settings utility.
//! Created: 2026-11-26
//! Architecture: The named binary and compatibility example share one application module.

#[path = "../apps/display_scaling/controller.rs"]
mod controller;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    controller::run()
}
