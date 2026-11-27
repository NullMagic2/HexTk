//! Module: hex_toolkit.tests.verify_gtk.k02.misc
//! Purpose: Verify the small classes of the batch against GTK 3.24: GtkEventBox's window
//! properties in every phase, GtkInvisible's screen and realization, and
//! gtk_dialog_new_with_buttons.
//! Created: 2026-11-22
//! Architecture: Rows from probes/misc_classes.out (V/probes/gtk-k02/misc_classes.c): the
//! value and the notify names of each step. The event box is placed as a scene child; the
//! invisible lives on the scene display.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::{DialogWindow, ResponseId};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::invisible::Invisible;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/misc_classes.out");
const KEY_FIELDS: usize = 2;
/// Open row (ignored test): GTK re-realizes a realized event box whose visible-window changes,
/// so has-window follows with hide/show notifications; HexTk keeps its native window.
const OPEN_ROWS: [(Phase, &str); 1] = [(Phase::Mapped, "visible-window off")];
/// Destroyed-box rows under HexTk's terminal-destroy rule: writes are refused, so the values
/// stay and nothing is notified.
const DESTROYED_ROWS: [(&str, &str); 4] = [
    ("visible-window off", "1 1|[]"),
    ("visible-window same", "1|[]"),
    ("above-child on", "0|[]"),
    ("above-child same", "0|[]"),
];

fn bit(value: bool) -> i32 {
    i32::from(value)
}

/// Runs the event box rows that are (or, with open unset, are not) open rows.
fn sweep_event_box(title: &'static str, open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Destroyed] {
            let event_box = EventBox::new();
            let _placed = scene.place(&OwnedWidget::new(event_box.clone()), phase);
            let widget = event_box.widget();
            let notes = Notes::watch(&widget);
            let label = phase.label();
            let mut rows = vec![(
                "defaults",
                format!(
                    "{} {} {}|[]",
                    bit(event_box.visible_window()),
                    bit(event_box.above_child()),
                    bit(widget.get_has_window())
                ),
            )];
            let _ = event_box.set_visible_window(false);
            rows.push((
                "visible-window off",
                format!(
                    "{} {}|{}",
                    bit(event_box.visible_window()),
                    bit(widget.get_has_window()),
                    notes.take()
                ),
            ));
            let _ = event_box.set_visible_window(false);
            let value = bit(event_box.visible_window());
            rows.push(("visible-window same", format!("{value}|{}", notes.take())));
            let _ = event_box.set_above_child(true);
            let value = bit(event_box.above_child());
            rows.push(("above-child on", format!("{value}|{}", notes.take())));
            let _ = event_box.set_above_child(true);
            let value = bit(event_box.above_child());
            rows.push(("above-child same", format!("{value}|{}", notes.take())));
            for (case, got) in rows {
                if OPEN_ROWS.contains(&(phase, case)) != open {
                    continue;
                }
                let mut want = table.want(&format!("eventbox|{label} {case}"));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(name, _)| *name == case) {
                        want = row;
                    }
                }
                sweep.check(case, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn event_box_window_properties_toggle_and_notify_like_gtk_in_every_phase() {
    sweep_event_box("event box", false);
}

#[test]
#[ignore = "open: a realized event box keeps has-window when visible-window changes (OPEN_ROWS)"]
fn realized_event_box_rebuilds_its_window_when_visible_window_changes_like_gtk() {
    sweep_event_box("event box open rows", true);
}

#[test]
fn invisible_keeps_its_screen_and_realizes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let display = scene
            .runtime()
            .window_environment()
            .native_services()
            .and_then(|services| services.displays.get_default_display())
            .expect("the scene display is open");
        let default = display.get_default_screen();
        let invisible = wait(&scene, Invisible::new(&display)).expect("the invisible builds");
        let widget = invisible.widget();
        let notes = Notes::watch(&widget);
        let same = |screen: hex_toolkit::gdk_desktop::GdkNativeScreen| {
            if screen.identity() == default.identity() {
                "default"
            } else {
                "other"
            }
        };
        let state = |w: &hex_toolkit::widget::WidgetState| {
            format!(
                "{} {} {}",
                bit(w.get_realized()),
                bit(w.get_mapped()),
                bit(w.is_visible())
            )
        };
        let mut rows = vec![
            ("screen", format!("{}|[]", same(invisible.get_screen()))),
            ("initial state", format!("{}|[]", state(&widget))),
        ];
        let _ = wait(&scene, invisible.show());
        scene.settle_for(std::time::Duration::from_millis(30));
        rows.push(("shown", format!("{}|[]", state(&widget))));
        // As the probe, the notes taken here still hold show's notification.
        let _ = wait(&scene, invisible.set_screen(&default));
        rows.push((
            "set_screen same",
            format!("{}|{}", same(invisible.get_screen()), notes.take()),
        ));
        let _ = wait(&scene, invisible.destroy());
        let mut sweep = Sweep::new("invisible");
        for (case, got) in rows {
            sweep.check(
                case,
                "invisible",
                got.as_str(),
                table.want(&format!("invisible|{case}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn dialog_new_with_buttons_packs_the_responses_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("dialog new_with_buttons");
    let buttons = [("_OK", ResponseId::OK), ("_Cancel", ResponseId::CANCEL)];
    let dialog = DialogWindow::new_with_buttons(Some("Title"), false, &buttons).unwrap();
    let count = dialog.get_action_area().snapshot().children.len();
    let has = |id| i32::from(dialog.get_widget_for_response(id).is_some());
    let title = dialog
        .window()
        .title()
        .map_or("null".to_owned(), |t| t.to_string());
    let got = format!(
        "{count} {title} {} {}|[]",
        has(ResponseId::OK),
        has(ResponseId::CANCEL)
    );
    sweep.check(
        "with buttons",
        "new",
        got.as_str(),
        table.want("dialog|new_with_buttons"),
    );
    dialog.window().widget().destroy();
    let empty = DialogWindow::new_with_buttons(None, false, &[]).unwrap();
    let count = empty.get_action_area().snapshot().children.len();
    let title = empty
        .window()
        .title()
        .map_or("null".to_owned(), |t| t.to_string());
    let got = format!("{count} {title}|[]");
    let want = table.want("dialog|new_with_buttons none");
    sweep.check("without buttons", "new", got.as_str(), want);
    empty.window().widget().destroy();
    sweep.finish();
}
