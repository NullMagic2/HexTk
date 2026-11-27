//! Module: hex_toolkit.tests.verify_gtk.k01.calls
//! Purpose: Sweep GtkWidget action, focus, measurement and geometry calls through every
//! lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A focusable base widget is placed by the Scene in each phase and each call's
//! result is rendered like the probe's row; rows are compared with probes/widget_calls.out
//! printed by V/probes/gtk-k01/widget_calls.c. Refused calls render "error"; the rows HexTk
//! answers differently on a destroyed widget are listed in DESTROYED_POLICY with the reason.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::widget::{Label, WidgetFocusDirection, WidgetState};
use hex_toolkit::widget_layout::WidgetAxisSize;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::time::Duration;

const TABLE: &str = include_str!("probes/widget_calls.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const FOR_SIZE: i32 = 10;
/// Destroyed-widget rows under HexTk's terminal-destroy policy: activation, focus, mnemonic
/// labels, coordinate and drag queries and class measurement are refused (GTK still answers).
const DESTROYED_POLICY: [(&str, &str); 12] = [
    ("activate", "error"),
    ("mnemonic_activate", "error"),
    ("child_focus", "error"),
    ("drag_check_threshold", "error"),
    ("get_preferred_height_for_width", "error"),
    ("get_preferred_width_for_height", "error"),
    ("get_preferred_height_and_baseline_for_width", "error"),
    ("get_preferred_size", "error"),
    ("get_child_requisition", "error"),
    ("get_requisition", "error"),
    ("translate_coordinates self", "error"),
    ("add_mnemonic_label", "error"),
];

fn answer<E>(result: Result<bool, E>) -> String {
    result.map_or("error".to_owned(), |value| value.to_string())
}

fn size<E>(result: Result<WidgetAxisSize, E>) -> String {
    result.map_or("error".to_owned(), |size| {
        format!("{},{}", size.minimum, size.natural)
    })
}

fn rect(rectangle: GdkRectangle) -> String {
    format!(
        "{},{} {}x{}",
        rectangle.x, rectangle.y, rectangle.width, rectangle.height
    )
}

fn rows(widget: &WidgetState) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        ("activate", answer(widget.activate())),
        ("mnemonic_activate", answer(widget.mnemonic_activate(false))),
    ];
    let _ = widget.grab_focus();
    rows.push(("grab_focus", format!("is={}", widget.is_focus())));
    let tab = widget.child_focus(WidgetFocusDirection::TabForward);
    rows.push(("child_focus", answer(tab)));
    let down = widget.keynav_failed(WidgetFocusDirection::Down);
    rows.push(("keynav_failed", answer(down)));
    let far = widget.drag_check_threshold(0, 0, 100, 0);
    rows.push(("drag_check_threshold", answer(far)));
    let height = widget.get_preferred_height_for_width(FOR_SIZE);
    rows.push(("get_preferred_height_for_width", size(height)));
    let width = widget.get_preferred_width_for_height(FOR_SIZE);
    rows.push(("get_preferred_width_for_height", size(width)));
    let baseline = widget
        .get_preferred_height_and_baseline_for_width(FOR_SIZE)
        .map_or("error".to_owned(), |(size, baselines)| {
            format!(
                "{},{},{},{}",
                size.minimum, size.natural, baselines.minimum, baselines.natural
            )
        });
    rows.push(("get_preferred_height_and_baseline_for_width", baseline));
    let preferred = widget
        .get_preferred_size()
        .map_or("error".to_owned(), |(minimum, natural)| {
            format!(
                "{},{} {},{}",
                minimum.width, minimum.height, natural.width, natural.height
            )
        });
    rows.push(("get_preferred_size", preferred));
    let requisition = |result: Result<hex_toolkit::widget_layout::Requisition, _>| {
        result.map_or("error".to_owned(), |r| format!("{},{}", r.width, r.height))
    };
    rows.push((
        "get_child_requisition",
        requisition(widget.get_child_requisition()),
    ));
    rows.push(("get_requisition", requisition(widget.get_requisition())));
    let (allocated, baseline) = widget.allocated_size();
    rows.push((
        "get_allocated_size",
        format!("{} b{baseline}", rect(allocated)),
    ));
    let area = GdkRectangle {
        x: 10,
        y: 10,
        width: 20,
        height: 20,
    };
    let hit = widget.intersect(&area).map_or("error".to_owned(), |hit| {
        hit.map_or("false".to_owned(), rect)
    });
    rows.push(("intersect", hit));
    let window = widget.get_ancestor::<Window>().ok().flatten();
    let window = if window.is_some() { "window" } else { "null" };
    rows.push(("get_ancestor", window.to_owned()));
    let moved = widget
        .translate_coordinates(widget, 3, 4)
        .map_or("error".to_owned(), |moved| {
            moved.map_or("false".to_owned(), |(x, y)| format!("{x},{y}"))
        });
    rows.push(("translate_coordinates self", moved));
    let label = Label::new("l");
    let added = widget.add_mnemonic_label(&label);
    let count = || widget.list_mnemonic_labels().len().to_string();
    let added = added.map_or("error".to_owned(), |_| count());
    rows.push(("add_mnemonic_label", added));
    widget.remove_mnemonic_label(&label);
    rows.push(("remove_mnemonic_label", count()));
    rows
}

#[test]
fn action_focus_measurement_and_geometry_calls_answer_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("widget calls");
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            widget.set_can_focus(true).unwrap();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(SETTLE);
            for (member, got) in rows(&widget) {
                let policy = DESTROYED_POLICY
                    .iter()
                    .find(|(name, _)| phase == Phase::Destroyed && *name == member);
                let want = match policy {
                    Some((_, row)) => *row,
                    None => table.want(&format!("{}|{member}", phase.label())),
                };
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
