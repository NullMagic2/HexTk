//! Module: hex_toolkit.tests.verify_gtk.r04.misc
//! Purpose: Check GtkOverlay get-child-position (handlers before the class default, the first
//! TRUE wins, no emission for a hidden child, outside a mapped overlay or after destroy), the
//! GtkSizeGroup members and modes through their widgets' lifecycle, GtkExpander
//! new_with_mnemonic edges and the GtkPaned keybinding class handlers on a mapped paned, against
//! GTK 3.24.
//! Created: 2026-11-27
//! Architecture: Rows come from probes/misc.out (V/probes/gtk2-r04/misc.c), keyed state|member;
//! each runs on fresh widgets placed in the state. Overlay children report their allocated size
//! only (GTK allocates them inside child windows); "-" marks placeholder allocations.

use crate::fixture::on_scenario_stack;
use crate::gtk_r04_support::{KEY_FIELDS, Steps, destroyed_or};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::expander::Expander;
use hex_toolkit::overlay::Overlay;
use hex_toolkit::paned::Paned;
use hex_toolkit::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::widget::{Label, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/misc.out");
const SETTLE: Duration = Duration::from_millis(50);
const RELAYOUT: Duration = Duration::from_millis(80);
const OVERLAY_SIDE: i32 = 20;
const VOID_SYMBOL: u32 = 0x00ff_ffff;
const PANED_POSITION: i32 = 40;
/// Terminal destroy: re-adding a destroyed widget to a size group is refused (GTK adds it).
const DESTROYED_ROWS: [(&str, &str); 1] = [(
    "sg.lifecycle",
    "start:1/-/- both:-[mode] both-again:[] none:-[mode] ignore:0 ignore-set:1[ignore-hidden] \
     ignore-again:[] horizontal:- member-destroyed:-/- removed:- group-dropped:- []",
)];

type Log = Rc<RefCell<Vec<String>>>;

fn kid(name: &str, width: i32, height: i32) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    if width > 0 {
        widget.set_size_request(width, height).unwrap();
    }
    widget.show().unwrap();
    OwnedWidget::new(widget)
}

fn push_once(log: &Log, entry: &str) {
    if !log.borrow().iter().any(|e| e == entry) {
        log.borrow_mut().push(entry.to_owned());
    }
}

fn step(steps: &mut Steps, log: &Log, value: impl std::fmt::Display) {
    let entries = std::mem::take(&mut *log.borrow_mut()).join(",");
    steps.add(format!("{value}[{entries}]"));
}

fn overlay_dispatch(scene: &Scene, phase: Phase) -> String {
    let overlay = Overlay::new();
    let main = kid("m", 0, 0);
    let child = kid("o", OVERLAY_SIDE, OVERLAY_SIDE);
    let state = child.widget_state();
    state
        .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End)
        .unwrap();
    state
        .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::End)
        .unwrap();
    overlay.add(&main).unwrap();
    overlay.add_overlay(&child).unwrap();
    let placed = scene.place(&OwnedWidget::new(overlay.clone()), phase);
    scene.settle_for(SETTLE);
    let log: Log = Rc::default();
    let mut steps = Steps::new(None);
    let size = || {
        if phase != Phase::Mapped {
            return "-".to_owned();
        }
        let a = state.allocation();
        format!("{}x{}", a.width, a.height)
    };
    let relayout = || {
        let _ = overlay.widget().queue_resize();
        scene.settle_for(RELAYOUT);
    };
    relayout();
    step(&mut steps, &log, format!("default:{}", size()));
    let sink = log.clone();
    overlay.connect_get_child_position(move |query| {
        let name = query.object.upgrade().map_or("null".to_owned(), |o| {
            o.widget_state().get_name().to_string()
        });
        push_once(&sink, &format!("h1({name})"));
        Ok(None)
    });
    relayout();
    step(&mut steps, &log, format!("false:{}", size()));
    let sink = log.clone();
    overlay.connect_get_child_position(move |query| {
        push_once(&sink, "h2");
        let mut chosen = query.bounds;
        chosen = hex_toolkit::geometry::PixelRect::new(5, 6, 7, 8).unwrap_or(chosen);
        Ok(Some(chosen))
    });
    let sink = log.clone();
    overlay.connect_get_child_position(move |_| {
        push_once(&sink, "h3");
        Ok(None)
    });
    relayout();
    step(&mut steps, &log, format!("true:{}", size()));
    let _ = state.hide();
    relayout();
    step(&mut steps, &log, "hidden-child");
    drop(placed);
    steps.finish()
}

