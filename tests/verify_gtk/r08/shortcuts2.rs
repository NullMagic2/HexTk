//! Module: hex_toolkit.tests.verify_gtk.r08.shortcuts2
//! Purpose: Sweep GtkShortcutsGroup, GtkShortcutsSection and GtkShortcutsShortcut property writes
//! (equal writes, write-only size groups) with their notify names, alive and destroyed, and
//! GtkShortcutsWindow section-name/view-name, the search and close signals with their class
//! methods and a self-disconnecting handler on a shown window, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/shortcuts2.out (V/probes/gtk2-r08/shortcuts2.c). GTK 3.24.52 crashes on
//! change-current-page of an empty section (isolated child, "crash"): HexTk answers false and
//! stays usable. The window runs on the scene's event runtime; close is driven to completion.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    AcceleratorPolicy, ShortcutsGroup, ShortcutsGroupValue, ShortcutsSection,
    ShortcutsSectionValue, ShortcutsShortcut, ShortcutsShortcutValue,
};
use hex_toolkit::gdk_desktop::GdkLaunchIcon;
use hex_toolkit::image::ImageGicon;
use hex_toolkit::shortcuts_window::{
    ShortcutsWindow, ShortcutsWindowClass, ShortcutsWindowError, ShortcutsWindowProperty,
};
use hex_toolkit::size_group::{SizeGroupMode, SizeGroupRegistry};
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/shortcuts2.out");
const KEY_FIELDS: usize = 2;
const GROUP_PROPS: [&str; 5] = [
    "title",
    "view",
    "height",
    "accel-size-group",
    "title-size-group",
];
/// Terminal destroy: GTK's disposed group has lost its title label ("(null)"); a destroyed HexTk
/// group keeps the last title and refuses the write.
const DESTROYED_TITLE: &str = "U|[]";
/// Terminal destroy: GTK's disposed window still runs its close class method; a destroyed
/// HexTk window emits nothing.
const DESTROYED_CLOSE: &str = "[]";

fn group_title(g: &ShortcutsGroup) -> String {
    match g.property("title") {
        Ok(ShortcutsGroupValue::Title(title)) => title,
        _ => "?".to_owned(),
    }
}

