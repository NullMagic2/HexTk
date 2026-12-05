//! Module: hex_toolkit.tests.verify_gtk.r08.misc
//! Purpose: Sweep the GtkStatusbar text_pushed/text_popped class methods through edge pushes and
//! pops (empty text, context 0, unknown context, empty stack, unknown or non-top removals) and the
//! message area alive and destroyed, and GtkRecentAction show-numbers in the action life states
//! with its constructor edges, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/misc.out (V/probes/gtk2-r08/misc.c). The recent action uses an in-memory
//! RecentManager (no recently-used.xbel is read or written) and the k11 system MIME database.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k11_support::system_mime;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::action::{ActionEnvironment, ActionGroup};
use hex_toolkit::menu::MenuEnvironment;
use hex_toolkit::recent::{RecentAction, RecentManager};
use hex_toolkit::statusbar::{Statusbar, StatusbarClass, StatusbarError, StatusbarText};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/misc.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 4] = ["fresh", "grouped", "proxied", "dropped"];
/// Terminal destroy: GTK's disposed statusbar has dropped its message area (NULL); HexTk keeps
/// returning the (destroyed) area box.
const DESTROYED_AREA: &str = "box|[]";

fn note(event: &StatusbarText) -> String {
    format!(
        "{} {}",
        event.context_id,
        event.text.clone().unwrap_or_else(|| "null".to_owned())
    )
}

/// Logs both class methods and chains to the defaults.
struct BarClass(Log);

impl StatusbarClass for BarClass {
    fn text_pushed(
        &self,
        statusbar: &Statusbar,
        event: &StatusbarText,
    ) -> Result<(), StatusbarError> {
        self.0.push(&format!("class pushed {}", note(event)));
        statusbar.update_text(event)
    }

    fn text_popped(
        &self,
        statusbar: &Statusbar,
        event: &StatusbarText,
    ) -> Result<(), StatusbarError> {
        self.0.push(&format!("class popped {}", note(event)));
        statusbar.update_text(event)
    }
}

#[test]
fn statusbar_class_methods_follow_gtk_for_edge_pushes_and_pops() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("statusbar class methods");
        let log = Log::default();
        let b = Statusbar::with_class(Rc::new(BarClass(log.clone()))).unwrap();
        let sink = log.clone();
        b.connect_text_pushed(move |e| sink.push(&format!("text-pushed {}", note(e))));
        let sink = log.clone();
        b.connect_text_popped(move |e| sink.push(&format!("text-popped {}", note(e))));
        let c = b.get_context_id("c").unwrap();
        log.take();
        let shown = |b: &Statusbar| format!("'{}'", b.label().text());
        let mut rows = Vec::new();
        let area_type = b.get_message_area().widget().style_class().get_type_name();
        rows.push((
            "bar|message area",
            format!("{area_type} {}|{}", shown(&b), log.take()),
        ));
        let _ = b.pop(c);
        rows.push(("bar|pop empty", format!("{}|{}", shown(&b), log.take())));
        let m1 = b.push(c, "").unwrap();
        rows.push((
            "bar|push empty text",
            format!("{}|{}", shown(&b), log.take()),
        ));
        let m2 = b.push(0, "zero").unwrap();
        rows.push((
            "bar|push context 0",
            format!("{}|{}", shown(&b), log.take()),
        ));
        b.push(777, "unknown").unwrap();
        rows.push((
            "bar|push unknown context",
            format!("{}|{}", shown(&b), log.take()),
        ));
        let _ = b.remove(c, 9999);
        rows.push((
            "bar|remove unknown message",
            format!("{}|{}", shown(&b), log.take()),
        ));
        let _ = b.remove(c, m1);
        rows.push((
            "bar|remove non-top",
            format!("{}|{}", shown(&b), log.take()),
        ));
        let _ = b.remove(0, m2);
        rows.push((
            "bar|remove other context top",
            format!("{}|{}", shown(&b), log.take()),
        ));
        let _ = b.pop(777);
        rows.push(("bar|pop last", format!("{}|{}", shown(&b), log.take())));
        let _ = b.pop(777);
        rows.push(("bar|pop again", format!("{}|{}", shown(&b), log.take())));
        b.widget().destroy();
        log.take();
        let _area = b.get_message_area();
        let destroyed = format!("box|{}", log.take());
        for (key, got) in rows {
            sweep.check(key, "statusbar", got.as_str(), table.want(key));
        }
        let gtk = table.want("bar|message area destroyed");
        sweep.check(
            "bar|message area destroyed",
            gtk,
            destroyed.as_str(),
            DESTROYED_AREA,
        );
        sweep.finish();
    });
}

#[test]
fn recent_action_show_numbers_follow_gtk_in_every_life_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("recent action");
        let environment = ActionEnvironment::default();
        let menus = MenuEnvironment::default();
        let manager = RecentManager::new();
        let new = |name: &str, label: Option<&str>, stock: Option<&str>| {
            RecentAction::new_for_manager(
                &environment,
                &menus,
                &manager,
                system_mime(),
                name,
                label,
                None,
                stock,
            )
            .unwrap()
        };
        for (state, label) in STATES.iter().enumerate() {
            let log = Log::default();
            let g = ActionGroup::new(&environment, "g");
            let r = new("r", Some("R"), None);
            if state != 0 {
                g.add_action(&r.action()).unwrap();
            }
            let proxies = (state == 2).then(|| {
                (
                    r.action().create_menu_item().unwrap(),
                    r.action().create_tool_item().unwrap(),
                )
            });
            let g = (state != 3).then_some(g);
            let sink = log.clone();
            r.connect_show_numbers_changed(move |_| sink.push("n:show-numbers"));
            let mut row = |step: &str, got: String| {
                let key = format!("recent|{step} {label}");
                let got = format!("{got}|{}", log.take());
                sweep.check(&key, label, got.as_str(), table.want(&key));
            };
            row(
                "get_show_numbers",
                u8::from(r.get_show_numbers()).to_string(),
            );
            r.set_show_numbers(false);
            row(
                "set_show_numbers same",
                u8::from(r.get_show_numbers()).to_string(),
            );
            r.set_show_numbers(true);
            row(
                "set_show_numbers",
                u8::from(r.get_show_numbers()).to_string(),
            );
            let _ = r.set_property("show-numbers", true);
            row(
                "prop show-numbers same",
                r.get_property("show-numbers").unwrap_or(false).to_string(),
            );
            if let Some((mi, ti)) = &proxies {
                let kind = |w: &hex_toolkit::widget_object::OwnedWidget| {
                    w.widget_state().style_class().get_type_name()
                };
                let got = format!("{} {}|[]", kind(mi), kind(ti));
                sweep.check(
                    "recent|proxy types",
                    label,
                    got.as_str(),
                    table.want("recent|proxy types"),
                );
                mi.widget_state().destroy();
                ti.widget_state().destroy();
            }
            drop(g);
        }
        let e = new("", None, None);
        let got = format!(
            "'{}' {} {}|[]",
            e.action().get_name(),
            e.action().get_label().unwrap_or_else(|| "null".into()),
            u8::from(e.get_show_numbers())
        );
        sweep.check(
            "new empty name",
            "edge",
            got.as_str(),
            table.want("recent|new empty name"),
        );
        let s = new("s", None, Some("gtk-ok"));
        let got = format!(
            "{} {}|[]",
            s.action().get_stock_id().unwrap_or_else(|| "null".into()),
            s.action().get_label().unwrap_or_else(|| "null".into())
        );
        sweep.check(
            "new stock",
            "edge",
            got.as_str(),
            table.want("recent|new stock"),
        );
        sweep.finish();
    });
}
