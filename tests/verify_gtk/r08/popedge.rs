//! Module: hex_toolkit.tests.verify_gtk.r08.popedge
//! Purpose: Sweep GtkPopover getters and equal writes, relative-to guarded inputs (none, a
//! destroyed widget, moving between anchors), popdown of a popover never shown, popovers and
//! bindings from menu models and GtkPopoverMenu defaults against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/popedge.out (V/probes/gtk2-r08/popedge.c). Notifies are logged for the
//! popover's own properties, as the probe filters them; nothing is popped up.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::application::{ApplicationMenu, ApplicationMenuEntry, ApplicationMenuItem};
use hex_toolkit::popover::{Popover, PopoverConstraint, PopoverMenu, PopoverPosition};
use hex_toolkit::widget::Button;

const TABLE: &str = include_str!("probes/popedge.out");
const KEY_FIELDS: usize = 2;
const KEEP: [&str; 7] = [
    "relative-to",
    "pointing-to",
    "position",
    "modal",
    "transitions-enabled",
    "constrain-to",
    "visible-submenu",
];
/// Relative-to rows left to the ignored test below (the other job's anchoring code): GTK notifies
/// a first anchor once, keeps a destroyed unparented anchor and accepts a destroyed widget.
const ANCHOR_ROWS: [&str; 4] = [
    "set_relative_to a",
    "relative destroyed",
    "set_relative_to destroyed widget",
    "set_relative_to null",
];
/// Terminal destroy: GTK's disposed popover still builds the bound model's stack ("child"); a
/// destroyed HexTk popover refuses the binding.
const DESTROYED_BIND: &str = "null|[]";
/// Terminal destroy: GTK's disposed popover takes the modal write (modal=1); a destroyed HexTk
/// popover refuses it and keeps modal=0.
const DESTROYED_MODAL: &str = "pos=0 con=0 modal=0 trans=0 def=null rel=null|[]";

fn position_code(position: PopoverPosition) -> i32 {
    match position {
        PopoverPosition::Left => 0,
        PopoverPosition::Right => 1,
        PopoverPosition::Top => 2,
        PopoverPosition::Bottom => 3,
    }
}

fn pstate(p: &Popover) -> String {
    format!(
        "pos={} con={} modal={} trans={} def={} rel={}",
        position_code(p.get_position()),
        u8::from(p.get_constrain_to() == PopoverConstraint::Window),
        u8::from(p.get_modal()),
        u8::from(p.get_transitions_enabled()),
        if p.get_default_widget().is_some() {
            "set"
        } else {
            "null"
        },
        p.get_relative_to()
            .map_or_else(|| "null".to_owned(), |w| w.get_name().to_string())
    )
}

fn watch(p: &Popover, log: &Log) {
    let sink = log.clone();
    p.widget().connect_notify(None, move |event| {
        if KEEP.contains(&event.name) {
            sink.push(&format!("n:{}", event.name));
        }
    });
    let sink = log.clone();
    p.connect_closed(move |_| sink.push("closed"));
}

#[test]
fn popover_getters_equal_writes_and_anchors_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("popover edges");
        let log = Log::default();
        let a = Button::new("a");
        let b = Button::new("b");
        a.widget().set_name(Some("a")).unwrap();
        b.widget().set_name(Some("b")).unwrap();
        let p = Popover::new(None).unwrap();
        watch(&p, &log);
        let mut rows = Vec::new();
        let mut row = |step: &str, p: &Popover, log: &Log| {
            rows.push((step.to_owned(), format!("{}|{}", pstate(p), log.take())));
        };
        row("new null", &p, &log);
        p.set_position(PopoverPosition::Top).unwrap();
        row("set_position same", &p, &log);
        p.set_constrain_to(PopoverConstraint::Window).unwrap();
        row("set_constrain_to same", &p, &log);
        p.set_modal(true).unwrap();
        row("set_modal same", &p, &log);
        p.set_transitions_enabled(true).unwrap();
        row("set_transitions_enabled same", &p, &log);
        p.set_constrain_to(PopoverConstraint::None).unwrap();
        row("set_constrain_to none", &p, &log);
        p.set_modal(false).unwrap();
        row("set_modal false", &p, &log);
        p.set_transitions_enabled(false).unwrap();
        row("set_transitions_enabled false", &p, &log);
        p.set_position(PopoverPosition::Left).unwrap();
        row("set_position left", &p, &log);
        p.set_default_widget(None).unwrap();
        row("set_default_widget null", &p, &log);
        p.set_relative_to(None).unwrap();
        row("set_relative_to null unanchored", &p, &log);
        p.set_relative_to(Some(&a.widget())).unwrap();
        row("set_relative_to a", &p, &log);
        p.set_relative_to(Some(&a.widget())).unwrap();
        row("set_relative_to same", &p, &log);
        p.set_relative_to(Some(&b.widget())).unwrap();
        row("set_relative_to b", &p, &log);
        let _ = p.popdown();
        row("popdown never shown", &p, &log);
        b.widget().destroy();
        row("relative destroyed", &p, &log);
        let dead = Button::new("dead");
        dead.widget().destroy();
        log.take();
        let _ = p.set_relative_to(Some(&dead.widget()));
        row("set_relative_to destroyed widget", &p, &log);
        p.set_relative_to(None).unwrap();
        row("set_relative_to null", &p, &log);
        p.widget().destroy();
        log.take();
        let _ = p.set_modal(true);
        let destroyed = format!("{}|{}", pstate(&p), log.take());
        for (step, got) in rows {
            if ANCHOR_ROWS.contains(&step.as_str()) {
                continue;
            }
            sweep.check(
                &step,
                "popover",
                got.as_str(),
                table.want(&format!("pop|{step}")),
            );
        }
        let gtk = table.want("pop|set_modal destroyed");
        sweep.check(
            "set_modal destroyed",
            gtk,
            destroyed.as_str(),
            DESTROYED_MODAL,
        );
        sweep.finish();
    });
}

