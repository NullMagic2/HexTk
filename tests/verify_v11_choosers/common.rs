//! Module: hex_toolkit.tests.verify_v11_choosers.common
//! Purpose: Share scratch-HOME fixtures, MIME databases and bounded MainContext pumping.
//! Created: 2026-11-13
//! Architecture: Every fixture lives under the HOME the test runner exports; helpers refuse to
//! run against any HOME outside the verification scratch folder, so user files stay untouched.

use hex_toolkit::MainContext;
use hex_toolkit::file_filter::FilterMimeDatabase;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const PUMP_TIMEOUT: Duration = Duration::from_secs(5);
const PUMP_SLICE: Duration = Duration::from_millis(2);
const SCRATCH_HOME_MARKER: &str = "hextk-verify/home";

/// The isolated HOME; panics unless the runner exported the verification scratch folder.
pub fn home() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is exported"));
    assert!(
        home.to_string_lossy().contains(SCRATCH_HOME_MARKER),
        "tests must run with the scratch HOME, got {home:?}"
    );
    home
}

/// A fresh, empty fixture directory under HOME/fixtures.
pub fn fixture_dir(name: &str) -> PathBuf {
    let dir = home().join("fixtures").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("fixture directory");
    dir
}

pub fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("fixture parent");
    }
    std::fs::write(path, text).expect("fixture file");
}

/// Turns the context until the condition holds or the timeout passes.
pub fn pump_until(context: &MainContext, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + PUMP_TIMEOUT;
    loop {
        let _ = context.iteration();
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(PUMP_SLICE);
    }
}

/// Turns the context a few times so queued callbacks settle.
pub fn settle(context: &MainContext) {
    let deadline = Instant::now() + Duration::from_millis(50);
    while Instant::now() < deadline {
        let _ = context.iteration();
        std::thread::sleep(PUMP_SLICE);
    }
}

pub const TEST_GLOBS: &str = "50:text/plain:*.txt\n50:image/png:*.png\n50:text/x-csrc:*.c\n";

/// A small glob database: text/plain, image/png and text/x-csrc.
pub fn test_mime() -> FilterMimeDatabase {
    FilterMimeDatabase::from_globs(TEST_GLOBS, true).expect("test globs")
}

/// A GTK application drives widgets on its main thread, whose Linux default stack is 8 MiB;
/// the libtest worker thread has only 2 MiB, so each scenario runs on a main-sized thread.
pub const APP_STACK_BYTES: usize = 8 * 1024 * 1024;

pub fn on_app_stack(scenario: impl FnOnce() + Send + 'static) {
    let worker = std::thread::Builder::new()
        .name("v11-app-main".to_owned())
        .stack_size(APP_STACK_BYTES)
        .spawn(scenario)
        .expect("scenario thread");
    if let Err(panic) = worker.join() {
        std::panic::resume_unwind(panic);
    }
}