fn size_group(scene: &Scene, phase: Phase) -> String {
    let registry = SizeGroupRegistry::new();
    let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let notes: Log = Rc::default();
    let sink = notes.clone();
    let _ = group
        .connect_property_notified(move |n| sink.borrow_mut().push(n.property.name().to_owned()));
    let take = |notes: &Log| format!("[{}]", std::mem::take(&mut *notes.borrow_mut()).join(","));
    let hbox = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let (s1, s2) = (kid("s1", 30, 10), kid("s2", 50, 20));
    hbox.pack_start(s1.clone(), false, false, 0).unwrap();
    hbox.pack_start(s2.clone(), false, false, 0).unwrap();
    let _ = group.add_widget(&s1.widget_state());
    let _ = group.add_widget(&s2.widget_state());
    let placed = scene.place(&OwnedWidget::new(hbox), phase);
    scene.settle_for(SETTLE);
    let members = |group: &SizeGroup| {
        let names: Vec<String> = group
            .get_widgets()
            .unwrap_or_default()
            .iter()
            .map(|w| w.get_name().to_string())
            .collect();
        if names.is_empty() {
            "-".to_owned()
        } else {
            names.join(",")
        }
    };
    let widths = || {
        if phase != Phase::Mapped {
            return "-".to_owned();
        }
        scene.settle_for(SETTLE);
        let a = s1.widget_state().allocation();
        let b = s2.widget_state().allocation();
        let second = if s2.widget_state().is_destroyed() {
            -1
        } else {
            b.width
        };
        format!("{}/{second}", a.width)
    };
    let mode = |group: &SizeGroup| match group.mode() {
        Ok(SizeGroupMode::None) => 0,
        Ok(SizeGroupMode::Horizontal) => 1,
        Ok(SizeGroupMode::Vertical) => 2,
        Ok(SizeGroupMode::Both) => 3,
        Err(_) => -1,
    };
    let bit = |value: bool| u8::from(value);
    let mut out = vec![format!(
        "start:{}/{}/{}",
        mode(&group),
        members(&group),
        widths()
    )];
    let _ = group.set_mode(SizeGroupMode::Both);
    out.push(format!("both:{}{}", widths(), take(&notes)));
    let _ = group.set_mode(SizeGroupMode::Both);
    out.push(format!("both-again:{}", take(&notes)));
    let _ = group.set_mode(SizeGroupMode::None);
    out.push(format!("none:{}{}", widths(), take(&notes)));
    out.push(format!(
        "ignore:{}",
        bit(group.ignore_hidden().unwrap_or(false))
    ));
    let _ = group.set_ignore_hidden(true);
    out.push(format!(
        "ignore-set:{}{}",
        bit(group.ignore_hidden().unwrap_or(false)),
        take(&notes)
    ));
    let _ = group.set_ignore_hidden(true);
    out.push(format!("ignore-again:{}", take(&notes)));
    let _ = group.set_mode(SizeGroupMode::Horizontal);
    take(&notes);
    out.push(format!("horizontal:{}", widths()));
    s2.widget_state().destroy();
    out.push(format!("member-destroyed:{}/{}", members(&group), widths()));
    let ids = group.members().unwrap_or_default();
    let s1_id = ids.iter().copied().find(|id| {
        registry
            .widget(*id)
            .is_ok_and(|w| w.get_name().to_string() == "s1")
    });
    if let Some(id) = s1_id {
        let _ = group.remove_widget(id);
    }
    out.push(format!("removed:{}", members(&group)));
    let _ = group.add_widget(&s1.widget_state());
    let weak = group.downgrade();
    drop(group);
    let after = weak
        .upgrade()
        .map_or("-".to_owned(), |group| members(&group));
    out.push(format!("group-dropped:{after}"));
    drop(placed);
    out.push("[]".to_owned());
    out.join(" ")
}