fn model(labels: &[&str]) -> ApplicationMenu {
    let entries = labels
        .iter()
        .map(|label| {
            ApplicationMenuEntry::Item(ApplicationMenuItem {
                label: (*label).to_owned(),
                action: None,
                submenu: None,
            })
        })
        .collect();
    ApplicationMenu::from_entries(None, entries).unwrap()
}

#[test]
fn popovers_from_models_and_popover_menus_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("popover models");
        let mut row = |key: &str, got: String| {
            let want = table.want(key);
            sweep.check(key, "model", format!("{got}|[]").as_str(), want);
        };
        let one = model(&["One"]);
        let p = Popover::new_from_model(None, &one).unwrap();
        let pages = |p: &Popover| {
            p.model_stack()
                .map_or(0, |stack| stack.snapshot().children.len())
        };
        let child = |p: &Popover| (if p.child().is_some() { "child" } else { "null" }).to_owned();
        let stack_type = p.child().map_or_else(
            || "null".to_owned(),
            |c| c.widget_state().style_class().get_type_name(),
        );
        row(
            "model|new_from_model null relative",
            format!(
                "{} {stack_type}",
                if p.get_relative_to().is_some() {
                    "set"
                } else {
                    "null"
                }
            ),
        );
        row("model|pages", pages(&p).to_string());
        let empty = model(&[]);
        let e = Popover::new_from_model(None, &empty).unwrap();
        row(
            "model|new_from_model empty",
            format!("{} {}", child(&e), pages(&e)),
        );
        p.bind_model(None, None).unwrap();
        row("model|bind_model null", child(&p));
        p.bind_model(Some(&one), Some("app")).unwrap();
        row(
            "model|bind_model again",
            format!("{} {}", child(&p), pages(&p)),
        );
        let plain = Popover::new(None).unwrap();
        plain.bind_model(None, None).unwrap();
        row("model|bind_model null on plain", child(&plain));
        p.widget().destroy();
        let _ = p.bind_model(Some(&one), None);
        let bind_destroyed = format!("{}|[]", child(&p));
        let m = PopoverMenu::new().unwrap();
        row(
            "pm|new",
            format!(
                "{} {} rel={}",
                m.visible_submenu().unwrap_or_else(|| "null".into()),
                if m.child().is_some() { "child" } else { "null" },
                if m.get_relative_to().is_some() {
                    "set"
                } else {
                    "null"
                }
            ),
        );
        let _ = m.open_submenu("nosuch");
        row(
            "pm|open_submenu missing",
            m.visible_submenu().unwrap_or_else(|| "null".into()),
        );
        let gtk = table.want("model|bind_model destroyed");
        sweep.check(
            "model|bind_model destroyed",
            gtk,
            bind_destroyed.as_str(),
            DESTROYED_BIND,
        );
        sweep.finish();
    });
}

#[test]
fn popover_relative_to_follows_gtk_for_first_and_destroyed_anchors() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("popover anchors");
        let log = Log::default();
        let p = Popover::new(None).unwrap();
        p.set_position(PopoverPosition::Left).unwrap();
        p.set_constrain_to(PopoverConstraint::None).unwrap();
        p.set_modal(false).unwrap();
        p.set_transitions_enabled(false).unwrap();
        watch(&p, &log);
        let a = Button::new("a");
        a.widget().set_name(Some("a")).unwrap();
        let b = Button::new("b");
        b.widget().set_name(Some("b")).unwrap();
        let mut check = |step: &str, p: &Popover, log: &Log| {
            let got = format!("{}|{}", pstate(p), log.take());
            sweep.check(
                step,
                "anchor",
                got.as_str(),
                table.want(&format!("pop|{step}")),
            );
        };
        p.set_relative_to(Some(&a.widget())).unwrap();
        check("set_relative_to a", &p, &log);
        p.set_relative_to(Some(&b.widget())).unwrap();
        log.take();
        b.widget().destroy();
        check("relative destroyed", &p, &log);
        let dead = Button::new("dead");
        dead.widget().destroy();
        log.take();
        let _ = p.set_relative_to(Some(&dead.widget()));
        check("set_relative_to destroyed widget", &p, &log);
        let _ = p.set_relative_to(None);
        check("set_relative_to null", &p, &log);
        sweep.finish();
    });
}
