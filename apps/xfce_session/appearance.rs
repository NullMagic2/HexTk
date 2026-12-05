//! Module: hex_toolkit.apps.xfce_session.appearance
//! Purpose: Replace the required appearance and session confirmation GTK UI with native HexTk.
//! Created: 2026-11-26
//! Architecture: Appearance edits the shared profile; the native session consumes logical values.
//! Confirmed session actions use Xfce's D-Bus manager on a worker, never a legacy GTK dialog.

use super::*;
use hex_toolkit::desktop_scale_bridge::{
    DesktopScaleBridgeProfile, MAX_FONT_DPI, MAX_LOGICAL_CURSOR_SIZE, MIN_FONT_DPI,
};
use hex_toolkit::settings::{SettingSource, SettingValue};
use hex_toolkit::{CheckButton, Entry, SpinButton};
use std::sync::mpsc;

const DPI_UNITS: u32 = 1024;
const APPEARANCE_ORIGIN: &str = "hextk-native-desktop-appearance";

impl App {
    pub(super) fn appearance(self: &Rc<Self>) -> Result<()> {
        let path = DesktopScaleBridgeProfile::path_for(&self.config);
        let profile = DesktopScaleBridgeProfile::load(&path)?;
        let root = column();
        let font = entry_row(
            &root,
            "Interface font",
            "appearance-font",
            profile.font_name.as_deref().unwrap_or(""),
        )?;
        let mono = entry_row(
            &root,
            "Monospace font",
            "appearance-monospace",
            profile.monospace_font.as_deref().unwrap_or(""),
        )?;
        let theme = entry_row(
            &root,
            "Cursor theme",
            "appearance-cursor-theme",
            profile.cursor_theme.as_deref().unwrap_or(""),
        )?;
        let dpi = SpinButton::with_range(f64::from(MIN_FONT_DPI), f64::from(MAX_FONT_DPI), 1.0)?;
        dpi.set_value(f64::from(profile.font_dpi))?;
        dpi.widget().set_name(Some("appearance-font-dpi"))?;
        add(
            &root,
            OwnedWidget::new(Label::new("Font DPI (logical)")),
            false,
        )?;
        add(&root, OwnedWidget::new(dpi.clone()), false)?;
        let size = SpinButton::with_range(1.0, f64::from(MAX_LOGICAL_CURSOR_SIZE), 1.0)?;
        size.set_value(f64::from(profile.cursor_size))?;
        size.widget().set_name(Some("appearance-cursor-size"))?;
        add(
            &root,
            OwnedWidget::new(Label::new("Cursor size (logical pixels)")),
            false,
        )?;
        add(&root, OwnedWidget::new(size.clone()), false)?;
        let compatibility = CheckButton::new("Share appearance with other applications");
        compatibility.set_active(profile.enabled)?;
        add(&root, OwnedWidget::new(compatibility.clone()), false)?;
        let preview = Label::new("Aa Bb Cc — Interface preview");
        add(&root, OwnedWidget::new(preview), false)?;
        let status = Label::new("Empty font/theme fields use the desktop defaults.");
        status.set_line_wrap(true)?;
        add(&root, OwnedWidget::new(status.clone()), false)?;
        let apply = Button::new("Apply");
        apply.widget().set_name(Some("appearance-apply"))?;
        let weak = Rc::downgrade(self);
        let baseline = RefCell::new(profile);
        apply.connect_clicked(move |_| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let result = (|| -> Result<()> {
                let optional = |entry: &Entry| -> Result<Option<String>> {
                    let value = entry.get_text()?;
                    Ok((!value.trim().is_empty()).then(|| value.trim().to_owned()))
                };
                let profile = DesktopScaleBridgeProfile {
                    enabled: compatibility.is_active(),
                    font_dpi: u32::try_from(dpi.value_as_int()?)?,
                    cursor_size: u32::try_from(size.value_as_int()?)?,
                    font_name: optional(&font)?,
                    monospace_font: optional(&mono)?,
                    cursor_theme: optional(&theme)?,
                };
                let original = baseline.borrow().clone();
                app.runtime.context().wait_future(
                    app.display.desktop_scale_policy(
                        hex_toolkit::x11::scale_policy::ScalePolicyCommand::EditAppearance {
                            path: app.config.clone(),
                            original,
                            updated: profile.clone(),
                        },
                    ),
                    NATIVE_TIMEOUT,
                )??;
                *baseline.borrow_mut() = profile;
                app.apply_appearance()?;
                status.set_text(
                    "Appearance applied. Native desktop windows follow each display's exact scale.",
                )?;
                Ok(())
            })();
            if let Err(error) = result {
                let _ = status.set_text(error.to_string());
            }
        })?;
        add(&root, OwnedWidget::new(apply), false)?;
        self.dialog("Appearance — HexTk", &root)?;
        Ok(())
    }

    pub(super) fn apply_appearance(&self) -> Result<()> {
        let path = DesktopScaleBridgeProfile::path_for(&self.config);
        if !path.exists() {
            if self.appearance_active.replace(false) {
                let settings = self.display.get_settings()?;
                for name in [
                    "gtk-xft-dpi",
                    "gtk-cursor-theme-size",
                    "gtk-font-name",
                    "gtk-cursor-theme-name",
                ] {
                    settings.clear_source_value_if_origin(
                        name,
                        SettingSource::Application,
                        APPEARANCE_ORIGIN,
                    )?;
                }
            }
            return Ok(());
        }
        let profile = DesktopScaleBridgeProfile::load(&path)?;
        let snapshot = self.runtime.context().wait_future(
            self.display.get_default_screen().read_native_settings(),
            NATIVE_TIMEOUT,
        )??;
        let source_scale = snapshot.window_scale.unwrap_or_default();
        let physical_cursor = source_scale.snap_edge(i64::from(profile.cursor_size))?;
        let settings = self.display.get_settings()?;
        let mut values = vec![
            (
                "gtk-xft-dpi",
                Some(SettingValue::Integer(i64::from(
                    profile.font_dpi * DPI_UNITS,
                ))),
            ),
            (
                "gtk-cursor-theme-size",
                Some(SettingValue::Integer(physical_cursor)),
            ),
        ];
        for (name, value) in [
            ("gtk-font-name", profile.font_name),
            ("gtk-cursor-theme-name", profile.cursor_theme),
        ] {
            values.push((name, value.map(|value| SettingValue::Text(Some(value)))));
        }
        for (name, value) in values {
            match value {
                Some(value) => settings.set_source_value(
                    name,
                    value,
                    SettingSource::Application,
                    Some(APPEARANCE_ORIGIN),
                )?,
                None => {
                    settings.clear_source_value_if_origin(
                        name,
                        SettingSource::Application,
                        APPEARANCE_ORIGIN,
                    )?;
                }
            }
        }
        self.appearance_active.set(true);
        Ok(())
    }

    pub(super) fn logout_dialog(self: &Rc<Self>) -> Result<()> {
        let root = column();
        add(
            &root,
            OwnedWidget::new(Label::new("End this desktop session?")),
            false,
        )?;
        let window = self.dialog("Session — HexTk", &root)?;
        for (caption, method) in [
            ("Log out", "Logout"),
            ("Restart", "Restart"),
            ("Shut down", "Shutdown"),
        ] {
            let button = Button::new(caption);
            let weak_app = Rc::downgrade(self);
            let weak_window = window.downgrade();
            button.connect_clicked(move |_| {
                let Some(app) = weak_app.upgrade() else {
                    return;
                };
                let sender = app.job_sender.clone();
                app.pending_jobs.set(app.pending_jobs.get() + 1);
                std::thread::spawn(move || {
                    use hex_toolkit::desktop_bus::{
                        BusMessageKind, BusValue, DesktopBusConnection,
                    };
                    let result = (|| -> Result<()> {
                        let mut bus = DesktopBusConnection::connect_session()?;
                        let body = if method == "Logout" {
                            vec![BusValue::Bool(false), BusValue::Bool(false)]
                        } else {
                            vec![BusValue::Bool(false)]
                        };
                        let reply = bus.call(
                            "org.xfce.SessionManager",
                            "/org/xfce/SessionManager",
                            "org.xfce.Session.Manager",
                            method,
                            body,
                        )?;
                        if reply.kind != BusMessageKind::MethodReturn {
                            return Err(
                                format!("Session action rejected: {:?}", reply.error_name).into()
                            );
                        }
                        Ok(())
                    })()
                    .map_err(|error| error.to_string());
                    let _ = sender.send(result);
                });
                if let Some(window) = weak_window.upgrade() {
                    window.widget().destroy();
                }
            })?;
            add(&root, OwnedWidget::new(button), false)?;
        }
        let cancel = Button::new("Cancel");
        let weak = window.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                window.widget().destroy();
            }
        })?;
        add(&root, OwnedWidget::new(cancel), false)?;
        Ok(())
    }

    pub(super) fn finish_jobs(self: &Rc<Self>) {
        loop {
            match self.job_receiver.try_recv() {
                Ok(result) => {
                    self.pending_jobs
                        .set(self.pending_jobs.get().saturating_sub(1));
                    if let Err(error) = result {
                        self.error_dialog(&error);
                    }
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            }
        }
    }
}

