//! Module: hex_toolkit.apps.xfce_session.shell
//! Purpose: Replace panel/task/workspace/application menus and desktop icons with native widgets.
//! Created: 2026-11-26
//! Architecture: Per-output windows share one runtime and explicit physical placement. Task
//! actions use EWMH; application/file launches use the native desktop-entry registry. Window
//! identities survive density changes; removed outputs retire their windows and reconnect anew.

use super::*;
use hex_toolkit::desktop_shell::{DesktopSnapshot, DesktopTaskAction};
use hex_toolkit::gdk_window::GdkWindowTypeHint;
use hex_toolkit::menu_button::MenuButton;
use hex_toolkit::{FlowBox, Image};
use std::collections::BTreeSet;
use std::path::Path;

const MAX_FILES: usize = 256;
const TASK_TITLE_CHARACTERS: usize = 24;
const SECONDARY_BUTTON: u32 = 3;
const DESKTOP_ICON_COLUMNS: u32 = 12;

pub(super) struct OutputSurfaces {
    panel: Window,
    desktop: Window,
    task_box: WidgetBox,
    workspace_box: WidgetBox,
    files: FlowBox,
    clock: Label,
    spacer: Label,
    panel_height: i32,
    snapshot: Option<GdkMonitorSnapshot>,
    tasks: Option<DesktopSnapshot>,
    file_names: Vec<PathBuf>,
}

impl OutputSurfaces {
    pub(super) fn destroy(&self) {
        self.panel.widget().destroy();
        self.desktop.widget().destroy();
    }

