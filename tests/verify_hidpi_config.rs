//! Module: hex_toolkit.tests.verify_hidpi_config
//! Purpose: Verify bounded persistent output preferences and atomic reader/writer behavior.
//! Created: 2026-11-24
//! Architecture: External tests use isolated temporary directories; no user preferences change.

use hex_toolkit::ScaleFactor;
use hex_toolkit::display_scaling::{MAX_SCALE_CONFIG_BYTES, OutputScaleConfig};
use std::path::PathBuf;

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("hextk-output-config-{}-{name}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn preferences_roundtrip_reduced_ratios_explicit_resets_and_missing_files() {
    let directory = Directory::new("roundtrip");
    let path = directory.0.join("nested/scales.json");
    assert_eq!(
        OutputScaleConfig::load(&path).unwrap(),
        OutputScaleConfig::default()
    );
    let mut config = OutputScaleConfig::default();
    config
        .set("DP-1", Some(ScaleFactor::new(150, 100).unwrap()))
        .unwrap();
    config.set("HDMI-1", None).unwrap();
    config.save(&path).unwrap();
    assert_eq!(OutputScaleConfig::load(&path).unwrap(), config);
    let encoded = config.encode().unwrap();
    assert_eq!(OutputScaleConfig::parse(&encoded).unwrap(), config);
    assert_eq!(
        config.preference("DP-1"),
        Some(Some(ScaleFactor::new(3, 2).unwrap()))
    );
    assert_eq!(config.preference("HDMI-1"), Some(None));
    assert_eq!(config.preference("DP-2"), None);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn invalid_configs_are_rejected_without_replacing_existing_preferences() {
    let bad = [
        r#"{"version":2,"outputs":[]}"#,
        r#"{"version":1,"outputs":[],"typo":true}"#,
        r#"{"version":1,"outputs":[{"name":"DP-1","scale":{"numerator":0,"denominator":1}}]}"#,
        r#"{"version":1,"outputs":[{"name":"DP-1","scale":{"numerator":1,"denominator":0}}]}"#,
        r#"{"version":1,"outputs":[{"name":"DP-1","scale":{"numerator":4294967296,"denominator":1}}]}"#,
        r#"{"version":1,"outputs":[{"name":"DP-1","scale":null},{"name":"DP-1","scale":null}]}"#,
        r#"{"version":1,"outputs":[{"name":"DP-1"}]}"#,
        r#"{"version":1,"outputs":[{"name":"DP-1","scale":null,"typo":1}]}"#,
        r#"{"version":1,"outputs":[{"name":"DP-1","scale":{"numerator":1,"denominator":1,"typo":0}}]}"#,
    ];
    for bytes in bad {
        assert!(
            OutputScaleConfig::parse(bytes.as_bytes()).is_err(),
            "{bytes}"
        );
    }
    assert!(OutputScaleConfig::parse(&vec![b' '; MAX_SCALE_CONFIG_BYTES + 1]).is_err());
    let directory = Directory::new("rejection");
    let path = directory.0.join("scales.json");
    let mut config = OutputScaleConfig::default();
    assert!(config.set("", None).is_err());
    assert!(config.set("DP-1\n", None).is_err());
    config
        .set("DP-1", Some(ScaleFactor::new(5, 4).unwrap()))
        .unwrap();
    config.save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    config
        .set(&"x".repeat(MAX_SCALE_CONFIG_BYTES), None)
        .unwrap();
    assert!(config.save(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn failed_replacement_removes_the_temporary_file() {
    let directory = Directory::new("failed-save");
    let target = directory.0.join("a-directory");
    std::fs::create_dir(&target).unwrap();
    assert!(OutputScaleConfig::default().save(&target).is_err());
    let entries: Vec<_> = std::fs::read_dir(&directory.0)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries, [target]);
}

#[test]
fn concurrent_readers_observe_complete_configurations_during_replacement() {
    use std::sync::{Arc, Barrier};
    const WRITES: usize = 32;
    const READS: usize = 256;
    let directory = Directory::new("atomic");
    let path = directory.0.join("scales.json");
    let mut first = OutputScaleConfig::default();
    first
        .set("DP-1", Some(ScaleFactor::new(5, 4).unwrap()))
        .unwrap();
    let mut second = first.clone();
    second
        .set("DP-1", Some(ScaleFactor::new(2, 1).unwrap()))
        .unwrap();
    first.save(&path).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let (thread_path, gate, a, b) = (path.clone(), barrier.clone(), first.clone(), second.clone());
    let reader = std::thread::spawn(move || {
        gate.wait();
        for _ in 0..READS {
            let current = OutputScaleConfig::load(&thread_path).unwrap();
            assert!(current == a || current == b);
            std::thread::yield_now();
        }
    });
    barrier.wait();
    for index in 0..WRITES {
        if index % 2 == 0 {
            second.save(&path).unwrap();
        } else {
            first.save(&path).unwrap();
        }
    }
    reader.join().unwrap();
    assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn login_entries_enable_disable_and_preserve_foreign_files() {
    use hex_toolkit::display_scaling::OutputScaleStartup;
    let directory = Directory::new("startup");
    let path = directory.0.join("autostart/hextk-display-scaling.desktop");
    let startup = OutputScaleStartup::new(
        path.clone(),
        std::env::current_exe().unwrap(),
        directory.0.join("scales.json"),
        None,
    )
    .unwrap();
    assert!(!startup.is_enabled().unwrap());
    startup.set_enabled(true).unwrap();
    assert!(startup.is_enabled().unwrap());
    let enabled = std::fs::read_to_string(&path).unwrap();
    assert!(enabled.contains("--watch --config"));
    assert!(
        !enabled.contains("--display"),
        "default login entry inherits the new session display"
    );
    startup.set_enabled(false).unwrap();
    assert!(!startup.is_enabled().unwrap());
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("Hidden=true")
    );
    let foreign = "[Desktop Entry]\nType=Application\nExec=/bin/true\nName=Other\n[Other]\nX-HexTk-ScaleController=true\n";
    std::fs::write(&path, foreign).unwrap();
    assert!(startup.set_enabled(true).is_err());
    assert!(startup.set_enabled(false).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), foreign);
}

#[test]
fn login_entries_escape_arguments_and_record_explicit_targets() {
    use hex_toolkit::display_scaling::OutputScaleStartup;
    let directory = Directory::new("startup-escaping");
    let path = directory.0.join("entry.desktop");
    let executable = directory.0.join("controller $`\"\\ binary");
    let preferences = directory.0.join("prefs $`\"\\%.json");
    let startup = OutputScaleStartup::new(
        path.clone(),
        executable,
        preferences,
        Some(":7.1".to_owned()),
    )
    .unwrap();
    let text = startup.desktop_entry(true).unwrap();
    assert!(text.contains("%%"));
    assert!(text.contains("\\\\$"));
    assert!(text.contains("\\\\\\\\"));
    assert!(text.contains("--display \":7.1\""));
    std::fs::write(&path, text).unwrap();
    let output = std::process::Command::new("desktop-file-validate")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn login_entries_reject_invalid_paths_and_missing_executables() {
    use hex_toolkit::display_scaling::OutputScaleStartup;
    let directory = Directory::new("startup-invalid");
    let entry = directory.0.join("entry.desktop");
    let preferences = directory.0.join("scales.json");
    assert!(
        OutputScaleStartup::new(
            entry.clone(),
            PathBuf::from("relative"),
            preferences.clone(),
            None
        )
        .is_err()
    );
    assert!(
        OutputScaleStartup::new(
            entry.clone(),
            directory.0.join("a=b"),
            preferences.clone(),
            None
        )
        .is_err()
    );
    assert!(
        OutputScaleStartup::new(
            entry.clone(),
            directory.0.join("binary"),
            preferences.clone(),
            Some("\ninjected".to_owned())
        )
        .is_err()
    );
    assert!(
        OutputScaleStartup::new(
            entry.clone(),
            directory.0.join("a%b"),
            preferences.clone(),
            None
        )
        .is_err()
    );
    let startup = OutputScaleStartup::new(
        entry.clone(),
        directory.0.join("missing"),
        preferences,
        None,
    )
    .unwrap();
    assert!(startup.set_enabled(true).is_err());
    assert!(!entry.exists());
    startup.set_enabled(false).unwrap();
    assert!(!startup.is_enabled().unwrap());
}