fn entry_row(root: &WidgetBox, caption: &str, name: &str, value: &str) -> Result<Entry> {
    add(root, OwnedWidget::new(Label::new(caption)), false)?;
    let entry = Entry::new(value)?;
    entry.widget().set_name(Some(name))?;
    add(root, OwnedWidget::new(entry.clone()), false)?;
    Ok(entry)
}

impl App {
    pub(super) fn settings_manager(self: &Rc<Self>) -> Result<()> {
        let root = column();
        for (caption, action) in [
            ("Display scaling", "scaling"),
            ("Appearance", "appearance"),
            ("Panel", "panel"),
            ("Desktop", "desktop"),
            ("Session", "session"),
        ] {
            let button = Button::new(caption);
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    let result = match action {
                        "scaling" => app.scaling(),
                        "appearance" => app.appearance(),
                        "panel" => app.preferences_dialog(true),
                        "desktop" => app.preferences_dialog(false),
                        _ => app.logout_dialog(),
                    };
                    app.report(result);
                }
            })?;
            add(&root, OwnedWidget::new(button), false)?;
        }
        self.dialog("Desktop Settings — HexTk", &root)?;
        Ok(())
    }

    pub(super) fn preferences_dialog(self: &Rc<Self>, panel: bool) -> Result<()> {
        use hex_toolkit::desktop_shell::DesktopComponentPreferences;
        let path = DesktopComponentPreferences::path_for(&self.config);
        let preferences = DesktopComponentPreferences::load(&path)?;
        let root = column();
        let height = SpinButton::with_range(
            f64::from(DesktopComponentPreferences::MIN_PANEL_HEIGHT),
            f64::from(DesktopComponentPreferences::MAX_PANEL_HEIGHT),
            1.0,
        )?;
        height.set_value(f64::from(preferences.panel_height))?;
        height.widget().set_name(Some("panel-height"))?;
        let color = Entry::new(&preferences.desktop_color)?;
        color.widget().set_name(Some("desktop-color"))?;
        let directory = Entry::new(
            &preferences
                .desktop_directory
                .as_ref()
                .unwrap_or(&self.desktop_dir)
                .to_string_lossy(),
        )?;
        directory.widget().set_name(Some("desktop-directory"))?;
        if panel {
            add(
                &root,
                OwnedWidget::new(Label::new("Panel height (logical pixels)")),
                false,
            )?;
            add(&root, OwnedWidget::new(height.clone()), false)?;
        } else {
            add(
                &root,
                OwnedWidget::new(Label::new("Background color (#RRGGBB)")),
                false,
            )?;
            add(&root, OwnedWidget::new(color.clone()), false)?;
            add(
                &root,
                OwnedWidget::new(Label::new("Desktop files directory")),
                false,
            )?;
            add(&root, OwnedWidget::new(directory.clone()), false)?;
        }
        let status = Label::new("Changes apply to native desktop components.");
        status.set_line_wrap(true)?;
        add(&root, OwnedWidget::new(status.clone()), false)?;
        let apply = Button::new("Apply");
        let weak = Rc::downgrade(self);
        apply.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                let result = (|| -> Result<()> {
                    let mut preferences = DesktopComponentPreferences::load(&path)?;
                    if panel {
                        preferences.panel_height = height.value_as_int()?;
                    } else {
                        preferences.desktop_color = color.get_text()?.trim().into();
                        preferences.desktop_directory = Some(PathBuf::from(directory.get_text()?));
                    }
                    preferences.save(&path)?;
                    app.update_preferences()?;
                    status.set_text("Preferences applied.")?;
                    Ok(())
                })();
                if let Err(error) = result {
                    let _ = status.set_text(error.to_string());
                }
            }
        })?;
        add(&root, OwnedWidget::new(apply), false)?;
        self.dialog(
            if panel {
                "Panel — HexTk"
            } else {
                "Desktop — HexTk"
            },
            &root,
        )?;
        Ok(())
    }

    pub(super) fn update_preferences(&self) -> Result<()> {
        use hex_toolkit::desktop_shell::DesktopComponentPreferences;
        let preferences = DesktopComponentPreferences::load(
            &DesktopComponentPreferences::path_for(&self.config),
        )?;
        if self.preferences.borrow().as_ref() != Some(&preferences) {
            self.provider.load_from_data(
                &STYLE.replace("#253b53", &preferences.desktop_color),
                STYLE_PRIORITY,
            )?;
            self.preferences.replace(Some(preferences));
        }
        Ok(())
    }

    pub(super) fn panel_height(&self) -> i32 {
        self.preferences
            .borrow()
            .as_ref()
            .map(|preferences| preferences.panel_height)
            .unwrap_or(PANEL_HEIGHT)
    }
}