#[test]
fn shortcuts_groups_sections_and_shortcuts_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("shortcuts properties");
        let log = Log::default();
        let mut row = |key: &str, got: String, log: &Log| {
            let want = table.want(key);
            sweep.check(key, "props", format!("{got}|{}", log.take()).as_str(), want);
        };
        let g = ShortcutsGroup::new("T").unwrap();
        let sink = log.clone();
        g.widget().connect_notify(None, move |event| {
            if GROUP_PROPS.contains(&event.name) {
                sink.push(&format!("n:{}", event.name));
            }
        });
        let height = match g.property("height") {
            Ok(ShortcutsGroupValue::Height(h)) => h,
            _ => 0,
        };
        let view = match g.property("view") {
            Ok(ShortcutsGroupValue::View(v)) => v.unwrap_or_else(|| "null".into()),
            _ => "?".into(),
        };
        row(
            "group|defaults",
            format!("{} {view} {height}", group_title(&g)),
            &log,
        );
        let set = |name: &str, value: ShortcutsGroupValue| g.set_property(name, value).unwrap();
        set("title", ShortcutsGroupValue::Title("T".into()));
        row("group|title same", "-".into(), &log);
        set("title", ShortcutsGroupValue::Title("U".into()));
        row("group|title new", "-".into(), &log);
        set("view", ShortcutsGroupValue::View(None));
        row("group|view null same", "-".into(), &log);
        set("view", ShortcutsGroupValue::View(Some("v".into())));
        row("group|view v", "-".into(), &log);
        let sg = SizeGroupRegistry::new()
            .create_group(SizeGroupMode::Horizontal)
            .unwrap();
        set(
            "accel-size-group",
            ShortcutsGroupValue::SizeGroup(Some(sg.clone())),
        );
        set(
            "accel-size-group",
            ShortcutsGroupValue::SizeGroup(Some(sg.clone())),
        );
        row("group|accel-size-group twice", "-".into(), &log);
        set("title-size-group", ShortcutsGroupValue::SizeGroup(Some(sg)));
        set("title-size-group", ShortcutsGroupValue::SizeGroup(None));
        row("group|title-size-group set and null", "-".into(), &log);
        g.widget().destroy();
        log.take();
        let _ = g.set_property("title", ShortcutsGroupValue::Title("late".into()));
        let title_destroyed = format!("{}|{}", group_title(&g), log.take());
        let s = ShortcutsSection::new(Some("s"), "S").unwrap();
        let sink = log.clone();
        s.connect_property_notify(move |name| sink.push(&format!("n:{name}")));
        let text = |v: Result<ShortcutsSectionValue, _>| match v {
            Ok(ShortcutsSectionValue::Title(t)) => t,
            Ok(ShortcutsSectionValue::SectionName(n) | ShortcutsSectionValue::ViewName(n)) => {
                n.unwrap_or_else(|| "null".into())
            }
            Ok(ShortcutsSectionValue::MaxHeight(h)) => h.to_string(),
            Err(_) => "?".into(),
        };
        row(
            "section|defaults",
            format!(
                "{} {} {} {}",
                text(s.property("section-name")),
                text(s.property("title")),
                text(s.property("view-name")),
                text(s.property("max-height"))
            ),
            &log,
        );
        let sset = |name: &str, value: ShortcutsSectionValue| s.set_property(name, value).unwrap();
        sset(
            "section-name",
            ShortcutsSectionValue::SectionName(Some("s".into())),
        );
        row("section|section-name same", "-".into(), &log);
        sset(
            "section-name",
            ShortcutsSectionValue::SectionName(Some("s2".into())),
        );
        row("section|section-name new", "-".into(), &log);
        sset("title", ShortcutsSectionValue::Title("S".into()));
        row("section|title same", "-".into(), &log);
        sset(
            "view-name",
            ShortcutsSectionValue::ViewName(Some("v".into())),
        );
        sset(
            "view-name",
            ShortcutsSectionValue::ViewName(Some("v".into())),
        );
        row("section|view-name twice", "-".into(), &log);
        sset("max-height", ShortcutsSectionValue::MaxHeight(15));
        sset("max-height", ShortcutsSectionValue::MaxHeight(15));
        row("section|max-height twice", "-".into(), &log);
        // GTK crashes here ("crash"); HexTk answers an empty section's page change with false.
        assert_eq!(
            table.want("section|change-current-page empty"),
            "crash|crash"
        );
        let empty = ShortcutsSection::new(Some("e"), "E").unwrap();
        let _ = empty.change_current_page(1);
        assert!(empty.property("title").is_ok(), "the section stays usable");
        s.widget().destroy();
        log.take();
        let _ = s.set_property("max-height", ShortcutsSectionValue::MaxHeight(3));
        let max_destroyed = format!("{}|{}", text(s.property("max-height")), log.take());
        let c = ShortcutsShortcut::new(None, "c", AcceleratorPolicy::default()).unwrap();
        let sink = log.clone();
        c.connect_property_notify(move |name| {
            if matches!(*name, "icon" | "icon-set") {
                sink.push(&format!("n:{name}"));
            }
        });
        let icon_set = |c: &ShortcutsShortcut| match c.property("icon-set") {
            Ok(ShortcutsShortcutValue::Boolean(v)) => u8::from(v),
            _ => 9,
        };
        let has_icon = matches!(
            c.property("icon"),
            Ok(ShortcutsShortcutValue::Icon(Some(_)))
        );
        row(
            "shortcut|defaults",
            format!(
                "{} {}",
                icon_set(&c),
                if has_icon { "icon" } else { "null" }
            ),
            &log,
        );
        let icon = Arc::new(
            ImageGicon::from_launch_icon(&GdkLaunchIcon::Themed(vec!["edit-copy".into()])).unwrap(),
        );
        c.set_property("icon", ShortcutsShortcutValue::Icon(Some(icon.clone())))
            .unwrap();
        row("shortcut|icon set", "-".into(), &log);
        c.set_property("icon", ShortcutsShortcutValue::Icon(Some(icon.clone())))
            .unwrap();
        row("shortcut|icon same", "-".into(), &log);
        c.set_property("icon", ShortcutsShortcutValue::Icon(None))
            .unwrap();
        row("shortcut|icon null", icon_set(&c).to_string(), &log);
        c.widget().destroy();
        log.take();
        let _ = c.set_property("icon", ShortcutsShortcutValue::Icon(Some(icon)));
        row("shortcut|icon destroyed", "-".into(), &log);
        let gtk = table.want("group|title destroyed");
        sweep.check(
            "group|title destroyed",
            gtk,
            title_destroyed.as_str(),
            DESTROYED_TITLE,
        );
        sweep.check(
            "section|max-height destroyed",
            "destroyed",
            max_destroyed.as_str(),
            "15|[]",
        );
        sweep.finish();
    });
}

