//! Module: hex_toolkit.tests.verify_scale_policy
//! Purpose: Verify sole-writer ownership, serialized editors, fencing and recovery.
//! Created: 2026-11-27
//! Architecture: Private X servers host independent Rust clients and real controller processes.
//! Tests inspect native scale properties and persisted records without using the host session.

#[path = "verify_gdk/fakes.rs"]
mod fakes;

use hex_toolkit::ScaleFactor;
use hex_toolkit::desktop_scale_bridge::DesktopScaleBridgeProfile as Profile;
use hex_toolkit::display_scaling::OutputScaleConfig;
use hex_toolkit::x11::scale_policy::{POLICY_SELECTION, ScalePolicyCommand as P};
use hex_toolkit::x11::*;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_hextk-display-scaling");
const TIMEOUT: Duration = Duration::from_secs(15);
const STEP: Duration = Duration::from_millis(25);
const EDITORS: usize = 12;

struct Directory(PathBuf);
impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("hextk-d06-{}-{name}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        if std::thread::panicking() {
            for path in std::fs::read_dir(&self.0)
                .unwrap()
                .flatten()
                .map(|entry| entry.path())
                .filter(|p| p.extension().is_some_and(|e| e == "log"))
            {
                eprintln!(
                    "{}: {}",
                    path.display(),
                    std::fs::read_to_string(&path).unwrap_or_default()
                );
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn connect(display: &str) -> X11Connection {
    X11Connection::connect(X11Display::parse(display).unwrap(), None, TIMEOUT).unwrap()
}

fn until(description: &str, mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < TIMEOUT, "{description}");
        std::thread::sleep(STEP);
    }
}

fn server(directory: &Directory) -> fakes::FakeXorg {
    let server = fakes::FakeXorg::start_with_root(
        &[
            fakes::FakeXorgDevice::Keyboard,
            fakes::FakeXorgDevice::Mouse,
        ],
        &directory.0.join("server"),
    );
    server.tool_ok("xrandr", &["--addmode", "DUMMY1", "640x480"]);
    server.tool_ok(
        "xrandr",
        &[
            "--output", "DUMMY0", "--mode", "640x480", "--pos", "0x0", "--output", "DUMMY1",
            "--mode", "640x480", "--pos", "640x0", "--fb", "1280x480",
        ],
    );
    server
}

fn preferences(path: &Path) {
    let mut config = OutputScaleConfig::default();
    config
        .set("DUMMY0", Some(ScaleFactor::new(5, 4).unwrap()))
        .unwrap();
    config
        .set("DUMMY1", Some(ScaleFactor::new(2, 1).unwrap()))
        .unwrap();
    config.save(path).unwrap();
}

fn scale(connection: &mut X11Connection, name: &str) -> Option<ScaleFactor> {
    connection
        .discover_outputs(&Default::default())
        .unwrap()
        .outputs
        .into_iter()
        .find(|o| o.name == name)
        .map(|o| o.scale)
}

fn watcher(directory: &Directory, display: &str, path: &Path, name: &str) -> Process {
    let log = std::fs::File::create(directory.0.join(format!("{name}.log"))).unwrap();
    Process(
        Command::new(PROGRAM)
            .args(["--watch", "--display", display, "--config"])
            .arg(path)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    )
}