    fn new(app: &Rc<App>, snapshot: &GdkMonitorSnapshot) -> Result<Self> {
        let panel_root = WidgetBox::new(BoxOrientation::Horizontal, SPACING);
        panel_root
            .widget()
            .get_style_context()?
            .add_class("hextk-panel")?;
        let applications = MenuButton::new();
        applications.set_caption("Apps")?;
        applications.set_popup(Some(&app.menu()?))?;
        add(&panel_root, OwnedWidget::new(applications), false)?;
        let workspace_box = WidgetBox::new(BoxOrientation::Horizontal, 0);
        add(&panel_root, OwnedWidget::new(workspace_box.clone()), false)?;
        let show_desktop = Button::new("▢");
        show_desktop
            .widget()
            .set_tooltip_text(Some("Show desktop"))?;
        let weak = Rc::downgrade(app);
        show_desktop.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                let result = (|| -> Result<()> {
                    let snapshot = app
                        .runtime
                        .context()
                        .wait_future(app.backend.snapshot(), NATIVE_TIMEOUT)??;
                    app.runtime.context().wait_future(
                        app.backend.show_desktop(!snapshot.showing_desktop),
                        NATIVE_TIMEOUT,
                    )??;
                    Ok(())
                })();
                app.report(result);
            }
        })?;
        add(&panel_root, OwnedWidget::new(show_desktop), false)?;
        let task_box = WidgetBox::new(BoxOrientation::Horizontal, SPACING);
        let scroll = hex_toolkit::ScrolledWindow::new()?;
        configure_panel_scroll(&scroll)?;
        scroll.set_child(Some(OwnedWidget::new(task_box.clone())))?;
        add(&panel_root, OwnedWidget::new(scroll), true)?;
        let clock = Label::new("");
        add(&panel_root, OwnedWidget::new(clock.clone()), false)?;
        let session = Button::new("⋮");
        session.widget().set_tooltip_text(Some("Session actions"))?;
        let weak = Rc::downgrade(app);
        session.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.report(app.logout_dialog());
            }
        })?;
        add(&panel_root, OwnedWidget::new(session), false)?;
        let panel = surface(
            app,
            &format!("HexTk Panel — {}", snapshot.plug_name),
            &panel_root,
            GdkWindowTypeHint::Dock,
            snapshot,
        )?;
        let desktop_root = column();
        desktop_root
            .widget()
            .get_style_context()?
            .add_class("hextk-desktop")?;
        let context = app.menu()?;
        context.attach_to_widget(&desktop_root.widget(), None)?;
        desktop_root.widget().connect_specific_event(
            hex_toolkit::widget::WidgetEventKind::ButtonPress,
            move |event| {
                if event.event.get_button() == Some(SECONDARY_BUTTON) {
                    let _ = context.popup_at_pointer(Some(&event.event));
                    true
                } else {
                    false
                }
            },
        )?;
        let files = FlowBox::new();
        files.set_max_children_per_line(DESKTOP_ICON_COLUMNS)?;
        files.set_column_spacing(MARGIN as u32)?;
        files.set_row_spacing(MARGIN as u32)?;
        let spacer = Label::new("");
        spacer.widget().set_size_request(1, PANEL_HEIGHT)?;
        add(&desktop_root, OwnedWidget::new(spacer.clone()), false)?;
        add(&desktop_root, OwnedWidget::new(files.clone()), false)?;
        let desktop = surface(
            app,
            &format!("HexTk Desktop — {}", snapshot.plug_name),
            &desktop_root,
            GdkWindowTypeHint::Desktop,
            snapshot,
        )?;
        Ok(Self {
            panel,
            desktop,
            task_box,
            workspace_box,
            files,
            clock,
            spacer,
            panel_height: 0,
            snapshot: None,
            tasks: None,
            file_names: Vec::new(),
        })
    }

    fn place(&mut self, app: &Rc<App>, snapshot: &GdkMonitorSnapshot) -> Result<()> {
        if self.snapshot.as_ref() == Some(snapshot) && self.panel_height == app.panel_height() {
            return Ok(());
        }
        let context = app.runtime.context();
        for (window, physical_height) in [
            (
                &self.panel,
                u32::try_from(snapshot.scale.snap_edge(i64::from(app.panel_height()))?)?,
            ),
            (&self.desktop, snapshot.native_bounds.height()),
        ] {
            let native = window
                .widget()
                .get_window()
                .ok_or("desktop surface has no native window")?;
            native.set_scale_factor(snapshot.scale)?;
            let adapter = window
                .native_adapter()
                .ok_or("desktop surface has no owner binding")?;
            context.wait_future(
                adapter.set_physical_bounds(Some(hex_toolkit::geometry::PixelRect::new(
                    snapshot.native_bounds.x(),
                    snapshot.native_bounds.y(),
                    snapshot.native_bounds.width(),
                    physical_height,
                )?)),
                NATIVE_TIMEOUT,
            )??;
            context.wait_future(native.refresh_scaled_cursors(), NATIVE_TIMEOUT)??;
        }
        let panel = self
            .panel
            .widget()
            .get_window()
            .ok_or("panel disappeared")?;
        context.wait_future(
            app.backend.reserve_top_panel(
                panel.native_window().id(),
                u32::try_from(snapshot.native_bounds.x())?,
                snapshot.native_bounds.width(),
                u32::try_from(snapshot.scale.snap_edge(i64::from(app.panel_height()))?)?,
                u32::try_from(snapshot.native_bounds.y())?,
            ),
            NATIVE_TIMEOUT,
        )??;
        self.spacer
            .widget()
            .set_size_request(1, app.panel_height())?;
        self.panel_height = app.panel_height();
        self.snapshot = Some(snapshot.clone());
        Ok(())
    }

    fn refresh_tasks(&mut self, app: &Rc<App>, snapshot: &DesktopSnapshot) -> Result<()> {
        let zone = hex_toolkit::local_time::LocalTimeZone::local();
        let now = hex_toolkit::local_time::unix_now();
        let local = now + i64::from(zone.offset_at(now));
        const SECONDS_PER_MINUTE: i64 = 60;
        const MINUTES_PER_HOUR: i64 = 60;
        const HOURS_PER_DAY: i64 = 24;
        self.clock.set_text(format!(
            "{:02}:{:02}",
            local
                .div_euclid(SECONDS_PER_MINUTE * MINUTES_PER_HOUR)
                .rem_euclid(HOURS_PER_DAY),
            local
                .div_euclid(SECONDS_PER_MINUTE)
                .rem_euclid(MINUTES_PER_HOUR)
        ))?;
        if self.tasks.as_ref() == Some(snapshot) {
            return Ok(());
        }
        clear(&self.task_box)?;
        clear(&self.workspace_box)?;
        let workspaces = Menu::new(&app.menus)?;
        for (index, name) in snapshot.workspace_names.iter().enumerate() {
            let item = MenuItem::new_with_label(&format!("{} · {name}", index + 1))?;
            let weak = Rc::downgrade(app);
            item.connect_activate(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.report(
                        app.runtime
                            .context()
                            .wait_future(app.backend.switch_workspace(index as u32), NATIVE_TIMEOUT)
                            .map_err(Into::into)
                            .and_then(|result| result),
                    );
                }
            });
            workspaces.shell().append(&item)?;
        }
        workspaces.widget().show_all()?;
        let switch = MenuButton::new();
        switch.set_caption(&format!("{}", snapshot.workspace + 1))?;
        switch.widget().set_tooltip_text(Some("Switch workspace"))?;
        switch.set_popup(Some(&workspaces))?;
        add(&self.workspace_box, OwnedWidget::new(switch), false)?;
        for task in &snapshot.tasks {
            if task
                .workspace
                .is_some_and(|workspace| workspace != snapshot.workspace)
            {
                continue;
            }
            let caption: String = task.title.chars().take(TASK_TITLE_CHARACTERS).collect();
            let caption = if snapshot.active == Some(task.window) {
                format!("● {caption}")
            } else {
                caption
            };
            let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
            let button = Button::new(caption);
            button.widget().set_tooltip_text(Some(&task.title))?;
            let weak = Rc::downgrade(app);
            let id = task.window;
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.report(
                        app.runtime
                            .context()
                            .wait_future(
                                app.backend.task_action(id, DesktopTaskAction::Activate),
                                NATIVE_TIMEOUT,
                            )
                            .map_err(Into::into)
                            .and_then(|result| result),
                    );
                }
            })?;
            add(&row, OwnedWidget::new(button), false)?;
            let menu = Menu::new(&app.menus)?;
            for (label, action) in [
                ("Activate", DesktopTaskAction::Activate),
                ("Minimize", DesktopTaskAction::Minimize),
                ("Maximize / restore", DesktopTaskAction::ToggleMaximized),
                ("Close", DesktopTaskAction::Close),
            ] {
                let item = MenuItem::new_with_label(label)?;
                let weak = Rc::downgrade(app);
                item.connect_activate(move |_| {
                    if let Some(app) = weak.upgrade() {
                        app.report(
                            app.runtime
                                .context()
                                .wait_future(app.backend.task_action(id, action), NATIVE_TIMEOUT)
                                .map_err(Into::into)
                                .and_then(|result| result),
                        );
                    }
                });
                menu.shell().append(&item)?;
            }
            let actions = MenuButton::new();
            actions.set_caption("▾")?;
            menu.widget().show_all()?;
            actions.set_popup(Some(&menu))?;
            add(&row, OwnedWidget::new(actions), false)?;
            add(&self.task_box, OwnedWidget::new(row), false)?;
        }
        self.tasks = Some(snapshot.clone());
        Ok(())
    }

    fn refresh_files(&mut self, app: &Rc<App>) -> Result<()> {
        let directory = app
            .preferences
            .borrow()
            .as_ref()
            .and_then(|preferences| preferences.desktop_directory.clone())
            .unwrap_or_else(|| app.desktop_dir.clone());
        let mut files = if directory.is_dir() {
            std::fs::read_dir(&directory)?
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| {
                    path.file_name()
                        .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
                })
                .take(MAX_FILES)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        files.sort();
        if self.file_names == files {
            return Ok(());
        }
        // Retire actual child widgets; FlowBox owns their row wrappers.
        for child in self.files.children() {
            self.files.remove(&child)?;
            child.widget().destroy();
        }
        for path in &files {
            let name = path.file_name().unwrap().to_string_lossy();
            let button = Button::new(name.chars().take(TASK_TITLE_CHARACTERS).collect::<String>());
            let icon = Image::new_from_icon_name(
                Some(if path.is_dir() {
                    "folder"
                } else {
                    "text-x-generic"
                }),
                hex_toolkit::icon_set::IconSize::DIALOG,
                Rc::new(app.runtime.window_environment().icon_theme()),
            )?;
            button.set_image(Some(&icon))?;
            button.set_always_show_image(true)?;
            button.set_image_position(hex_toolkit::ButtonImagePosition::Top)?;
            button
                .widget()
                .set_tooltip_text(Some(&path.to_string_lossy()))?;
            let weak = Rc::downgrade(app);
            let path = path.clone();
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.open_file(&path);
                }
            })?;
            button.widget().show_all()?;
            self.files.insert(OwnedWidget::new(button), -1)?;
        }
        self.file_names = files;
        Ok(())
    }
}