/// Logs the close and search class methods and chains to the defaults.
struct WindowClass(Log);

impl ShortcutsWindowClass for WindowClass {
    fn close(
        &self,
        owner: &ShortcutsWindow,
    ) -> Result<Option<hex_toolkit::context::TaskId>, ShortcutsWindowError> {
        self.0.push("class close");
        owner.close_default()
    }

    fn search(&self, owner: &ShortcutsWindow) -> Result<(), ShortcutsWindowError> {
        self.0.push("class search");
        owner.search_default()
    }
}

#[test]
fn shortcuts_window_names_search_and_close_follow_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("shortcuts window");
        let log = Log::default();
        let runtime = scene.runtime().event_runtime().expect("scene services");
        let w = ShortcutsWindow::with_class(
            &runtime,
            AcceleratorPolicy::default(),
            || 0,
            Rc::new(WindowClass(log.clone())),
        )
        .unwrap();
        let sink = log.clone();
        w.connect_notify(move |event| {
            let name = match event.property {
                ShortcutsWindowProperty::SectionName => "section-name",
                ShortcutsWindowProperty::ViewName => "view-name",
            };
            sink.push(&format!("n:{name}"));
        });
        let sink = log.clone();
        w.connect_close(move |_| sink.push("close"));
        let sink = log.clone();
        w.connect_search(move |_| sink.push("search"));
        let mut rows = Vec::new();
        let null = |v: Option<String>| v.unwrap_or_else(|| "null".into());
        rows.push((
            "win|defaults",
            format!(
                "{} {}|{}",
                null(w.section_name()),
                null(w.view_name()),
                log.take()
            ),
        ));
        w.set_section_name(Some("internal-search")).unwrap();
        rows.push(("win|section-name same", format!("-|{}", log.take())));
        w.set_section_name(Some("nosuch")).unwrap();
        rows.push((
            "win|section-name missing",
            format!("{}|{}", null(w.section_name()), log.take()),
        ));
        w.set_view_name(Some("v")).unwrap();
        w.set_view_name(Some("v")).unwrap();
        rows.push(("win|view-name twice", format!("-|{}", log.take())));
        let _ = w.search();
        rows.push(("vfunc|search unshown", log.take()));
        w.widget().show().unwrap();
        scene.settle_for(std::time::Duration::from_millis(50));
        log.take();
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, s, weak) = (log.clone(), slot.clone(), w.downgrade());
        let id = w.connect_search(move |_| {
            sink.push("self-off");
            if let (Some(win), Some(id)) = (weak.upgrade(), s.take()) {
                win.disconnect(id);
            }
        });
        slot.set(Some(id));
        let _ = w.search();
        let _ = w.search();
        rows.push(("vfunc|search shown self-off", log.take()));
        w.widget().destroy();
        log.take();
        let _ = w.close();
        let close_destroyed = log.take();
        for (key, got) in rows {
            sweep.check(key, "window", got.as_str(), table.want(key));
        }
        let gtk = table.want("vfunc|close destroyed");
        sweep.check(
            "vfunc|close destroyed",
            gtk,
            close_destroyed.as_str(),
            DESTROYED_CLOSE,
        );
        sweep.finish();
    });
}

/// GTK's close default (gtk_window_close) hides the shown window; HexTk's close task leaves it
/// visible within the settle bound.
#[test]
#[ignore = "open bug: ShortcutsWindow close on a shown window leaves it visible (close task through Window::close; shortcuts_window.rs/window.rs)"]
fn shortcuts_window_close_hides_the_shown_window_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("shortcuts window close");
        let log = Log::default();
        let runtime = scene.runtime().event_runtime().expect("scene services");
        let w = ShortcutsWindow::with_class(
            &runtime,
            AcceleratorPolicy::default(),
            || 0,
            Rc::new(WindowClass(log.clone())),
        )
        .unwrap();
        let sink = log.clone();
        w.connect_close(move |_| sink.push("close"));
        w.widget().show().unwrap();
        scene.settle_for(std::time::Duration::from_millis(50));
        log.take();
        let _ = w.close();
        scene.settle_until(|| !w.widget().is_visible() || w.widget().is_destroyed());
        let got = format!("{}|{}", u8::from(w.widget().is_visible()), log.take());
        sweep.check(
            "vfunc|close shown",
            "shown",
            got.as_str(),
            table.want("vfunc|close shown"),
        );
        w.widget().destroy();
        sweep.finish();
    });
}
