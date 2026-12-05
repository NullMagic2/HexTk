//! Module: hex_toolkit.tests.verify_gtk.s05.shortcuts
//! Purpose: Sweep the GtkShortcutsGroup, GtkShortcutsSection and GtkShortcutsWindow properties
//! through the widget phases, change-current-page dispatch and re-entrant handlers, and the
//! ShortcutsWindow close class method with re-entrant close handlers, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/shortcuts5.out (V/probes/gtk3-s05/shortcuts5.c). Write-only
//! size-group properties are seen through the size group's widget count. GTK crashes on
//! change-current-page of a destroyed or never-mapped section and from a handler that destroys
//! it (isolated children); HexTk's destroyed section emits nothing. The window's toplevel joins
//! the scene's native services so show realizes it, as GTK's close needs a realized window.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    AcceleratorPolicy, ShortcutsGroup, ShortcutsGroupValue, ShortcutsSection,
    ShortcutsSectionValue, ShortcutsShortcut,
};
use hex_toolkit::shortcuts_window::ShortcutsWindow;
use hex_toolkit::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::widget::{WidgetChange, WidgetEventKind};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/shortcuts5.out");
/// The probe's spin after each close (the delete event goes through an idle).
const CLOSE_SETTLE: Duration = Duration::from_millis(200);
const GROUP_NOTIFIES: [&str; 2] = ["view", "height"];

fn shortcut(accel: &str, title: &str) -> ShortcutsShortcut {
    ShortcutsShortcut::new(Some(accel), title, AcceleratorPolicy::default()).unwrap()
}

fn count(group: &SizeGroup) -> usize {
    group.get_widgets().map_or(0, |widgets| widgets.len())
}

fn view(g: &ShortcutsGroup) -> String {
    match g.property("view") {
        Ok(ShortcutsGroupValue::View(view)) => view.unwrap_or_else(|| "null".to_owned()),
        _ => "?".to_owned(),
    }
}

fn height(g: &ShortcutsGroup) -> usize {
    match g.property("height") {
        Ok(ShortcutsGroupValue::Height(height)) => height,
        _ => 0,
    }
}

/// GTK's destroyed group takes the view write (its children, and so the size-group members,
/// are gone); terminal destroy refuses the writes and notifies nothing.
const DESTROYED_GROUP_WRITES: &str = "null 0 0|[]";
/// GTK's destroyed section takes the three writes (one frozen notify batch); refused here.
const DESTROYED_SECTION_WRITES: &str = "s S null|[]";
/// GTK's destroyed window has lost its sections (its stack shows internal-search) and still
/// notifies a write; HexTk's destroyed stack has no visible child and the write is refused.
const DESTROYED_WINDOW_READ: &str = "null|[]";
const DESTROYED_WINDOW_WRITES: &str = "null|[]";

