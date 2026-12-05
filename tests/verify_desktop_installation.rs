//! Module: hex_toolkit.tests.verify_desktop_installation
//! Purpose: Verify reversible native session installation and shared component preferences.
//! Created: 2026-11-26
//! Architecture: Temporary prefixes own all targets. Real installed executable/help commands
//! verify stable targets; collision and Xfconf rewrite scenarios verify upgrade ownership.

use hex_toolkit::desktop_installation::{DESKTOP_COMPONENT_COMMANDS, DesktopComponentInstallation};
use hex_toolkit::desktop_shell::DesktopComponentPreferences;
use std::path::{Path, PathBuf};

const DESKTOP: &str = env!("CARGO_BIN_EXE_hextk-desktop-session");

struct Directory(PathBuf);
impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("hextk-d03-install-{}-{name}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn layout(&self) -> DesktopComponentInstallation {
        DesktopComponentInstallation::new(
            &self.0.join("prefix space"),
            &self.0.join("config"),
            &self.0.join("data"),
            &self.0.join("config/scales.json"),
        )
        .unwrap()
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn installed_helpers_survive_source_removal_and_upgrade_preserves_rewritten_session() {
    let dir = Directory::new("upgrade");
    let layout = dir.layout();
    let source = dir.0.join("source");
    std::fs::copy(DESKTOP, &source).unwrap();
    layout.install(&source).unwrap();
    std::fs::remove_file(source).unwrap();
    let session = layout.session_configuration();
    let rewritten = std::fs::read_to_string(&session)
        .unwrap()
        .replace("<!-- X-HexTk-NativeDesktop=true -->", "")
        .replace(
            "SaveOnExit\" type=\"bool\" value=\"false",
            "SaveOnExit\" type=\"bool\" value=\"true",
        );
    std::fs::write(&session, &rewritten).unwrap();
    let preferences = dir.0.join("config/scales.json");
    std::fs::write(&preferences, "saved-preferences").unwrap();
    layout.install(Path::new(DESKTOP)).unwrap();
    assert_eq!(std::fs::read_to_string(&session).unwrap(), rewritten);
    for (name, _) in DESKTOP_COMPONENT_COMMANDS {
        let output = std::process::Command::new(layout.executable().parent().unwrap().join(name))
            .arg("--help")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("HexTk"));
    }
    layout.uninstall().unwrap();
    assert!(!layout.executable().exists());
    assert!(!session.exists());
    assert_eq!(
        std::fs::read_to_string(preferences).unwrap(),
        "saved-preferences"
    );
}

