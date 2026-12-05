//! Module: hex_toolkit.tests.verify_gtk.r07.psdialog
//! Purpose: Check gtk_print_run_page_setup_dialog, the modal synchronous runner, against GTK
//! 3.24: the dialog closed by destroy or a delete request returns a copy of the caller's setup
//! (or a new default one without it), with and without settings, independent of the caller's
//! setup changed afterwards, and no dialog stays.
//! Created: 2026-11-28
//! Architecture: probes/psdialog.out (V/probes/gtk2-r07/psdialog.c). The dialog opens on the
//! runner's Xvfb over a scene window; a task on the scene context finds it among the
//! environment's toplevels and destroys or closes it, as the probe's timeout does. No printer.

use crate::fixture::on_scenario_stack;
use crate::gtk_k12_support::{a4_page_setup, d, orientation_number};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::print_settings::{
    PageOrientation, PageSetup, PaperSize, PrintSettings, PrintUnit,
};
use hex_toolkit::printing::print_run_page_setup_dialog;
use hex_toolkit::window_group::list_toplevels;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/psdialog.out");
const KEY_FIELDS: usize = 2;
const DIALOG_TITLE: &str = "Page Setup";
/// The probe's 50 ms timeout, retried until the dialog maps (5 s in all).
const CLOSE_STEP: Duration = Duration::from_millis(50);
const CLOSE_ATTEMPTS: u32 = 100;

fn geo(setup: &PageSetup) -> String {
    let mm = PrintUnit::Millimeters;
    format!(
        "{}/{}/{}/{}/{}/{}",
        setup.get_paper_size().name(),
        orientation_number(setup.get_orientation()),
        d(setup.get_top_margin(mm)),
        d(setup.get_bottom_margin(mm)),
        d(setup.get_left_margin(mm)),
        d(setup.get_right_margin(mm))
    )
}

/// The probe's initial setup: US Letter with its default margins, landscape.
fn sample() -> PageSetup {
    let mut setup = a4_page_setup();
    setup.set_paper_size_and_default_margins(&PaperSize::new(Some("na_letter")));
    setup.set_orientation(PageOrientation::Landscape);
    setup
}

fn page_setup_dialogs(scene: &Scene) -> usize {
    list_toplevels(&scene.runtime().window_environment())
        .iter()
        .filter(|window| !window.widget().is_destroyed())
        .filter(|window| window.title().as_deref() == Some(DIALOG_TITLE))
        .count()
}

/// Schedules the probe's close_it on the scene context: every CLOSE_STEP until the running
/// dialog is mapped (bounded by CLOSE_ATTEMPTS), then destroy or close it.
fn close_soon(scene: &Scene, destroy: bool, closed: Rc<Cell<bool>>) {
    let environment = scene.runtime().window_environment();
    let events = scene
        .runtime()
        .event_runtime()
        .expect("the scene has events");
    let context = scene.runtime().context();
    scene.runtime().context().spawn_local(async move {
        for _ in 0..CLOSE_ATTEMPTS {
            context.deadline(Instant::now() + CLOSE_STEP).await;
            let running = list_toplevels(&environment).into_iter().find(|window| {
                window.title().as_deref() == Some(DIALOG_TITLE) && window.widget().get_mapped()
            });
            let Some(window) = running else {
                continue;
            };
            closed.set(true);
            if destroy {
                window.widget().destroy();
            } else {
                window
                    .close(&events)
                    .expect("the realized dialog takes a close request");
            }
            return;
        }
    });
}

#[test]
fn page_setup_dialog_run_returns_copies_like_gtk_when_closed() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("print_run_page_setup_dialog");
        let cases = [
            ("destroy", true, true, false),
            ("close", false, true, false),
            ("close without setup", false, false, false),
            ("close with settings", false, true, true),
            ("destroy without setup with settings", true, false, true),
        ];
        for (name, destroy, with_setup, with_settings) in cases {
            let parent = scene.window();
            parent.widget().show().unwrap();
            let mut setup = with_setup.then(sample);
            let settings = with_settings.then(|| {
                let mut settings = PrintSettings::new();
                settings.set_orientation(PageOrientation::Portrait);
                settings
            });
            let closed = Rc::new(Cell::new(false));
            close_soon(&scene, destroy, closed.clone());
            let chosen =
                print_run_page_setup_dialog(Some(&parent), setup.as_ref(), settings.as_ref())
                    .expect("the dialog runs");
            assert!(closed.get(), "{name}: the dialog was closed by the task");
            // A Rust value is never the caller's object: same=0 always holds.
            let got = format!(
                "{}|same=0|dialogs={}",
                geo(&chosen),
                page_setup_dialogs(&scene)
            );
            sweep.check(
                name,
                "returns",
                got.as_str(),
                table.want(&format!("sync|{name}")),
            );
            if let Some(setup) = setup.as_mut() {
                setup.set_orientation(PageOrientation::ReversePortrait);
                setup.set_top_margin(1.0, PrintUnit::Millimeters);
                let key = format!("sync|{name} caller changed");
                sweep.check(name, "independent", geo(&chosen).as_str(), table.want(&key));
            }
            parent.widget().destroy();
        }
        sweep.finish();
    });
}