fn group_rows(scene: &Scene, rows: &mut Rows, registry: &SizeGroupRegistry, phase: Phase) {
    let kind = format!("group {}", phase.label());
    let g = ShortcutsGroup::new("G").unwrap();
    g.add(&shortcut("<Control>a", "one")).unwrap();
    let placed = scene.place(&OwnedWidget::new(g.clone()), phase);
    let log = Log::default();
    let sink = log.clone();
    g.widget().connect_notify(None, move |event| {
        if GROUP_NOTIFIES.contains(&event.name) {
            sink.push(format!("n:{}", event.name));
        }
    });
    let accel = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let title = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    rows.check(
        "prop",
        &kind,
        "read",
        format!("{} {}|{}", view(&g), height(&g), log.take()),
    );
    if phase == Phase::Destroyed {
        let _ = g.set_property("view", ShortcutsGroupValue::View(Some("v".into())));
        let _ = g.set_property(
            "accel-size-group",
            ShortcutsGroupValue::SizeGroup(Some(accel.clone())),
        );
        let _ = g.set_property(
            "title-size-group",
            ShortcutsGroupValue::SizeGroup(Some(title.clone())),
        );
        let got = format!(
            "{} {} {}|{}",
            view(&g),
            count(&accel),
            count(&title),
            log.take()
        );
        rows.check_named("prop", &kind, "writes", &got, DESTROYED_GROUP_WRITES);
        return;
    }
    let set = |name: &str, value: ShortcutsGroupValue| g.set_property(name, value).unwrap();
    set("view", ShortcutsGroupValue::View(Some("v".into())));
    rows.check(
        "prop",
        &kind,
        "view v",
        format!("{}|{}", view(&g), log.take()),
    );
    set("view", ShortcutsGroupValue::View(Some("v".into())));
    rows.check("prop", &kind, "view v again", format!("-|{}", log.take()));
    let two = shortcut("<Control>b", "two");
    g.add(&two).unwrap();
    rows.check(
        "prop",
        &kind,
        "height after add",
        format!("{}|{}", height(&g), log.take()),
    );
    two.widget().hide().unwrap();
    rows.check(
        "prop",
        &kind,
        "height after hide",
        format!("{}|{}", height(&g), log.take()),
    );
    set(
        "accel-size-group",
        ShortcutsGroupValue::SizeGroup(Some(accel.clone())),
    );
    rows.check(
        "prop",
        &kind,
        "accel-size-group set",
        format!("{}|{}", count(&accel), log.take()),
    );
    set(
        "title-size-group",
        ShortcutsGroupValue::SizeGroup(Some(title.clone())),
    );
    rows.check(
        "prop",
        &kind,
        "title-size-group set",
        format!("{}|{}", count(&title), log.take()),
    );
    g.add(&shortcut("<Control>c", "three")).unwrap();
    rows.check(
        "prop",
        &kind,
        "add after size groups",
        format!("{} {}|{}", count(&accel), count(&title), log.take()),
    );
    set("title-size-group", ShortcutsGroupValue::SizeGroup(None));
    rows.check(
        "prop",
        &kind,
        "title-size-group null",
        format!("{}|{}", count(&title), log.take()),
    );
    set("accel-size-group", ShortcutsGroupValue::SizeGroup(None));
    rows.check(
        "prop",
        &kind,
        "accel-size-group null",
        format!("{}|{}", count(&accel), log.take()),
    );
    drop(placed);
}

fn section_text(s: &ShortcutsSection, name: &str) -> String {
    match s.property(name) {
        Ok(ShortcutsSectionValue::Title(title)) => title,
        Ok(ShortcutsSectionValue::SectionName(value) | ShortcutsSectionValue::ViewName(value)) => {
            value.unwrap_or_else(|| "null".to_owned())
        }
        _ => "?".to_owned(),
    }
}

fn section_rows(scene: &Scene, rows: &mut Rows, phase: Phase) {
    let kind = format!("section {}", phase.label());
    let s = ShortcutsSection::new(Some("s"), "S").unwrap();
    let placed = scene.place(&OwnedWidget::new(s.clone()), phase);
    let log = Log::default();
    let sink = log.clone();
    s.connect_property_notify(move |name| sink.push(format!("n:{name}")));
    let all = |s: &ShortcutsSection| {
        format!(
            "{} {} {}",
            section_text(s, "section-name"),
            section_text(s, "title"),
            section_text(s, "view-name")
        )
    };
    rows.check("prop", &kind, "read", format!("{}|{}", all(&s), log.take()));
    let write = |name: &str, value: ShortcutsSectionValue| s.set_property(name, value);
    let writes = [
        write(
            "section-name",
            ShortcutsSectionValue::SectionName(Some("s2".into())),
        ),
        write("title", ShortcutsSectionValue::Title("T2".into())),
        write(
            "view-name",
            ShortcutsSectionValue::ViewName(Some("v2".into())),
        ),
    ];
    if phase == Phase::Destroyed {
        assert!(
            writes.iter().all(Result::is_err),
            "destroyed writes refused"
        );
        let got = format!("{}|{}", all(&s), log.take());
        rows.check_named("prop", &kind, "writes", &got, DESTROYED_SECTION_WRITES);
        return;
    }
    rows.check(
        "prop",
        &kind,
        "write all",
        format!("{}|{}", all(&s), log.take()),
    );
    write("section-name", ShortcutsSectionValue::SectionName(None)).unwrap();
    write("view-name", ShortcutsSectionValue::ViewName(None)).unwrap();
    rows.check(
        "prop",
        &kind,
        "write null",
        format!(
            "{} {}|{}",
            section_text(&s, "section-name"),
            section_text(&s, "view-name"),
            log.take()
        ),
    );
    drop(placed);
}