#[test]
fn elected_owner_serializes_edits_rejects_foreign_configs_and_fences_lost_ownership() {
    let directory = Directory::new("edits");
    let server = server(&directory);
    let path = directory.0.join("scales.json");
    preferences(&path);
    let display = server.name();
    let mut owner = connect(&display);
    let initial = owner
        .scale_policy_operation(P::Reconcile {
            path: path.clone(),
            claim: true,
        })
        .unwrap();
    assert!(initial.publisher);
    let mut follower = connect(&display);
    let same = follower
        .scale_policy_operation(P::Reconcile {
            path: path.clone(),
            claim: true,
        })
        .unwrap();
    assert!(!same.publisher);
    assert_eq!(same.owner, initial.owner);
    let edited = follower
        .scale_policy_operation(P::EditScale {
            path: path.clone(),
            name: "DUMMY0".into(),
            scale: Some(ScaleFactor::new(3, 2).unwrap()),
        })
        .unwrap();
    assert!(!edited.publisher);
    assert_eq!(
        scale(&mut follower, "DUMMY0"),
        Some(ScaleFactor::new(5, 4).unwrap()),
        "an editor must not publish behind its owner"
    );
    let barrier = Arc::new(Barrier::new(EDITORS));
    let threads: Vec<_> = (0..EDITORS)
        .map(|index| {
            let barrier = barrier.clone();
            let path = path.clone();
            let display = display.clone();
            std::thread::spawn(move || {
                let mut connection = connect(&display);
                barrier.wait();
                connection
                    .scale_policy_operation(P::EditScale {
                        path,
                        name: format!("offline-{index}"),
                        scale: Some(ScaleFactor::new(5, 4).unwrap()),
                    })
                    .unwrap();
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(
        OutputScaleConfig::load(&path)
            .unwrap()
            .preferences()
            .count(),
        EDITORS + 2
    );
    owner
        .scale_policy_operation(P::Reconcile {
            path: path.clone(),
            claim: true,
        })
        .unwrap();
    assert_eq!(
        scale(&mut follower, "DUMMY0"),
        Some(ScaleFactor::new(3, 2).unwrap())
    );
    let unchanged = owner
        .scale_policy_operation(P::Reconcile {
            path: path.clone(),
            claim: true,
        })
        .unwrap();
    assert!(
        unchanged
            .application
            .unwrap()
            .outputs
            .iter()
            .all(|output| !output.changed)
    );

    let foreign = directory.0.join("untouched/other.json");
    assert!(
        follower
            .scale_policy_operation(P::EditScale {
                path: foreign.clone(),
                name: "DUMMY0".into(),
                scale: Some(ScaleFactor::default())
            })
            .is_err()
    );
    assert!(!foreign.exists());
    assert!(
        !foreign.parent().unwrap().exists(),
        "rejected inspection must not create directories"
    );
    let alias = directory.0.join("alias.json");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    assert_eq!(
        follower
            .scale_policy_operation(P::Inspect { path: alias })
            .unwrap()
            .owner,
        initial.owner
    );

    std::fs::write(&path, b"{broken").unwrap();
    assert!(
        owner
            .scale_policy_operation(P::Reconcile {
                path: path.clone(),
                claim: true
            })
            .is_err()
    );
    assert_eq!(
        scale(&mut follower, "DUMMY0"),
        Some(ScaleFactor::new(3, 2).unwrap())
    );
    preferences(&path);
    let selection = follower
        .intern_atom(&X11AtomName::new(POLICY_SELECTION.to_vec()).unwrap(), false)
        .unwrap()
        .unwrap();
    let (intruder, _) = follower
        .create_window(
            X11WindowGeometry {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            X11EventMask::DEFAULT,
        )
        .unwrap();
    follower
        .set_selection_owner(selection, Some(intruder), 0)
        .unwrap();
    follower.synchronize().unwrap();
    assert!(
        owner
            .scale_policy_operation(P::Reconcile {
                path: path.clone(),
                claim: true
            })
            .is_err()
    );
    assert_eq!(
        scale(&mut follower, "DUMMY0"),
        Some(ScaleFactor::new(3, 2).unwrap()),
        "stale owner must be fenced"
    );
    follower.destroy_window(intruder).unwrap();
    follower.synchronize().unwrap();
    let recovered = owner
        .scale_policy_operation(P::Reconcile {
            path: path.clone(),
            claim: true,
        })
        .unwrap();
    assert!(recovered.publisher);
    assert_ne!(recovered.owner, initial.owner);
    assert_eq!(
        scale(&mut follower, "DUMMY0"),
        Some(ScaleFactor::new(5, 4).unwrap())
    );
    owner.scale_policy_operation(P::Release).unwrap();
}

#[test]
fn appearance_edits_merge_only_changed_fields_with_queued_bridge_updates() {
    let directory = Directory::new("appearance");
    let server = server(&directory);
    let path = directory.0.join("scales.json");
    preferences(&path);
    let mut owner = connect(&server.name());
    let mut editor = connect(&server.name());
    owner
        .scale_policy_operation(P::Reconcile {
            path: path.clone(),
            claim: true,
        })
        .unwrap();
    let original = Profile::default();
    let font = Profile {
        font_name: Some("Sans 12".into()),
        ..original.clone()
    };
    editor
        .scale_policy_operation(P::EditAppearance {
            path: path.clone(),
            original: original.clone(),
            updated: font,
        })
        .unwrap();
    let cursor = Profile {
        cursor_size: 32,
        ..original.clone()
    };
    editor
        .scale_policy_operation(P::EditAppearance {
            path: path.clone(),
            original,
            updated: cursor,
        })
        .unwrap();
    editor
        .scale_policy_operation(P::SetBridge {
            path: path.clone(),
            enabled: true,
        })
        .unwrap();
    let merged = Profile::load(&Profile::path_for(&path)).unwrap();
    assert_eq!(merged.font_name.as_deref(), Some("Sans 12"));
    assert_eq!(merged.cursor_size, 32);
    assert!(merged.enabled);
    editor
        .scale_policy_operation(P::SetBridge {
            path: path.clone(),
            enabled: false,
        })
        .unwrap();
    owner
        .scale_policy_operation(P::Reconcile { path, claim: true })
        .unwrap();
    owner.scale_policy_operation(P::Release).unwrap();
}

#[test]
fn standby_recovers_after_owner_crash_and_removed_preferences_clear_on_reconnect() {
    let directory = Directory::new("failover");
    let server = server(&directory);
    let path = directory.0.join("scales.json");
    preferences(&path);
    let mut observer = connect(&server.name());
    let mut first = watcher(&directory, &server.name(), &path, "first");
    let mut first_id = None;
    until("controller claims ownership", || {
        let state = observer
            .scale_policy_operation(P::Inspect { path: path.clone() })
            .unwrap();
        first_id = state.owner;
        state.owner.is_some() && state.revision > 0
    });
    let mut standby = watcher(&directory, &server.name(), &path, "standby");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        observer
            .scale_policy_operation(P::Inspect { path: path.clone() })
            .unwrap()
            .owner,
        first_id
    );
    first.0.kill().unwrap();
    first.0.wait().unwrap();
    until("standby takes over the crashed owner's lease", || {
        let state = observer
            .scale_policy_operation(P::Inspect { path: path.clone() })
            .unwrap();
        state.owner.is_some() && state.owner != first_id && state.revision > 0
    });
    assert!(standby.0.try_wait().unwrap().is_none());
    let edit = Command::new(PROGRAM)
        .args(["--display", &server.name(), "--config"])
        .arg(&path)
        .args(["--set", "DUMMY0", "150"])
        .output()
        .unwrap();
    assert!(
        edit.status.success(),
        "{}",
        String::from_utf8_lossy(&edit.stderr)
    );
    until("owner consumes a one-shot editor's change", || {
        scale(&mut observer, "DUMMY0") == Some(ScaleFactor::new(3, 2).unwrap())
    });
    let newcomer = fakes::FakeSession::open_name(&server.name());
    newcomer.refresh();
    assert!(
        newcomer
            .display
            .get_monitor(0)
            .is_some_and(|m| m.snapshot().scale == ScaleFactor::new(3, 2).unwrap())
    );
    server.tool_ok(
        "xrandr",
        &["--output", "DUMMY1", "--off", "--fb", "640x480"],
    );
    let mut replacement = OutputScaleConfig::default();
    replacement
        .set("DUMMY0", Some(ScaleFactor::new(3, 2).unwrap()))
        .unwrap();
    replacement.save(&path).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    server.tool_ok(
        "xrandr",
        &[
            "--output", "DUMMY1", "--mode", "640x480", "--pos", "640x0", "--fb", "1280x480",
        ],
    );
    until(
        "deleted preference clears the former owner's override on reconnect",
        || {
            observer
                .discover_outputs(&Default::default())
                .unwrap()
                .outputs
                .iter()
                .any(|output| {
                    output.name == "DUMMY1"
                        && output.scale_source
                            != hex_toolkit::x11::outputs::X11OutputScaleSource::NativeProperty
                })
        },
    );
}

#[test]
fn all_x_screens_share_one_configuration_and_publisher() {
    let directory = Directory::new("screens");
    let server =
        fakes::FakeX::start(fakes::FakeXOptions::screen(640, 480, 24).with_screen(640, 480, 24));
    let path = directory.0.join("scales.json");
    let mut owner = connect(&server.name());
    let mut other_screen = connect(&server.screen_name(1));
    let mut config = OutputScaleConfig::default();
    for screen in 0..2 {
        for output in owner
            .discover_outputs_for_screen(screen, &Default::default())
            .unwrap()
            .outputs
        {
            config
                .set(&output.name, Some(ScaleFactor::new(3, 2).unwrap()))
                .unwrap();
        }
    }
    config.save(&path).unwrap();
    let first = owner
        .scale_policy_operation(P::Reconcile {
            path: path.clone(),
            claim: true,
        })
        .unwrap();
    let second = other_screen
        .scale_policy_operation(P::Reconcile { path, claim: true })
        .unwrap();
    assert!(first.publisher);
    assert!(!second.publisher);
    assert_eq!(first.owner, second.owner);
    assert_eq!(first.application.unwrap().outputs.len(), 2);
    assert!(
        other_screen
            .discover_outputs(&Default::default())
            .unwrap()
            .outputs
            .iter()
            .all(|o| o.scale == ScaleFactor::new(3, 2).unwrap())
    );
    owner.scale_policy_operation(P::Release).unwrap();
}
