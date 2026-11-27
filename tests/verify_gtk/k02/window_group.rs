//! Module: hex_toolkit.tests.verify_gtk.k02.window_group
//! Purpose: Verify GtkWindowGroup membership and grabs, the toplevel list and the default and
//! per-window icon functions against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: One sequence on scene toplevels w1 (holding a shown button b) and w2, as
//! V/probes/gtk-k02/window_group.c (probes/window_group.out). GTK's process-wide toplevel list
//! and default icons are the scene environment's. Icons use a 16x16 transparent image.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_k02_support::wait;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{Button, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::window_group::{WindowGroup, grab_get_current, list_toplevels};
use std::path::Path;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/window_group.out");
const KEY_FIELDS: usize = 2;
const MISSING_FILE: &str = "/nonexistent/k02.png";
const SIDE: u32 = 16;
const CLEAR: RgbaPixel = RgbaPixel {
    red: 0,
    green: 0,
    blue: 0,
    alpha: 0,
};
/// Destroyed-widget row under HexTk's terminal-destroy rule: GTK keeps a destroyed grab
/// holder on the group's grab stack; HexTk drops it.
const DESTROYED_ROWS: [(&str, &str); 1] = [("group|grab holder destroyed", "null")];

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(SIDE, SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, CLEAR).unwrap(),
        RgbProfile::Srgb,
    ))
}

struct Names<'a> {
    w1: &'a Window,
    w2: &'a Window,
    b: &'a WidgetState,
}

impl Names<'_> {
    fn who(&self, widget: Option<&WidgetState>) -> &'static str {
        match widget {
            None => "null",
            Some(w) if same_widget(w, &self.w1.widget()) => "w1",
            Some(w) if same_widget(w, &self.w2.widget()) => "w2",
            Some(w) if same_widget(w, self.b) => "b",
            Some(_) => "other",
        }
    }

    fn grab(&self, grab: Option<OwnedWidget>) -> &'static str {
        self.who(grab.map(|grab| grab.widget_state()).as_ref())
    }

    fn members(&self, group: &WindowGroup) -> String {
        let names: Vec<&str> = group
            .list_windows()
            .iter()
            .map(|window| self.who(Some(&window.widget())))
            .collect();
        format!("[{}]", names.join(","))
    }
}

