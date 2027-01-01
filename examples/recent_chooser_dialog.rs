//! Run with `cargo run --example recent_chooser_dialog`. Prints the chosen URI.
//! Append `-- --no-thumbnails` to use file icons only.
use hex_toolkit::{RecentChooserDialog, application::ApplicationRuntime, toolkit_init::GtkInitialization};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = ApplicationRuntime::default();
    let init = GtkInitialization::new(&runtime);
    let ctx = runtime.context();
    let timeout = Duration::from_secs(5);
    let mut args = std::env::args().collect();
    if !ctx.wait_future(init.init_check(&mut args), timeout)? {
        return Err("Could not open the desktop display".into());
    }
    let screen = runtime.display_manager().get_default_screen().ok_or("No default screen")?;
    hex_toolkit::theme::default_style_engine().bind_screen(&init.style_environment(), &screen.identity());
    let dialog = ctx.wait_future(RecentChooserDialog::for_application(&runtime, None), timeout)??;
    dialog.set_show_thumbnails(!args.iter().any(|arg| arg == "--no-thumbnails"));
    for uri in dialog.choose()? {
        println!("{uri}");
    }
    Ok(())
}
