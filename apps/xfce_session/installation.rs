//! Module: hex_toolkit.apps.xfce_session.installation
//! Purpose: Select explicit native desktop installation roots and the user's desktop directory.
//! Created: 2026-11-26
//! Architecture: CLI paths select the reusable managed installer. XDG directories are data;
//! parsing never evaluates a shell and installation never changes the current login environment.

use super::*;
use hex_toolkit::desktop_installation::DesktopComponentInstallation;
use std::path::Path;

pub(super) fn prefix(value: Option<PathBuf>) -> Result<PathBuf> {
    let path = value
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local")))
        .ok_or("no user installation prefix")?;
    Ok(if path.is_absolute() {
        path
    } else {
        std::env::current_dir()?.join(path)
    })
}

pub(super) fn update(prefix: &Path, config: &Path, install: bool) -> Result<()> {
    let dirs = DesktopDirectories::from_environment();
    let config_root = dirs
        .config
        .first()
        .ok_or("no user configuration directory")?;
    let data_root = if std::env::var_os("XDG_DATA_HOME").is_some() {
        dirs.data.first().ok_or("no user data directory")?.clone()
    } else {
        prefix.join("share")
    };
    let config = if config.is_absolute() {
        config.to_owned()
    } else {
        std::env::current_dir()?.join(config)
    };
    let installation = DesktopComponentInstallation::new(prefix, config_root, &data_root, &config)?;
    if install {
        installation.preflight()?;
        let controller = OutputScaleInstallation::new(
            prefix,
            &data_root.join("applications"),
            config_root.join("autostart/hextk-display-scaling.desktop"),
            config.clone(),
            None,
        )?;
        let source = std::env::current_exe()?.with_file_name("hextk-display-scaling");
        if source.is_file() {
            controller.install(&source, None)?;
        } else if !controller.is_installed()? {
            return Err(
                "install the companion hextk-display-scaling executable beside this program".into(),
            );
        }
        installation.install(&std::env::current_exe()?)?;
    } else {
        installation.uninstall()?;
    }
    println!(
        "{} native desktop components: {}",
        if install { "Installed" } else { "Removed" },
        installation.executable().display()
    );
    Ok(())
}

pub(super) fn start_session(prefix: &Path, config: &Path) -> Result<()> {
    let installation = DesktopComponentInstallation::from_receipt(prefix)?
        .ok_or("no managed native desktop selection under this prefix")?;
    if config != installation.preferences_path() {
        return Err("session preferences differ from the installed selection".into());
    }
    let mut paths = vec![prefix.join("bin")];
    paths.extend(
        std::env::var_os("PATH")
            .map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
            .unwrap_or_default(),
    );
    let status = std::process::Command::new("xfce4-session")
        .env("PATH", std::env::join_paths(paths)?)
        .env("HEXTK_DESKTOP_SCALE_CONFIG", config)
        .env("XDG_CONFIG_HOME", installation.config_root())
        .env("XDG_DATA_HOME", installation.data_root())
        .status()?;
    if !status.success() {
        return Err(format!("Xfce session exited with {status}").into());
    }
    Ok(())
}

pub(super) fn desktop_directory() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let dirs = DesktopDirectories::from_environment();
    if let Some(root) = dirs.config.first() {
        if let Ok(bytes) = std::fs::read(root.join("user-dirs.dirs")) {
            const MAX_USER_DIR_BYTES: usize = 16 * 1024;
            if bytes.len() <= MAX_USER_DIR_BYTES {
                for line in String::from_utf8_lossy(&bytes).lines() {
                    if let Some(value) = line
                        .trim()
                        .strip_prefix("XDG_DESKTOP_DIR=")
                        .and_then(|value| value.strip_prefix('"'))
                        .and_then(|value| value.strip_suffix('"'))
                    {
                        let path = value
                            .strip_prefix("$HOME/")
                            .map(|relative| home.join(relative))
                            .unwrap_or_else(|| PathBuf::from(value));
                        if path.is_absolute() && !value.contains(['`', '\n', '\0']) {
                            return path;
                        }
                    }
                }
            }
        }
    }
    home.join("Desktop")
}