#[test]
fn window_groups_track_members_and_grabs_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = scene.runtime().window_environment();
        let base = list_toplevels(&environment).len();
        let (w1, w2) = (scene.window(), scene.window());
        let button = Button::new("b");
        let b = button.widget().clone();
        w1.set_child(Some(&OwnedWidget::new(button.clone())))
            .unwrap();
        b.show().unwrap();
        w1.widget().show().unwrap();
        assert!(scene.settle_until(|| w1.widget().get_mapped()), "w1 maps");
        let names = Names {
            w1: &w1,
            w2: &w2,
            b: &b,
        };
        let mut rows: Vec<(&str, String)> = Vec::new();
        let delta = |count: usize| (count as i64 - base as i64).to_string();
        rows.push((
            "list_toplevels two new",
            delta(list_toplevels(&environment).len()),
        ));
        let group = WindowGroup::new();
        rows.push(("new list_windows", names.members(&group)));
        rows.push(("has_group default", i32::from(w1.has_group()).to_string()));
        let _ = group.add_window(&w1);
        let own = if w1.get_group().same_group(&group) {
            "group"
        } else {
            "other"
        };
        rows.push((
            "add w1",
            format!(
                "{} {} {own}",
                names.members(&group),
                i32::from(w1.has_group())
            ),
        ));
        let _ = group.add_window(&w1);
        rows.push(("add w1 again", names.members(&group)));
        let _ = group.add_window(&w2);
        rows.push(("add w2", names.members(&group)));
        rows.push((
            "current grab none",
            names.grab(group.get_current_grab()).to_owned(),
        ));
        let owned = OwnedWidget::new(button.clone());
        let _ = group.add_grab(&owned);
        let default_grab = names.grab(grab_get_current(&environment));
        rows.push((
            "grab_add b",
            format!(
                "{} {default_grab} {}",
                names.grab(group.get_current_grab()),
                i32::from(group.has_grab(&b))
            ),
        ));
        group.remove_grab(&b);
        rows.push((
            "grab_remove b",
            format!(
                "{} {}",
                names.grab(group.get_current_grab()),
                i32::from(group.has_grab(&b))
            ),
        ));
        let pointer = environment
            .native_services()
            .and_then(|services| services.displays.get_default_display())
            .and_then(|display| display.get_default_seat())
            .and_then(|seat| seat.get_pointer())
            .expect("the scene display has a pointer");
        let _ = group.add_device_grab(&owned, &pointer, true);
        rows.push((
            "device_grab_add b",
            format!(
                "{} {}",
                names.grab(group.get_current_device_grab(&pointer)),
                names.grab(group.get_current_grab())
            ),
        ));
        group.remove_device_grab(&b, &pointer);
        let device = names.grab(group.get_current_device_grab(&pointer));
        rows.push(("device_grab_remove b", device.to_owned()));
        let _ = group.add_grab(&owned);
        b.destroy();
        rows.push((
            "grab holder destroyed",
            names.grab(group.get_current_grab()).to_owned(),
        ));
        let _ = group.remove_window(&w2);
        rows.push((
            "remove w2",
            format!("{} {}", names.members(&group), i32::from(w2.has_group())),
        ));
        let _ = group.remove_window(&w2);
        rows.push(("remove w2 again", names.members(&group)));
        w1.widget().destroy();
        rows.push(("member destroyed", names.members(&group)));
        rows.push((
            "list_toplevels after destroy",
            delta(list_toplevels(&environment).len()),
        ));
        let mut sweep = Sweep::new("window group");
        for (case, got) in rows {
            let key = format!("group|{case}");
            let want = DESTROYED_ROWS
                .iter()
                .find(|(name, _)| *name == key)
                .map_or_else(|| table.want(&key), |(_, row)| row);
            sweep.check(case, "group", got.as_str(), want);
        }
        w2.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn default_and_window_icons_set_read_and_reject_missing_files_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = scene.runtime().window_environment();
        let image = pixels();
        let text = |name: Option<Arc<str>>| name.map_or("null".to_owned(), |n| n.to_string());
        let mut rows: Vec<(&str, String)> = Vec::new();
        rows.push((
            "default icon name",
            text(environment.get_default_icon_name()),
        ));
        let _ = wait(&scene, environment.set_default_icon_name(Some("edit-copy")));
        rows.push((
            "set default icon name",
            text(environment.get_default_icon_name()),
        ));
        let _ = wait(&scene, environment.set_default_icon_list(&[image.clone()]));
        let count = || environment.get_default_icon_list().len().to_string();
        rows.push(("set default icon list", count()));
        let loaded = wait(
            &scene,
            environment.set_default_icon_from_file(Path::new(MISSING_FILE)),
        );
        rows.push((
            "default icon from missing file",
            format!("{} {}", i32::from(loaded.is_ok()), count()),
        ));
        let _ = wait(&scene, environment.set_default_icon_list(&[]));
        rows.push(("clear default icon list", count()));
        let window = scene.window();
        let loaded = wait(&scene, window.set_icon_from_file(Path::new(MISSING_FILE)));
        let icon = |window: &Window| {
            if window.get_icon().is_some() {
                "pixbuf"
            } else {
                "null"
            }
        };
        rows.push((
            "window icon from missing file",
            format!("{} {}", i32::from(loaded.is_ok()), icon(&window)),
        ));
        let _ = wait(&scene, window.set_icon(Some(image.clone())));
        let same = window
            .get_icon()
            .is_some_and(|got| Arc::ptr_eq(&got, &image));
        rows.push((
            "window set_icon",
            format!(
                "{} {}",
                if same { "pixbuf" } else { "other" },
                window.get_icon_list().len()
            ),
        ));
        let _ = wait(&scene, window.set_icon(None));
        rows.push(("window set_icon null", icon(&window).to_owned()));
        window.widget().destroy();
        let mut sweep = Sweep::new("icons");
        for (case, got) in rows {
            sweep.check(
                case,
                "icon",
                got.as_str(),
                table.want(&format!("icon|{case}")),
            );
        }
        sweep.finish();
    });
}