fn shortcuts_window(scene: &Scene) -> ShortcutsWindow {
    let runtime = scene.runtime().event_runtime().expect("scene services");
    let w = ShortcutsWindow::new(&runtime, AcceleratorPolicy::default(), || 0).unwrap();
    let services = scene.runtime().window_environment().native_services();
    w.window().environment().set_native_services(services);
    for (name, title) in [("s1", "One"), ("s2", "Two")] {
        let section = ShortcutsSection::new(Some(name), title).unwrap();
        section.widget().show().unwrap();
        w.add_section(&section).unwrap();
    }
    w
}

fn place_window(scene: &Scene, w: &ShortcutsWindow, phase: Phase) {
    if phase == Phase::Unrealized {
        return;
    }
    w.widget().show().unwrap();
    assert!(
        scene.settle_until(|| w.widget().get_mapped()),
        "window maps"
    );
    match phase {
        Phase::Hidden => w.widget().hide().unwrap(),
        Phase::Destroyed => w.widget().destroy(),
        _ => {}
    }
}

fn window_rows(scene: &Scene, rows: &mut Rows, phase: Phase) {
    let kind = format!("window {}", phase.label());
    let w = shortcuts_window(scene);
    place_window(scene, &w, phase);
    let log = Log::default();
    let sink = log.clone();
    w.connect_notify(move |event| {
        if event.property == hex_toolkit::shortcuts_window::ShortcutsWindowProperty::SectionName {
            sink.push("n:section-name");
        }
    });
    let name = |w: &ShortcutsWindow| w.section_name().unwrap_or_else(|| "null".to_owned());
    let read = format!("{}|{}", name(&w), log.take());
    if phase == Phase::Destroyed {
        rows.check_named("prop", &kind, "read", &read, DESTROYED_WINDOW_READ);
        let _ = w.set_section_name(Some("s2"));
        let got = format!("{}|{}", name(&w), log.take());
        rows.check_named("prop", &kind, "writes", &got, DESTROYED_WINDOW_WRITES);
        return;
    }
    rows.check("prop", &kind, "read", read);
    w.set_section_name(Some("s2")).unwrap();
    rows.check(
        "prop",
        &kind,
        "section-name s2",
        format!("{}|{}", name(&w), log.take()),
    );
    w.set_section_name(Some("nosuch")).unwrap();
    rows.check(
        "prop",
        &kind,
        "section-name nosuch",
        format!("{}|{}", name(&w), log.take()),
    );
    w.widget().destroy();
}

#[test]
fn shortcuts_group_section_and_window_properties_follow_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("shortcuts properties through phases");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let registry = SizeGroupRegistry::new();
        for phase in Phase::ALL {
            group_rows(&scene, &mut rows, &registry, phase);
        }
        for phase in Phase::ALL {
            section_rows(&scene, &mut rows, phase);
        }
        for phase in Phase::ALL {
            window_rows(&scene, &mut rows, phase);
        }
        sweep.finish();
    });
}

/// Four groups of three shortcuts with max-height 4: two pages.
fn paged_section() -> ShortcutsSection {
    let s = ShortcutsSection::new(Some("p"), "P").unwrap();
    s.set_property("max-height", ShortcutsSectionValue::MaxHeight(4))
        .unwrap();
    for gi in 0..4 {
        let g = ShortcutsGroup::new(&format!("G{gi}")).unwrap();
        for i in 0..3 {
            g.add(&shortcut("<Control>a", &format!("s{gi}{i}")))
                .unwrap();
        }
        g.widget().show().unwrap();
        s.add(&g).unwrap();
    }
    s
}

fn pages(s: &ShortcutsSection) -> String {
    let snapshot = s.stack().snapshot();
    let visible = snapshot
        .children
        .iter()
        .position(|page| Some(page.id) == snapshot.visible_child)
        .map_or(-1, |index| index as i32);
    format!("{} {visible}", snapshot.children.len())
}

fn emit(rows: &mut Rows, s: &ShortcutsSection, log: &Log, case: &str, step: &str, offset: i32) {
    let handled = s.change_current_page(offset).unwrap_or(false);
    rows.check(
        "page",
        case,
        step,
        format!("{} {}|{}", u8::from(handled), pages(s), log.take()),
    );
}

fn logging(
    log: &Log,
    name: &'static str,
    value: bool,
) -> impl Fn(&hex_toolkit::accelerator::ShortcutsSectionPageRequest) -> bool + 'static {
    let sink = log.clone();
    move |request| {
        sink.push(format!("{name}({})", request.offset));
        value
    }
}