fn mnemonic(scene: &Scene, phase: Phase) -> String {
    let mut out = Vec::new();
    for label in [
        Some("_Hello"),
        Some(""),
        Some("__x"),
        Some("No mnemonic"),
        None,
    ] {
        let expander = Expander::new_with_mnemonic(label).unwrap();
        let widget = expander.label_widget();
        let key = widget
            .as_ref()
            .and_then(|w| w.downcast_ref::<Label>().map(Label::mnemonic_keyval))
            .unwrap_or(VOID_SYMBOL);
        let placed = scene.place(&OwnedWidget::new(expander.clone()), phase);
        scene.settle_for(Duration::from_millis(20));
        let key = match key {
            0 | VOID_SYMBOL => "none".to_owned(),
            key => char::from_u32(key).map_or("none".to_owned(), |c| c.to_string()),
        };
        out.push(format!(
            "{}:{}/{}/{}/{key}",
            label.unwrap_or("null"),
            expander.label().unwrap_or_else(|| "null".to_owned()),
            u8::from(expander.use_underline()),
            if widget.is_some() { "widget" } else { "null" }
        ));
        drop(placed);
    }
    out.push("[]".to_owned());
    out.join(" ")
}

fn paned_signals(scene: &Scene, phase: Phase) -> String {
    let paned = Paned::new(WidgetLayoutAxis::Horizontal);
    paned.pack_first(kid("c1", 0, 0), true, true).unwrap();
    paned.pack_second(kid("c2", 0, 0), true, true).unwrap();
    let placed = scene.place(&OwnedWidget::new(paned.clone()), phase);
    scene.settle_for(Duration::from_millis(30));
    let _ = paned.set_position(PANED_POSITION);
    scene.settle_for(Duration::from_millis(30));
    let bit = |value: Result<bool, _>| u8::from(value.unwrap_or(false));
    let mut out = Vec::new();
    for (name, result) in [
        ("accept-position", paned.accept_position()),
        ("cancel-position", paned.cancel_position()),
        ("toggle-handle-focus", paned.toggle_handle_focus()),
    ] {
        let value = bit(result);
        out.push(format!("{name}:{value}/{}", paned.position()));
    }
    for reversed in [false, true] {
        let flag = u8::from(reversed);
        out.push(format!(
            "cycle-handle-focus({flag}):{}",
            bit(paned.cycle_handle_focus(reversed))
        ));
        out.push(format!(
            "cycle-child-focus({flag}):{}",
            bit(paned.cycle_child_focus(reversed))
        ));
    }
    drop(placed);
    out.push("[]".to_owned());
    out.join(" ")
}

type Member = fn(&Scene, Phase) -> String;

fn sweep(title: &'static str, name: &'static str, member: Member, phases: &'static [Phase]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in phases {
            let got = member(&scene, *phase);
            let gtk = table.want(&format!("{}|{name}", phase.label()));
            let want = match *phase {
                Phase::Destroyed => destroyed_or(&DESTROYED_ROWS, name, gtk),
                _ => gtk,
            };
            sweep.check(name, phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn overlay_get_child_position_runs_handlers_before_the_default_like_gtk() {
    sweep(
        "overlay get-child-position",
        "ov.dispatch",
        overlay_dispatch,
        &Phase::ALL,
    );
}

#[test]
fn size_group_members_and_modes_follow_widget_lifecycle_like_gtk() {
    sweep(
        "size group lifecycle",
        "sg.lifecycle",
        size_group,
        &Phase::ALL,
    );
}

#[test]
fn expander_new_with_mnemonic_takes_edge_labels_like_gtk() {
    sweep("expander mnemonic", "ex.mnemonic", mnemonic, &Phase::ALL);
}

#[test]
fn paned_keybinding_class_handlers_answer_without_handle_focus_like_gtk() {
    sweep(
        "paned keybinding signals",
        "pn.signals",
        paned_signals,
        &[Phase::Mapped, Phase::Hidden],
    );
}