impl App {
    pub(super) fn refresh(self: &Rc<Self>) -> Result<()> {
        if self.busy.replace(true) {
            return Ok(());
        }
        struct Busy<'a>(&'a Cell<bool>);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _busy = Busy(&self.busy);
        let context = self.runtime.context();
        context.wait_future(
            self.display.refresh_outputs(Default::default()),
            NATIVE_TIMEOUT,
        )??;
        self.report(self.apply_appearance());
        self.report(self.update_preferences());
        let snapshot = context.wait_future(self.backend.snapshot(), NATIVE_TIMEOUT)??;
        let monitors: Vec<_> = (0..self.display.get_n_monitors())
            .filter_map(|index| {
                self.display
                    .get_monitor(index)
                    .map(|monitor| monitor.snapshot())
            })
            .collect();
        let names: BTreeSet<_> = monitors
            .iter()
            .map(|monitor| monitor.plug_name.clone())
            .collect();
        let removed: Vec<_> = self
            .surfaces
            .borrow()
            .keys()
            .filter(|name| !names.contains(*name))
            .cloned()
            .collect();
        for name in removed {
            if let Some(surface) = self.surfaces.borrow_mut().remove(&name) {
                surface.destroy();
            }
        }
        for monitor in &monitors {
            if !self.surfaces.borrow().contains_key(&monitor.plug_name) {
                let surface = OutputSurfaces::new(self, monitor)?;
                self.surfaces
                    .borrow_mut()
                    .insert(monitor.plug_name.clone(), surface);
            }
            // Remove the host while native waits dispatch callbacks, so no RefCell borrow crosses
            // reentrant widget/native work. The busy guard prevents a second refresh owning it.
            let mut surface = self
                .surfaces
                .borrow_mut()
                .remove(&monitor.plug_name)
                .unwrap();
            let result = (|| -> Result<()> {
                surface.place(self, monitor)?;
                surface.refresh_tasks(self, &snapshot)?;
                surface.refresh_files(self)?;
                Ok(())
            })();
            self.surfaces
                .borrow_mut()
                .insert(monitor.plug_name.clone(), surface);
            result?;
        }
        for surface in self.surfaces.borrow().values() {
            for window in [&surface.panel, &surface.desktop] {
                if let Some(error) = window.take_native_error() {
                    eprintln!("native desktop window: {error}");
                }
                let mut widgets = vec![OwnedWidget::new(window.clone())];
                while let Some(widget) = widgets.pop() {
                    if let Some(error) = widget.widget_state().take_native_draw_error() {
                        eprintln!("native desktop draw: {error}");
                    }
                    if let Some(error) = widget.widget_state().take_frame_class_error() {
                        eprintln!("native desktop layout/draw: {error}");
                    }
                    if let Some(error) = widget.widget_state().take_frame_error() {
                        eprintln!("native desktop frame: {error}");
                    }
                    widgets.extend(widget.all_children()?);
                }
            }
        }
        self.notifications.poll(self)?;
        if let Some(path) = &self.status_file {
            let windows: Vec<_> = self.surfaces.borrow().iter().map(|(name, surface)| {
                let window = |window: &Window| window.widget().get_window().map(|window| serde_json::json!({
                    "id": window.native_window().id(), "scale": { "numerator": window.get_scale_factor().numerator(), "denominator": window.get_scale_factor().denominator() }
                }));
                serde_json::json!({"output": name, "panel": window(&surface.panel), "desktop": window(&surface.desktop)})
            }).collect();
            let record = serde_json::to_vec_pretty(
                &serde_json::json!({"version": 1, "components":windows,
                "workspace": snapshot.workspace, "tasks": snapshot.tasks.iter().map(|task| serde_json::json!({"id":task.window,"title":task.title})).collect::<Vec<_>>() }),
            )?;
            let temporary = path.with_extension("tmp");
            std::fs::write(&temporary, record)?;
            std::fs::rename(temporary, path)?;
        }
        Ok(())
    }

    fn open_file(self: &Rc<Self>, path: &Path) {
        let mut uri = String::from("file://");
        // Encode bytes without a shell, preserving non-ASCII names and URI delimiters.
        #[cfg(unix)]
        let bytes = {
            use std::os::unix::ffi::OsStrExt;
            path.as_os_str().as_bytes()
        };
        #[cfg(not(unix))]
        let bytes = path.to_str().unwrap_or("").as_bytes();
        for byte in bytes {
            if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
                uri.push(*byte as char);
            } else {
                uri.push_str(&format!("%{byte:02X}"));
            }
        }
        match hex_toolkit::uri_launcher::launch_default_for_uri(
            &uri,
            &self.directories,
            &UriLaunchEnvironment {
                display: Some(self.display.get_name().into()),
                parent: None,
            },
        ) {
            Ok(true) => (),
            Ok(false) => self.error_dialog("No application is configured to open this file."),
            Err(error) => self.error_dialog(&error.to_string()),
        }
    }
}