/// GTK crashes in all three; terminal destroy emits nothing on a destroyed section and ends at a
/// destroying handler; a never-mapped HexTk section has one unflowed page (bell, handled).
const PAGE_CRASH_ROWS: [(&str, &str, &str); 3] = [
    ("reentrant", "destroy in handler", "0|[destroy(1)]"),
    ("destroyed", "emit", "0|[]"),
    ("unrealized", "emit", "1 1 0|[before(1)]"),
];

#[test]
fn change_current_page_runs_handlers_class_and_after_handlers_and_survives_reentry_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("change-current-page");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let s = paged_section();
        let placed = scene.place(&OwnedWidget::new(s.clone()), Phase::Mapped);
        rows.check(
            "page",
            "plain",
            "initial",
            format!("- {}|{}", pages(&s), log.take()),
        );
        for (step, offset) in [
            ("next", 1),
            ("next at end", 1),
            ("previous", -1),
            ("previous at start", -1),
        ] {
            emit(&mut rows, &s, &log, "plain", step, offset);
        }
        let a = s.connect_change_current_page(false, logging(&log, "before", false));
        let b = s.connect_change_current_page(true, logging(&log, "after", false));
        emit(&mut rows, &s, &log, "handlers", "next", 1);
        let t = s.connect_change_current_page(true, logging(&log, "true", true));
        emit(
            &mut rows,
            &s,
            &log,
            "handlers",
            "previous with true after",
            -1,
        );
        s.disconnect(t);
        let sink = log.clone();
        let st = s.connect_change_current_page(false, move |request| {
            sink.push(format!("stop({})", request.offset));
            request.stop_emission();
            true
        });
        emit(&mut rows, &s, &log, "handlers", "next stopped", 1);
        for id in [st, a, b] {
            s.disconnect(id);
        }
        let nested = Rc::new(Cell::new(0));
        let (sink, depth) = (log.clone(), nested.clone());
        let n = s.connect_change_current_page(false, move |request| {
            sink.push(format!("nested({})", request.offset));
            depth.set(depth.get() + 1);
            if depth.get() == 1 {
                let inner = request.section.change_current_page(1).unwrap_or(false);
                sink.push(format!("inner={}", u8::from(inner)));
            }
            false
        });
        let after = s.connect_change_current_page(true, logging(&log, "after", false));
        emit(&mut rows, &s, &log, "reentrant", "nested next", -1);
        s.disconnect(n);
        s.disconnect(after);
        let slot: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
        let (sink, own) = (log.clone(), slot.clone());
        let id = s.connect_change_current_page(false, move |request| {
            sink.push(format!("self-off({})", request.offset));
            if let Some(id) = own.take() {
                request.section.disconnect(id);
            }
            false
        });
        slot.set(Some(id));
        s.connect_change_current_page(false, logging(&log, "before", false));
        emit(&mut rows, &s, &log, "reentrant", "self-off twice a", 1);
        emit(&mut rows, &s, &log, "reentrant", "self-off twice b", -1);
        drop(placed);
        let named = |rows: &mut Rows, case: &str, step: &str, got: String| {
            let want = PAGE_CRASH_ROWS
                .iter()
                .find(|(c, s, _)| *c == case && *s == step)
                .map(|(_, _, want)| *want)
                .unwrap();
            assert_eq!(rows.table.want(&format!("page|{case}|{step}")), "crash");
            rows.check_named("page", case, step, &got, want);
        };
        let s = paged_section();
        let placed = scene.place(&OwnedWidget::new(s.clone()), Phase::Mapped);
        let sink = log.clone();
        s.connect_change_current_page(false, move |request| {
            sink.push(format!("destroy({})", request.offset));
            request.section.widget().destroy();
            false
        });
        s.connect_change_current_page(false, logging(&log, "before", false));
        s.connect_change_current_page(true, logging(&log, "after", false));
        let handled = s.change_current_page(1).unwrap_or(false);
        named(
            &mut rows,
            "reentrant",
            "destroy in handler",
            format!("{}|{}", u8::from(handled), log.take()),
        );
        drop(placed);
        let s = paged_section();
        let placed = scene.place(&OwnedWidget::new(s.clone()), Phase::Mapped);
        s.connect_change_current_page(false, logging(&log, "before", false));
        s.widget().destroy();
        let handled = s.change_current_page(1).unwrap_or(false);
        named(
            &mut rows,
            "destroyed",
            "emit",
            format!("{}|{}", u8::from(handled), log.take()),
        );
        drop(placed);
        let s = paged_section();
        s.connect_change_current_page(false, logging(&log, "before", false));
        let handled = s.change_current_page(1).unwrap_or(false);
        named(
            &mut rows,
            "unrealized",
            "emit",
            format!("{} {}|{}", u8::from(handled), pages(&s), log.take()),
        );
        sweep.finish();
    });
}

