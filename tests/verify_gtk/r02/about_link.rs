//! Module: hex_toolkit.tests.verify_gtk.r02.about_link
//! Purpose: Verify GtkAboutDialog activate-link re-entrancy (self-disconnect, destroy in a
//! handler) and its lifecycle (destroy releases every handler), against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: Every emission has a handler returning true, so the class handler, which
//! launches the URI, never runs (probes/about_link.out from V/probes/gtk2-r02/about_link.c).
//! Released handlers are counted through a guard each closure owns.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::about_dialog::{AboutDefaults, AboutDialog};
use hex_toolkit::signal::HandlerId;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/about_link.out");
const KEY_FIELDS: usize = 2;
const URI: &str = "https://example.invalid/";

/// Counts its own drops: each handler closure owns one, so a drop is a released handler.
struct Released(Rc<Cell<u32>>);

impl Drop for Released {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

fn about(scene: &Scene) -> AboutDialog {
    let environment = scene.runtime().window_environment();
    let about =
        AboutDialog::new_with_environment(AboutDefaults::default(), None, &environment).unwrap();
    let widget = about.window().widget();
    widget.show().unwrap();
    assert!(scene.settle_until(|| widget.get_mapped()));
    about
}

#[test]
fn about_activate_link_handlers_disconnect_destroy_and_release_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("about activate-link");
        let mut rows = Vec::new();

        let a = about(&scene);
        let (first, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let sink = first.clone();
        a.connect_activate_link(move |_| {
            sink.set(sink.get() + 1);
            false
        });
        let sink = second.clone();
        a.connect_activate_link(move |_| {
            sink.set(sink.get() + 1);
            true
        });
        let handled = a.activate_link(URI);
        let word = if handled { "handled" } else { "unhandled" };
        rows.push((
            "false then true",
            format!("{},{} {word}", first.get(), second.get()),
        ));
        a.window().widget().destroy();

        let a = about(&scene);
        let (first, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let (sink, slot, weak) = (first.clone(), own.clone(), a.downgrade());
        let id = a.connect_activate_link(move |_| {
            sink.set(sink.get() + 1);
            if let (Some(id), Some(about)) = (slot.get(), weak.upgrade()) {
                about.disconnect_activate_link(id);
            }
            true
        });
        own.set(Some(id));
        let sink = second.clone();
        a.connect_activate_link(move |_| {
            sink.set(sink.get() + 1);
            true
        });
        a.activate_link(URI);
        rows.push((
            "self-off first",
            format!("{},{}", first.get(), second.get()),
        ));
        a.activate_link(URI);
        rows.push((
            "self-off second",
            format!("{},{}", first.get(), second.get()),
        ));
        a.window().widget().destroy();

        let a = about(&scene);
        let (first, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let released = Rc::new(Cell::new(0));
        let (sink, guard, weak) = (first.clone(), Released(released.clone()), a.downgrade());
        a.connect_activate_link(move |_| {
            let _ = &guard;
            sink.set(sink.get() + 1);
            if let Some(about) = weak.upgrade() {
                about.window().widget().destroy();
            }
            true
        });
        let (sink, guard) = (second.clone(), Released(released.clone()));
        a.connect_activate_link(move |_| {
            let _ = &guard;
            sink.set(sink.get() + 1);
            true
        });
        let handled = a.activate_link(URI);
        let word = if handled { "handled" } else { "unhandled" };
        rows.push((
            "destroy in handler",
            format!(
                "{},{} {word} released {}",
                first.get(),
                second.get(),
                released.get()
            ),
        ));

        let c = about(&scene);
        let released = Rc::new(Cell::new(0));
        let guard = Released(released.clone());
        c.connect_activate_link(move |_| {
            let _ = &guard;
            true
        });
        c.window().widget().destroy();
        rows.push(("destroy releases", released.get().to_string()));

        for (step, got) in rows {
            sweep.check(
                step,
                "about",
                got.as_str(),
                table.want(&format!("about|{step}")),
            );
        }
        sweep.finish();
    });
}