fn clear(parent: &WidgetBox) -> Result<()> {
    for child in OwnedWidget::new(parent.clone()).children()? {
        child.widget_state().destroy();
    }
    Ok(())
}

fn surface(
    app: &App,
    title: &str,
    root: &WidgetBox,
    hint: GdkWindowTypeHint,
    monitor: &GdkMonitorSnapshot,
) -> Result<Window> {
    let window = Window::with_environment(&app.runtime.window_environment())?;
    window.set_title(Some(title))?;
    window.request_decorated(false)?;
    window.set_default_size(1, 1)?;
    let viewport = hex_toolkit::ScrolledWindow::new()?;
    if hint == GdkWindowTypeHint::Dock {
        configure_panel_scroll(&viewport)?;
    }
    viewport.set_child(Some(OwnedWidget::new(root.clone())))?;
    viewport
        .widget()
        .get_style_context()?
        .add_class(match hint {
            GdkWindowTypeHint::Desktop => "hextk-desktop",
            _ => "hextk-panel",
        })?;
    window.set_child(Some(&OwnedWidget::new(viewport)))?;
    window.widget().realize()?;
    let native = window
        .widget()
        .get_window()
        .ok_or("desktop surface realization failed")?;
    let context = app.runtime.context();
    context.wait_future(native.set_type_hint(hint), NATIVE_TIMEOUT)??;
    context.wait_future(native.set_skip_taskbar_hint(true), NATIVE_TIMEOUT)??;
    context.wait_future(
        native.set_accept_focus(hint != GdkWindowTypeHint::Dock),
        NATIVE_TIMEOUT,
    )??;
    context.wait_future(native.stick(), NATIVE_TIMEOUT)??;
    native.set_scale_factor(monitor.scale)?;
    let height = if hint == GdkWindowTypeHint::Dock {
        u32::try_from(monitor.scale.snap_edge(i64::from(app.panel_height()))?)?
    } else {
        monitor.native_bounds.height()
    };
    let adapter = window
        .native_adapter()
        .ok_or("desktop surface has no native owner")?;
    context.wait_future(
        adapter.set_physical_bounds(Some(hex_toolkit::geometry::PixelRect::new(
            monitor.native_bounds.x(),
            monitor.native_bounds.y(),
            monitor.native_bounds.width(),
            height,
        )?)),
        NATIVE_TIMEOUT,
    )??;
    window.widget().show_all()?;
    if let Some(error) = window.take_native_error() {
        return Err(error.into());
    }
    Ok(window)
}

fn configure_panel_scroll(scroll: &hex_toolkit::ScrolledWindow) -> Result<()> {
    use hex_toolkit::scrolled_window::{ScrolledWindowPolicies, ScrolledWindowPolicy};
    scroll.set_min_content_width(1)?;
    scroll.set_min_content_height(1)?;
    scroll.set_policies(ScrolledWindowPolicies {
        horizontal: ScrolledWindowPolicy::External,
        vertical: ScrolledWindowPolicy::Never,
    })?;
    Ok(())
}
