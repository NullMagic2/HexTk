//! Module: hex_toolkit.tests.verify_gtk.k10.binding
//! Purpose: Sweep GtkBindingSet creation and lookup, entries, skip, remove, string definitions
//! and activation against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/binding.out (V/probes/gtk-k10/binding.c), which binds
//! keys to GtkButton's "clicked" action signal and counts clicks. The Rust twin target counts
//! "clicked" emissions and, as GTK for a signal its class lacks, handles nothing else.
//! gtk_binding_entry_add_signal_from_string returns G_TOKEN_NONE (256) on success.

use crate::fixture::on_scenario_stack;
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::accelerator::{
    AcceleratorPolicy, BindingError, BindingRegistry, BindingSignal, BindingTarget,
};
use std::cell::Cell;

const TABLE: &str = include_str!("probes/binding.out");
const CONTROL: u32 = 1 << 2;
const SHIFT: u32 = 1;
/// GLib's G_TOKEN_NONE, gtk_binding_entry_add_signal_from_string's success value.
const TOKEN_NONE: u32 = 256;

struct ButtonTwin {
    clicks: Cell<u32>,
}

impl BindingTarget for ButtonTwin {
    fn emit_binding_action(&self, signal: &BindingSignal) -> Result<bool, BindingError> {
        if signal.name == "clicked" {
            self.clicks.set(self.clicks.get() + 1);
            return Ok(true);
        }
        Ok(false)
    }

    fn binding_sets(&self) -> Vec<String> {
        vec!["k10set".to_owned()]
    }
}

#[test]
fn binding_sets_bind_skip_remove_and_activate_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("binding sets");
        let registry = BindingRegistry::new(AcceleratorPolicy::default());
        let target = ButtonTwin {
            clicks: Cell::new(0),
        };
        let mut row = |step: &str, value: String, clicks: u32| {
            let want = table.want(&format!("bind|{step}"));
            sweep.check(step, "live", format!("{value}|{clicks}").as_str(), want);
        };
        let set = registry.new_set("k10set").unwrap();
        row("new name", set.name().to_owned(), 0);
        let same = registry
            .find("k10set")
            .is_some_and(|found| found.name() == set.name());
        row("find", (if same { "same" } else { "other" }).to_owned(), 0);
        let missing = registry.find("k10nosuch").is_some();
        row(
            "find missing",
            (if missing { "found" } else { "null" }).to_owned(),
            0,
        );
        let act = |step: &str, keyval: char, modifiers: u32| {
            target.clicks.set(0);
            let handled = set
                .activate(&target, keyval as u32, modifiers)
                .unwrap_or(false);
            (
                step.to_owned(),
                u32::from(handled).to_string(),
                target.clicks.get(),
            )
        };
        let mut results = Vec::new();
        set.add_signal('a' as u32, CONTROL, "clicked", &[]);
        results.push(act("activate ctrl a", 'a', CONTROL));
        results.push(act("activate ctrl A", 'A', CONTROL));
        results.push(act("activate a", 'a', 0));
        set.add_signal('b' as u32, SHIFT, "clicked", &[]);
        set.add_signal('b' as u32, SHIFT, "clicked", &[]);
        results.push(act("activate shift b two signals", 'b', SHIFT));
        set.skip('a' as u32, CONTROL);
        results.push(act("activate skipped", 'a', CONTROL));
        set.add_signal('a' as u32, CONTROL, "clicked", &[]);
        results.push(act("activate after rebind", 'a', CONTROL));
        set.remove('a' as u32, CONTROL);
        results.push(act("activate removed", 'a', CONTROL));
        set.remove('z' as u32, 0);
        results.push(("remove missing".to_owned(), "-".to_owned(), 0));
        for (step, value, clicks) in results {
            row(&step, value, clicks);
        }
        sweep.finish();
    });
}

#[test]
fn binding_strings_unknown_signals_and_class_sets_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("binding strings and classes");
        let registry = BindingRegistry::new(AcceleratorPolicy::default());
        let target = ButtonTwin {
            clicks: Cell::new(0),
        };
        let mut row = |step: &str, value: String, clicks: u32| {
            let want = table.want(&format!("bind|{step}"));
            sweep.check(step, "live", format!("{value}|{clicks}").as_str(), want);
        };
        let set = registry.new_set("k10set").unwrap();
        let act = |step: &str, keyval: char, modifiers: u32| {
            target.clicks.set(0);
            let handled = set
                .activate(&target, keyval as u32, modifiers)
                .unwrap_or(false);
            (
                step.to_owned(),
                u32::from(handled).to_string(),
                target.clicks.get(),
            )
        };
        let mut results = Vec::new();
        let token = |result: Result<(), BindingError>| {
            result.map_or_else(|_| "error".to_owned(), |()| TOKEN_NONE.to_string())
        };
        let parsed = token(set.add_signal_from_string("bind \"<Control>e\" { \"clicked\" () }"));
        results.push(("from string bind".to_owned(), parsed, 0));
        results.push(act("activate ctrl e", 'e', CONTROL));
        let parsed = token(set.add_signal_from_string("unbind \"<Control>e\""));
        results.push(("from string unbind".to_owned(), parsed, 0));
        results.push(act("activate unbound", 'e', CONTROL));
        let parsed = token(set.add_signal_from_string("bind \"<Control>f\" { \"clicked\" ( }"));
        results.push(("from string malformed".to_owned(), parsed, 0));
        let parsed = token(set.add_signal_from_string("frobnicate \"<Control>g\""));
        results.push(("from string bad keyword".to_owned(), parsed, 0));
        set.add_signal('d' as u32, 0, "nosuchsignal", &[]);
        results.push(act("activate unknown signal", 'd', 0));
        for (step, value, clicks) in results {
            row(&step, value, clicks);
        }
        let by_class = registry.by_class("GtkButton").unwrap();
        row("by_class name", by_class.name().to_owned(), 0);
        let again = registry
            .by_class("GtkButton")
            .is_ok_and(|found| found.name() == by_class.name());
        row(
            "by_class again",
            (if again { "same" } else { "other" }).to_owned(),
            0,
        );
        sweep.finish();
    });
}
