//! Module: hex_toolkit.tests.verify_gtk.k12.dialog
//! Purpose: Check gtk_print_run_page_setup_dialog_async: the modal "Page Setup" dialog it shows,
//! the page setup handed to done for OK (with list and custom margins), Cancel, delete and no
//! initial setup, and the dialog destroyed before done runs.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/pagesetup.out (V/probes/gtk-k12/pagesetup.c). The dialog
//! opens on the runner's Xvfb with a scene window as transient parent and is answered by
//! response() at once. Its paper list reads custom papers from the runner's scratch HOME (none
//! there); no printer is listed or asked.

use crate::fixture::on_scenario_stack;
use crate::gtk_k12_support::{KEY_FIELDS, a4_page_setup, d, orientation_number};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::print_settings::{PageOrientation, PageSetup, PaperSize, PrintUnit};
use hex_toolkit::printing::print_run_page_setup_dialog_async;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/pagesetup.out");
const CUSTOM_TOP_MARGIN_MM: f64 = 5.0;

fn geo(setup: Option<&PageSetup>) -> String {
    let Some(setup) = setup else {
        return "null".to_owned();
    };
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

#[test]
fn page_setup_dialog_async_hands_done_the_setup_gtk_returns() {
    on_scenario_stack(dialog_cases);
}

fn dialog_cases() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let parent = scene.window();
    let mut sweep = Sweep::new("print_run_page_setup_dialog_async");
    let cases = [
        ("ok", true, false, ResponseId::OK),
        ("ok custom margins", true, true, ResponseId::OK),
        ("cancel", true, false, ResponseId::CANCEL),
        ("cancel without setup", false, false, ResponseId::CANCEL),
        ("ok without setup", false, false, ResponseId::OK),
        ("delete", true, false, ResponseId::DELETE_EVENT),
    ];
    for (name, with_setup, custom_margins, response) in cases {
        let setup = with_setup.then(|| {
            let mut setup = sample();
            if custom_margins {
                setup.set_top_margin(CUSTOM_TOP_MARGIN_MM, PrintUnit::Millimeters);
            }
            setup
        });
        let outcome: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let slot = outcome.clone();
        let window_slot: Rc<RefCell<Option<hex_toolkit::window::Window>>> =
            Rc::new(RefCell::new(None));
        let seen = window_slot.clone();
        let dialog =
            print_run_page_setup_dialog_async(Some(&parent), setup.as_ref(), None, move |chosen| {
                let destroyed = seen
                    .borrow()
                    .as_ref()
                    .is_some_and(|window| window.widget().is_destroyed());
                let dialogs = if destroyed { 0 } else { 1 };
                *slot.borrow_mut() = Some(format!("{}|dialogs={dialogs}", geo(chosen.as_ref())));
            })
            .unwrap();
        let window = dialog.dialog().window();
        *window_slot.borrow_mut() = Some(window.clone());
        let returned = format!(
            "dialogs={}|done={}",
            u8::from(!window.widget().is_destroyed()),
            u8::from(outcome.borrow().is_some())
        );
        sweep.check(
            name,
            "returns",
            returned,
            table.want(&format!("async_return|{name}")).to_owned(),
        );
        let title = window
            .title()
            .map(|title| title.to_string())
            .unwrap_or_default();
        let shown = format!(
            "{title}|modal={}|visible={}",
            u8::from(window.get_modal()),
            u8::from(window.widget().is_visible())
        );
        let want_dialog = table.values("dialog|title");
        sweep.check(name, "dialog", shown, want_dialog[0].to_owned());
        dialog.dialog().response(response).unwrap();
        assert!(
            scene.settle_until(|| outcome.borrow().is_some()),
            "{name}: done runs"
        );
        let got = outcome.borrow().clone().unwrap_or_default();
        sweep.check(
            name,
            "done",
            got,
            table.want(&format!("async|{name}")).to_owned(),
        );
        let after = format!(
            "done=1|dialogs={}",
            u8::from(!window.widget().is_destroyed())
        );
        sweep.check(
            name,
            "after",
            after,
            table.want(&format!("async_after|{name}")).to_owned(),
        );
    }
    parent.widget().destroy();
    sweep.finish();
}