#[test]
fn foreign_targets_and_symlinks_are_rejected_before_installation() {
    for name in [
        "data/applications/xfce-ui-settings.desktop",
        "prefix space/bin/xfce4-appfinder",
    ] {
        let dir = Directory::new(if name.contains("applications") {
            "foreign-entry"
        } else {
            "foreign-command"
        });
        let target = dir.0.join(name);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "foreign").unwrap();
        assert!(dir.layout().install(Path::new(DESKTOP)).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "foreign");
        assert!(!dir.layout().executable().exists());
    }
    #[cfg(unix)]
    {
        let dir = Directory::new("symlink");
        let target = dir.0.join("data/applications/xfce-ui-settings.desktop");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("/dev/null", &target).unwrap();
        assert!(dir.layout().install(Path::new(DESKTOP)).is_err());
        assert!(
            std::fs::symlink_metadata(target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
}

#[test]
fn upgrading_the_old_session_adds_the_native_wm_without_overwriting_foreign_helpers() {
    let dir = Directory::new("wm-upgrade");
    let layout = dir.layout();
    layout.install(Path::new(DESKTOP)).unwrap();
    let helper = layout.executable().with_file_name("xfwm4");
    std::fs::remove_file(&helper).unwrap();
    let receipt = dir
        .0
        .join("prefix space/share/hextk/native-desktop-install.json");
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
    legacy["commands"]
        .as_array_mut()
        .unwrap()
        .retain(|path| path.as_str() != helper.to_str());
    std::fs::write(&receipt, serde_json::to_vec(&legacy).unwrap()).unwrap();
    std::fs::write(&helper, "foreign WM command").unwrap();
    assert!(layout.install(Path::new(DESKTOP)).is_err());
    assert_eq!(
        std::fs::read_to_string(&helper).unwrap(),
        "foreign WM command"
    );
    std::fs::remove_file(&helper).unwrap();
    layout.install(Path::new(DESKTOP)).unwrap();
    assert!(helper.is_file());
    assert_eq!(
        DesktopComponentInstallation::from_receipt(&dir.0.join("prefix space"))
            .unwrap()
            .unwrap()
            .executable(),
        layout.executable()
    );
}

#[test]
fn desktop_preferences_validate_before_replacing_the_last_valid_file() {
    let dir = Directory::new("preferences");
    let path = dir.0.join("desktop.json");
    let preferences = DesktopComponentPreferences {
        panel_height: 48,
        desktop_color: "#123456".into(),
        desktop_directory: Some(dir.0.clone()),
    };
    preferences.save(&path).unwrap();
    assert_eq!(
        DesktopComponentPreferences::load(&path).unwrap(),
        preferences
    );
    for invalid in [
        DesktopComponentPreferences {
            panel_height: 0,
            ..preferences.clone()
        },
        DesktopComponentPreferences {
            desktop_color: "red; * {color: white}".into(),
            ..preferences.clone()
        },
        DesktopComponentPreferences {
            desktop_directory: Some("relative".into()),
            ..preferences.clone()
        },
    ] {
        assert!(invalid.save(&path).is_err());
        assert_eq!(
            DesktopComponentPreferences::load(&path).unwrap(),
            preferences
        );
    }
}

#[test]
fn application_and_command_launch_preserve_arguments_without_inventing_uri_operands() {
    use hex_toolkit::uri_launcher::{
        DesktopAppRegistry, DesktopDirectories, UriLaunchEnvironment, launch_command_line,
    };
    use std::time::{Duration, Instant};
    let dir = Directory::new("launch");
    let applications = dir.0.join("applications");
    std::fs::create_dir(&applications).unwrap();
    let script = dir.0.join("record.py");
    let result = dir.0.join("arguments.json");
    std::fs::write(&script, "import sys,json,os\nopen(sys.argv[1],'w').write(json.dumps([sys.argv[2:],os.environ.get('DISPLAY')]))\n").unwrap();
    let entry = applications.join("fixture.desktop");
    std::fs::write(&entry, format!("[Desktop Entry]\nType=Application\nName=Native fixture\nExec=/usr/bin/python3 {} {} \"two words\" %c %% %U\n", script.display(), result.display())).unwrap();
    let registry = DesktopAppRegistry::new(&DesktopDirectories {
        data: vec![dir.0.clone()],
        ..Default::default()
    });
    let environment = UriLaunchEnvironment {
        display: Some(":fixture".into()),
        ..Default::default()
    };
    registry
        .launch_application("fixture.desktop", &environment)
        .unwrap();
    let wait = || {
        let start = Instant::now();
        while !result.exists() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&result).unwrap()).unwrap()
    };
    assert_eq!(
        wait(),
        serde_json::json!([["two words", "Native fixture", "%"], ":fixture"])
    );
    std::fs::remove_file(&result).unwrap();
    launch_command_line(
        &format!(
            "/usr/bin/python3 {} {} 'literal $(touch nope)'",
            script.display(),
            result.display()
        ),
        &environment,
    )
    .unwrap();
    assert_eq!(
        wait(),
        serde_json::json!([["literal $(touch nope)"], ":fixture"])
    );
    assert!(!dir.0.join("nope").exists());
    assert!(launch_command_line("'unterminated", &environment).is_err());
    assert!(
        registry
            .launch_application("missing.desktop", &environment)
            .is_err()
    );
}
