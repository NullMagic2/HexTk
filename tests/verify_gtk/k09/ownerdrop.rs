//! Module: hex_toolkit.tests.verify_gtk.k09.ownerdrop
//! Purpose: Prove every layout container whose owner toplevel was destroyed follows terminal
//! destroy: writes are refused, the state stays and nothing notifies.
//! Created: 2026-11-23
//! Architecture: GTK destroys a toplevel's children with it, so a container placed in the
//! owner-dropped phase is a destroyed widget; GTK's disposed objects would take the writes (the
//! probes' destroyed rows), HexTk's terminal destroy refuses them. Each row writes one policy
//! and records the value before and after with every notify name of the widget.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::kid;
use crate::sweep::{Phase, Scene, Sweep};
use hex_toolkit::alignment::{Alignment, AlignmentValue};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::expander::Expander;
use hex_toolkit::fixed::LayoutCanvas;
use hex_toolkit::flow_box::FlowBox;
use hex_toolkit::frame::{Frame, FrameShadowType};
use hex_toolkit::grid::{Grid, Table};
use hex_toolkit::handle_box::HandleBox;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::list_box::ListBox;
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::paned::Paned;
use hex_toolkit::revealer::Revealer;
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::stack::Stack;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;

/// One container: its owner handle, a reader of the written policy and the write itself.
struct Row {
    name: &'static str,
    owned: OwnedWidget,
    read: Box<dyn Fn() -> String>,
    write: Box<dyn Fn()>,
}

fn row<T: Clone + 'static>(
    name: &'static str,
    widget: T,
    owned: OwnedWidget,
    read: impl Fn(&T) -> String + 'static,
    write: impl Fn(&T) + 'static,
) -> Row {
    let (r, w) = (widget.clone(), widget);
    Row {
        name,
        owned,
        read: Box::new(move || read(&r)),
        write: Box::new(move || write(&w)),
    }
}

fn rows(log: &Log) -> Vec<Row> {
    let bx = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let grid = Grid::new();
    let paned = Paned::new(WidgetLayoutAxis::Horizontal);
    let nb = Notebook::new();
    nb.append_page(&kid("p", log), None).unwrap();
    let stack = Stack::new();
    let list = ListBox::new();
    let flow = FlowBox::new();
    let sw = ScrolledWindow::new().unwrap();
    let expander = Expander::new(Some("E")).unwrap();
    let revealer = Revealer::new();
    let frame = Frame::new(None).unwrap();
    let alignment = Alignment::new(0.5, 0.5, 1.0, 1.0).unwrap();
    let bar = HeaderBar::new().unwrap();
    let handle = HandleBox::new().unwrap();
    let table = Table::new(2, 2, false).unwrap();
    let layout = LayoutCanvas::new(None, None).unwrap();
    vec![
        row(
            "box",
            bx.clone(),
            OwnedWidget::new(bx),
            |w| w.spacing().to_string(),
            |w| {
                let _ = w.set_spacing(5);
            },
        ),
        row(
            "grid",
            grid.clone(),
            OwnedWidget::new(grid),
            |w| w.row_spacing().to_string(),
            |w| {
                let _ = w.set_row_spacing(5);
            },
        ),
        row(
            "paned",
            paned.clone(),
            OwnedWidget::new(paned),
            |w| w.position().to_string(),
            |w| {
                let _ = w.set_position(5);
            },
        ),
        row(
            "notebook",
            nb.clone(),
            OwnedWidget::new(nb),
            |w| w.show_tabs().to_string(),
            |w| {
                let _ = w.set_show_tabs(false);
            },
        ),
        row(
            "stack",
            stack.clone(),
            OwnedWidget::new(stack),
            |w| w.transition_duration().to_string(),
            |w| {
                let _ = w.set_transition_duration(5);
            },
        ),
        row(
            "list box",
            list.clone(),
            OwnedWidget::new(list),
            |w| format!("{:?}", w.selection_mode()),
            |w| {
                let _ = w.set_selection_mode(ListSelectionMode::Multiple);
            },
        ),
        row(
            "flow box",
            flow.clone(),
            OwnedWidget::new(flow),
            |w| w.homogeneous().to_string(),
            |w| {
                let _ = w.set_homogeneous(true);
            },
        ),
        row(
            "scrolled window",
            sw.clone(),
            OwnedWidget::new(sw),
            |w| format!("{:?}", w.policies()),
            |w| {
                let never = ScrolledWindowPolicies {
                    horizontal: ScrolledWindowPolicy::Never,
                    vertical: ScrolledWindowPolicy::Never,
                };
                let _ = w.set_policies(never);
            },
        ),
        row(
            "expander",
            expander.clone(),
            OwnedWidget::new(expander),
            |w| w.expanded().to_string(),
            |w| {
                let _ = w.set_expanded(true);
            },
        ),
        row(
            "revealer",
            revealer.clone(),
            OwnedWidget::new(revealer),
            |w| w.reveal_child().to_string(),
            |w| {
                let _ = w.set_reveal_child(true);
            },
        ),
        row(
            "frame",
            frame.clone(),
            OwnedWidget::new(frame),
            |w| format!("{:?}", w.shadow_type()),
            |w| {
                let _ = w.set_shadow_type(FrameShadowType::Out);
            },
        ),
        row(
            "alignment",
            alignment.clone(),
            OwnedWidget::new(alignment),
            |w| match w.get_property("xalign") {
                Ok(AlignmentValue::Fraction(v)) => format!("{v:.2}"),
                _ => "?".to_owned(),
            },
            |w| {
                let _ = w.set_property("xalign", AlignmentValue::Fraction(0.25));
            },
        ),
        row(
            "header bar",
            bar.clone(),
            OwnedWidget::new(bar),
            |w| w.has_subtitle().to_string(),
            |w| {
                let _ = w.set_has_subtitle(false);
            },
        ),
        row(
            "handle box",
            handle.clone(),
            OwnedWidget::new(handle),
            |w| format!("{:?}", w.get_shadow_type()),
            |w| {
                let _ = w.set_shadow_type(FrameShadowType::In);
            },
        ),
        row(
            "table",
            table.clone(),
            OwnedWidget::new(table),
            |w| w.get_homogeneous().to_string(),
            |w| {
                let _ = w.set_homogeneous(true);
            },
        ),
        row(
            "layout",
            layout.clone(),
            OwnedWidget::new(layout),
            |w| format!("{:?}", w.get_size()),
            |w| {
                let _ = w.set_size(300, 200);
            },
        ),
    ]
}

fn watch_all(widget: &WidgetState, log: &Log) {
    let sink = log.clone();
    widget.connect_notify(None, move |event| sink.push(event.name));
}

#[test]
fn layout_container_writes_after_the_owner_toplevel_is_destroyed_follow_terminal_destroy() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut sweep = Sweep::new("owner-dropped writes");
        let log = Log::default();
        for row in rows(&log) {
            let _placed = scene.place(&row.owned, Phase::OwnerDropped);
            let widget = row.owned.widget_state();
            sweep.check(
                row.name,
                "destroyed with the owner",
                widget.is_destroyed(),
                true,
            );
            let notes = Log::default();
            watch_all(&widget, &notes);
            let before = (row.read)();
            (row.write)();
            let got = format!("{}|{}", (row.read)(), notes.take());
            sweep.check(
                row.name,
                "owner-dropped",
                got.as_str(),
                format!("{before}|[]").as_str(),
            );
        }
        sweep.finish();
    });
}