struct Closing {
    w: ShortcutsWindow,
    destroyed: Rc<Cell<bool>>,
}

fn closing(scene: &Scene, phase: Phase, log: &Log) -> Closing {
    let w = shortcuts_window(scene);
    let destroyed = Rc::new(Cell::new(false));
    let flag = destroyed.clone();
    w.widget()
        .connect_changed(move |change| {
            if matches!(change, WidgetChange::Destroyed) {
                flag.set(true);
            }
        })
        .unwrap();
    place_window(scene, &w, phase);
    let sink = log.clone();
    w.widget()
        .connect_specific_event(WidgetEventKind::Delete, move |_| {
            sink.push("delete-event");
            false
        })
        .unwrap();
    let sink = log.clone();
    w.widget()
        .connect_changed(move |change| {
            if matches!(change, WidgetChange::Destroyed) {
                sink.push("destroy-signal");
            }
        })
        .unwrap();
    log.take();
    Closing { w, destroyed }
}

fn close_row(scene: &Scene, rows: &mut Rows, c: &Closing, log: &Log, case: &str, step: &str) {
    let _ = c.w.close();
    scene.settle_for(CLOSE_SETTLE);
    rows.check(
        "close",
        case,
        step,
        format!(
            "{} {}|{}",
            u8::from(c.w.widget().is_visible()),
            u8::from(c.destroyed.get()),
            log.take()
        ),
    );
}

#[test]
fn shortcuts_window_close_class_method_and_reentrant_close_handlers_follow_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("shortcuts window close");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
            let c = closing(&scene, phase, &log);
            let sink = log.clone();
            c.w.connect_close(move |_| sink.push("close"));
            let sink = log.clone();
            c.w.connect_close_after(move |_| sink.push("close-after"));
            close_row(&scene, &mut rows, &c, &log, phase.label(), "close");
            close_row(&scene, &mut rows, &c, &log, phase.label(), "close again");
            c.w.widget().destroy();
            log.take();
        }
        let c = closing(&scene, Phase::Mapped, &log);
        let (sink, depth) = (log.clone(), Rc::new(Cell::new(0)));
        c.w.connect_close(move |w| {
            sink.push("nested");
            depth.set(depth.get() + 1);
            if depth.get() == 1 {
                let _ = w.close();
            }
        });
        let sink = log.clone();
        c.w.connect_close_after(move |_| sink.push("close-after"));
        close_row(&scene, &mut rows, &c, &log, "reentrant", "nested close");
        c.w.widget().destroy();
        log.take();
        let c = closing(&scene, Phase::Unrealized, &log);
        let slot: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
        let (sink, own) = (log.clone(), slot.clone());
        let id = c.w.connect_close(move |w| {
            sink.push("self-off");
            if let Some(id) = own.take() {
                w.disconnect(id);
            }
        });
        slot.set(Some(id));
        let sink = log.clone();
        c.w.connect_close(move |_| sink.push("close"));
        close_row(&scene, &mut rows, &c, &log, "reentrant", "self-off a");
        close_row(&scene, &mut rows, &c, &log, "reentrant", "self-off b");
        c.w.widget().destroy();
        log.take();
        let c = closing(&scene, Phase::Mapped, &log);
        let sink = log.clone();
        c.w.connect_close(move |w| {
            sink.push("destroy");
            w.widget().destroy();
        });
        let sink = log.clone();
        c.w.connect_close(move |_| sink.push("close"));
        let sink = log.clone();
        c.w.connect_close_after(move |_| sink.push("close-after"));
        close_row(
            &scene,
            &mut rows,
            &c,
            &log,
            "reentrant",
            "destroy in handler",
        );
        close_row(&scene, &mut rows, &c, &log, "reentrant", "after destroy");
        sweep.finish();
    });
}
