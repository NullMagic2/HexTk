//! Module: hex_toolkit.tests.verify_hidpi_install
//! Purpose: Verify stable controller installation, upgrades and real Xfce login restoration.
//! Created: 2026-11-26
//! Architecture: Temporary prefixes own all files. Private X servers and a read-only-root,
//! PID/network-isolated Xfce session exercise the installed binary and XDG startup entries.

#[path = "verify_gdk/fakes.rs"]
mod fakes;

use hex_toolkit::ScaleFactor;
use hex_toolkit::display_scaling::{OutputScaleConfig, OutputScaleInstallation};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const CONTROLLER: &str = env!("CARGO_BIN_EXE_hextk-display-scaling");
const DEADLINE: Duration = Duration::from_secs(15);
const STEP: Duration = Duration::from_millis(25);

struct Directory(PathBuf);
impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("hextk-d02-{}-{name}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn layout(&self) -> OutputScaleInstallation {
        OutputScaleInstallation::new(
            &self.0.join("prefix $`\" space"),
            &self.0.join("applications"),
            self.0
                .join("config/autostart/hextk-display-scaling.desktop"),
            self.0.join("config/preferences %.json"),
            None,
        )
        .unwrap()
    }
    fn command(&self, executable: &Path) -> Command {
        let layout = self.layout();
        let mut command = Command::new(executable);
        command
            .args(["--prefix"])
            .arg(layout.executable_path().parent().unwrap().parent().unwrap())
            .arg("--applications-dir")
            .arg(layout.application_entry_path().parent().unwrap())
            .arg("--autostart-file")
            .arg(layout.startup().entry_path())
            .arg("--config")
            .arg(self.0.join("config/preferences %.json"));
        command
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn installed_binary_survives_build_removal_and_upgrade_preserves_disabled_login_and_preferences() {
    let dir = Directory::new("upgrade");
    let layout = dir.layout();
    let build = dir.0.join("build/controller");
    std::fs::create_dir(build.parent().unwrap()).unwrap();
    std::fs::copy(CONTROLLER, &build).unwrap();
    let preferences = dir.0.join("config/preferences %.json");
    let mut config = OutputScaleConfig::default();
    config
        .set("DP-1", Some(ScaleFactor::new(3, 2).unwrap()))
        .unwrap();
    config.save(&preferences).unwrap();
    let before = std::fs::read(&preferences).unwrap();
    success(dir.command(&build).arg("--install").output().unwrap());
    assert!(layout.is_installed().unwrap());
    assert!(layout.startup().is_enabled().unwrap());
    std::fs::remove_dir_all(build.parent().unwrap()).unwrap();
    success(
        Command::new(layout.executable_path())
            .arg("--help")
            .output()
            .unwrap(),
    );
    for entry in [
        layout.startup().entry_path(),
        layout.application_entry_path(),
    ] {
        let text = std::fs::read_to_string(entry).unwrap();
        assert!(!text.contains("/build/"));
        assert!(!text.contains("/target/"));
        success(
            Command::new("desktop-file-validate")
                .arg(entry)
                .output()
                .unwrap(),
        );
    }
    success(
        dir.command(layout.executable_path())
            .arg("--disable-autostart")
            .output()
            .unwrap(),
    );
    success(
        dir.command(Path::new(CONTROLLER))
            .arg("--install")
            .output()
            .unwrap(),
    );
    assert!(!layout.startup().is_enabled().unwrap());
    assert_eq!(std::fs::read(&preferences).unwrap(), before);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(layout.executable_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
    }
    success(
        dir.command(layout.executable_path())
            .arg("--enable-autostart")
            .output()
            .unwrap(),
    );
    assert!(layout.startup().is_enabled().unwrap());
    success(
        dir.command(layout.executable_path())
            .arg("--uninstall")
            .output()
            .unwrap(),
    );
    assert!(!layout.executable_path().exists());
    assert!(!layout.application_entry_path().exists());
    assert!(!layout.receipt_path().exists());
    assert!(!layout.startup().is_enabled().unwrap());
    assert_eq!(std::fs::read(&preferences).unwrap(), before);
}

#[test]
fn installation_refuses_foreign_entries_binaries_receipts_and_symlinks_before_mutation() {
    let dir = Directory::new("ownership");
    let layout = dir.layout();
    std::fs::create_dir_all(layout.application_entry_path().parent().unwrap()).unwrap();
    std::fs::write(
        layout.application_entry_path(),
        "[Desktop Entry]\nName=Other\n",
    )
    .unwrap();
    assert!(layout.install(Path::new(CONTROLLER), None).is_err());
    assert!(!layout.executable_path().exists());
    assert!(!layout.receipt_path().exists());
    std::fs::remove_file(layout.application_entry_path()).unwrap();
    std::fs::create_dir_all(layout.startup().entry_path().parent().unwrap()).unwrap();
    std::fs::write(
        layout.startup().entry_path(),
        "[Desktop Entry]\nName=Other startup\n",
    )
    .unwrap();
    assert!(layout.install(Path::new(CONTROLLER), None).is_err());
    assert!(!layout.executable_path().exists());
    assert!(!layout.receipt_path().exists());
    std::fs::remove_file(layout.startup().entry_path()).unwrap();
    std::fs::create_dir_all(layout.executable_path().parent().unwrap()).unwrap();
    std::fs::write(layout.executable_path(), b"other program").unwrap();
    assert!(layout.install(Path::new(CONTROLLER), None).is_err());
    assert_eq!(
        std::fs::read(layout.executable_path()).unwrap(),
        b"other program"
    );
    std::fs::remove_file(layout.executable_path()).unwrap();
    layout.install(Path::new(CONTROLLER), None).unwrap();
    let receipt = std::fs::read(layout.receipt_path()).unwrap();
    std::fs::write(layout.receipt_path(), b"{\"program\":\"Other\"}").unwrap();
    assert!(layout.uninstall().is_err());
    assert!(layout.executable_path().exists());
    std::fs::write(layout.receipt_path(), receipt).unwrap();
    #[cfg(unix)]
    {
        let foreign = dir.0.join("untouched");
        std::fs::write(&foreign, b"keep").unwrap();
        std::fs::remove_file(layout.executable_path()).unwrap();
        std::os::unix::fs::symlink(&foreign, layout.executable_path()).unwrap();
        assert!(layout.install(Path::new(CONTROLLER), None).is_err());
        assert!(layout.uninstall().is_err());
        assert_eq!(std::fs::read(&foreign).unwrap(), b"keep");
    }
}

#[test]
fn interrupted_installation_is_retryable_and_path_collisions_are_rejected() {
    let dir = Directory::new("retry");
    let layout = dir.layout();
    layout.install(Path::new(CONTROLLER), Some(false)).unwrap();
    std::fs::remove_file(layout.executable_path()).unwrap();
    std::fs::remove_file(layout.application_entry_path()).unwrap();
    assert!(!layout.is_installed().unwrap());
    layout.install(Path::new(CONTROLLER), None).unwrap();
    assert!(!layout.startup().is_enabled().unwrap());
    assert!(
        OutputScaleInstallation::new(
            Path::new("relative"),
            &dir.0,
            dir.0.join("login"),
            dir.0.join("prefs"),
            None
        )
        .is_err()
    );
    assert!(
        OutputScaleInstallation::new(
            &dir.0,
            &dir.0,
            dir.0.join("login"),
            dir.0.join("bin/hextk-display-scaling"),
            None
        )
        .is_err()
    );
}

#[test]
fn settings_bootstrap_a_stable_target_without_enabling_login_implicitly() {
    let dir = Directory::new("settings");
    let server = fakes::FakeX::plain();
    let output = dir
        .command(Path::new(CONTROLLER))
        .args(["--settings", "--duration", "1", "--display", &server.name()])
        .output()
        .unwrap();
    success(output);
    assert!(dir.layout().is_installed().unwrap());
    assert!(!dir.layout().startup().is_enabled().unwrap());
}

struct SessionProcess(Child);
impl Drop for SessionProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn xfce_session(directory: &Path, display: &str) -> SessionProcess {
    let config = directory.join("config");
    let channel = config.join("xfce4/xfconf/xfce-perchannel-xml/xfce4-session.xml");
    std::fs::create_dir_all(channel.parent().unwrap()).unwrap();
    // One private window manager completes Xfce session startup; host autostart entries are excluded.
    std::fs::write(channel, r#"<?xml version="1.0"?><channel name="xfce4-session" version="1.0">
<property name="general" type="empty"><property name="FailsafeSessionName" type="string" value="Failsafe"/><property name="SaveOnExit" type="bool" value="false"/></property>
<property name="sessions" type="empty"><property name="Failsafe" type="empty"><property name="IsFailsafe" type="bool" value="true"/><property name="Count" type="int" value="1"/><property name="Client0_Command" type="array"><value type="string" value="/usr/bin/xfwm4"/></property><property name="Client0_Priority" type="int" value="15"/><property name="Client0_PerScreen" type="bool" value="false"/></property></property>
<property name="startup" type="empty"><property name="ssh-agent" type="empty"><property name="enabled" type="bool" value="false"/></property><property name="gpg-agent" type="empty"><property name="enabled" type="bool" value="false"/></property></property>
</channel>"#).unwrap();
    for name in ["cache", "data", "runtime", "empty-config"] {
        std::fs::create_dir_all(directory.join(name)).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            directory.join("runtime"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("xfce-session.log"))
        .unwrap();
    // This private bus has no host services. Disable only its AppArmor mediation, whose policy
    // query interface requires a writable host securityfs; the sandbox keeps that mount read-only.
    let bus_config = directory.join("test-session-bus.conf");
    std::fs::write(&bus_config, r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth><apparmor mode="disabled"/><standard_session_servicedirs/><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#).unwrap();
    let mut command = Command::new("bwrap");
    let number = display.trim_start_matches(':').split('.').next().unwrap();
    let x_socket = format!("/tmp/.X11-unix/X{number}");
    command
        .args([
            "--unshare-pid",
            "--unshare-net",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--tmpfs",
            "/tmp",
            "--bind",
        ])
        .arg(directory)
        .arg(directory)
        .args(["--dir", "/tmp/.X11-unix", "--ro-bind"])
        .arg(&x_socket)
        .arg(&x_socket)
        .args([
            "--tmpfs", "/run", "--proc", "/proc", "--dev", "/dev", "--chdir",
        ])
        .arg(directory)
        .arg("dbus-run-session")
        .arg("--config-file")
        .arg(&bus_config)
        .args(["--", "xfce4-session", "--disable-tcp"])
        .env("DISPLAY", display)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("SESSION_MANAGER")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("SSH_AUTH_SOCK")
        .env_remove("SSH_AGENT_PID")
        .env_remove("GPG_AGENT_INFO")
        .env("GDK_BACKEND", "x11")
        .env("XDG_CURRENT_DESKTOP", "XFCE")
        .env("XDG_SESSION_TYPE", "x11")
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_CONFIG_DIRS", directory.join("empty-config"))
        .env("XDG_CACHE_HOME", directory.join("cache"))
        .env("XDG_DATA_HOME", directory.join("data"))
        .env("XDG_RUNTIME_DIR", directory.join("runtime"))
        .env("ICEAUTHORITY", directory.join("ICEauthority"))
        .env_remove("XAUTHORITY")
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log));
    SessionProcess(command.spawn().unwrap())
}

#[test]
fn real_xfce_autostart_restores_saved_policy_from_an_installed_target_on_each_login() {
    use fakes::{FakeSession, FakeXorg, FakeXorgDevice};
    use hex_toolkit::x11::outputs::X11OutputOptions;
    let dir = Directory::new("xfce-login");
    let server = FakeXorg::start_with_root(
        &[FakeXorgDevice::Keyboard, FakeXorgDevice::Mouse],
        &dir.0.join("xserver"),
    );
    println!("{}", server.tool_ok("xfce4-session", &["--version"]));
    let native = FakeSession::open_name(&server.name());
    let name = native.display.get_monitor(0).unwrap().snapshot().plug_name;
    let preferences = dir.0.join("config/preferences %.json");
    let layout = dir.layout();
    layout.install(Path::new(CONTROLLER), None).unwrap();
    for factor in [
        ScaleFactor::new(3, 2).unwrap(),
        ScaleFactor::new(5, 4).unwrap(),
    ] {
        let mut reset = OutputScaleConfig::default();
        reset.set(&name, None).unwrap();
        native
            .run(native.display.apply_output_scale_config(&reset))
            .unwrap();
        let mut saved = OutputScaleConfig::default();
        saved.set(&name, Some(factor)).unwrap();
        saved.save(&preferences).unwrap();
        let mut session = xfce_session(&dir.0, &server.name());
        let start = Instant::now();
        loop {
            assert!(
                session.0.try_wait().unwrap().is_none(),
                "session exited: {}",
                std::fs::read_to_string(dir.0.join("xfce-session.log")).unwrap()
            );
            native
                .run(native.display.refresh_outputs(X11OutputOptions::default()))
                .unwrap();
            if native.display.get_monitor(0).unwrap().get_scale_factor() == factor {
                break;
            }
            if start.elapsed() >= DEADLINE {
                let artifacts = Path::new(env!("CARGO_TARGET_TMPDIR"));
                std::fs::create_dir_all(artifacts).unwrap();
                server.tool_ok(
                    "xwd",
                    &[
                        "-root",
                        "-silent",
                        "-out",
                        artifacts.join("d02-xfce-startup.xwd").to_str().unwrap(),
                    ],
                );
                panic!(
                    "no login publication: {}\n{}",
                    std::fs::read_to_string(dir.0.join("xfce-session.log")).unwrap(),
                    server.tool_ok("xwininfo", &["-root", "-tree"])
                );
            }
            std::thread::sleep(STEP);
        }
        println!(
            "Xfce autostart restored {}/{} from {}",
            factor.numerator(),
            factor.denominator(),
            layout.executable_path().display()
        );
        drop(session);
    }
    let evidence = Path::new(env!("CARGO_TARGET_TMPDIR")).join("d02-xfce-autostart.log");
    std::fs::create_dir_all(evidence.parent().unwrap()).unwrap();
    std::fs::copy(dir.0.join("xfce-session.log"), evidence).unwrap();
}

#[test]
fn installed_watcher_recovers_invalid_preferences_and_exits_when_its_x_server_closes() {
    use fakes::{FakeSession, FakeX};
    use hex_toolkit::x11::outputs::X11OutputOptions;
    let dir = Directory::new("watch-lifetime");
    let layout = dir.layout();
    layout.install(Path::new(CONTROLLER), Some(false)).unwrap();
    let server = FakeX::plain();
    let native = FakeSession::open(&server);
    let name = native.display.get_monitor(0).unwrap().snapshot().plug_name;
    let preferences = dir.0.join("config/preferences %.json");
    std::fs::write(&preferences, b"{invalid").unwrap();
    let log_path = dir.0.join("watch.log");
    let log = std::fs::File::create(&log_path).unwrap();
    let mut child = SessionProcess(
        Command::new(layout.executable_path())
            .args(["--watch", "--display", &server.name(), "--config"])
            .arg(&preferences)
            .stderr(Stdio::from(log))
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    while !std::fs::read_to_string(&log_path)
        .unwrap()
        .contains("scale reconciliation:")
    {
        assert!(child.0.try_wait().unwrap().is_none());
        assert!(start.elapsed() < DEADLINE);
        std::thread::sleep(STEP);
    }
    let mut fixed = OutputScaleConfig::default();
    fixed
        .set(&name, Some(ScaleFactor::new(3, 2).unwrap()))
        .unwrap();
    fixed.save(&preferences).unwrap();
    loop {
        native
            .run(native.display.refresh_outputs(X11OutputOptions::default()))
            .unwrap();
        if native.display.get_monitor(0).unwrap().get_scale_factor()
            == ScaleFactor::new(3, 2).unwrap()
        {
            break;
        }
        assert!(start.elapsed() < DEADLINE);
        std::thread::sleep(STEP);
    }
    drop(server);
    let closed = Instant::now();
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(!status.success());
            break;
        }
        assert!(closed.elapsed() < DEADLINE, "watcher outlived its X server");
        std::thread::sleep(STEP);
    }
}
