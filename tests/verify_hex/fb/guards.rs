//! Module: hex_toolkit.tests.verify_hex.fb.guards
//! Purpose: Verify guarded widget captures: HeaderBar plans and layouts, Fixed and LevelBar
//! geometry, Notebook reports, Expander allocations, EventBox measurement, scrollbar frames,
//! scroll contexts and observations, LinkButton open completion and reported show_all.
//! Created: 2026-12-02
//! Architecture: Each scenario captures from a live widget, changes the widget, a child or an
//! ancestor (sometimes back again) and checks that the capture refuses while committed effects
//! stay; untouched captures keep working.

use crate::hex_h07_support::{leaf, owned, pixels, rect};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::event_box::{EventBox, EventBoxError};
use hex_toolkit::expander::{
    Expander, ExpanderArrowMetrics, ExpanderError, ExpanderMeasureQuery, ExpanderRequest,
    ExpanderSlot,
};
use hex_toolkit::fixed::{Fixed, FixedError, FixedGeometryQuery};
use hex_toolkit::header_bar::{
    HeaderBar, HeaderBarDecorationContext, HeaderBarError, HeaderBarExpand, HeaderBarMeasureQuery,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::level_bar::{LevelBar, LevelBarError, LevelBarLayoutMetrics};
use hex_toolkit::link_button::{LinkButton, LinkButtonError};
use hex_toolkit::notebook::{Notebook, NotebookError, NotebookMeasureQuery, NotebookSlot};
use hex_toolkit::scrollbar::{
    Scrollbar, ScrollbarError, ScrollbarInputAdapter, ScrollbarLayoutInput, ScrollbarLayoutMetrics,
    ScrollbarTroughAction,
};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::viewport::{Viewport, ViewportError, ViewportObservationFault};
use hex_toolkit::widget::{Button, Label, WidgetError};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis};
use hex_toolkit::widget_object::{
    MAX_SHOW_ALL_DEPTH, OwnedWidget, WidgetAncestryError, WidgetShowAllOutcome,
};
use std::cell::Cell;

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;

fn size(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn context() -> HeaderBarDecorationContext {
    HeaderBarDecorationContext {
        is_toplevel: true,
        sovereign: true,
        resizable: true,
        deletable: true,
        maximized: false,
        window_icon_available: true,
        application_menu_available: true,
        shell_shows_application_menu: false,
    }
}

fn bar_provider(query: &HeaderBarMeasureQuery) -> Result<RequestedSize, HeaderBarError> {
    Ok(match query.axis {
        WidgetLayoutAxis::Horizontal => size(20, 20),
        WidgetLayoutAxis::Vertical => size(10, 10),
    })
}

fn in_column(widget: OwnedWidget) -> WidgetBox {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column.widget().show().unwrap();
    column.pack_start(widget, false, false, 0).unwrap();
    column
}

#[test]
fn decoration_plans_refuse_stale_foreign_or_moved_bars_before_any_window_request() {
    let bar = HeaderBar::new().unwrap();
    bar.widget().show().unwrap();
    bar.set_show_close_button(true);
    bar.set_decoration_layout(Some(":close"));
    bar.set_decoration_layout_set(true);
    let requests = std::rc::Rc::new(Cell::new(0));
    let sink = requests.clone();
    bar.connect_window_request(move |_| sink.set(sink.get() + 1));
    let plan = bar.capture_decorations(context(), None);
    bar.request_decoration_action(&plan, 0).unwrap();
    assert_eq!(
        requests.get(),
        1,
        "a current plan emits its historical request"
    );
    let other = HeaderBar::new().unwrap();
    assert!(matches!(
        other.request_decoration_action(&plan, 0),
        Err(HeaderBarError::ForeignCapture)
    ));
    bar.set_spacing(9).unwrap();
    assert!(matches!(
        bar.request_decoration_action(&plan, 0),
        Err(HeaderBarError::StaleCapture)
    ));
    let plan = bar.capture_decorations(context(), None);
    let revision = bar.revision();
    bar.set_spacing(1).unwrap();
    bar.set_spacing(9).unwrap();
    assert!(bar.revision() > revision);
    assert!(
        matches!(
            bar.request_decoration_action(&plan, 0),
            Err(HeaderBarError::StaleCapture)
        ),
        "a reverted change still refuses"
    );
    let owned_bar = OwnedWidget::new(bar.clone());
    let column = in_column(owned_bar.clone());
    let plan = bar.capture_decorations(context(), None);
    assert!(matches!(
        bar.request_decoration_action(&plan, 5),
        Err(HeaderBarError::MissingDecoration)
    ));
    let other_column = WidgetBox::new(BoxOrientation::Vertical, 0);
    drop(column);
    other_column.pack_start(owned_bar, false, false, 0).unwrap();
    assert!(matches!(
        bar.request_decoration_action(&plan, 0),
        Err(HeaderBarError::StaleCapture)
    ));
    assert_eq!(
        requests.get(),
        1,
        "no refused plan reached the window request"
    );
    let plan = bar.capture_decorations(context(), None);
    bar.widget().destroy();
    assert!(bar.request_decoration_action(&plan, 0).is_err());
}

#[test]
fn header_bar_layouts_watch_bodies_and_builtin_label_presentation_and_exclusion() {
    let bar = HeaderBar::new().unwrap();
    bar.widget().show().unwrap();
    bar.set_title(Some("title")).unwrap();
    let side = Button::new("a");
    side.widget().show().unwrap();
    let id = bar.pack_start(&OwnedWidget::new(side.clone())).unwrap();
    let center = bar.snapshot().builtin_title.as_ref().unwrap().display.id;
    let expansion = [
        HeaderBarExpand {
            id,
            horizontal: false,
        },
        HeaderBarExpand {
            id: center,
            horizontal: false,
        },
    ];
    let capture = bar.capture_layout();
    assert!(capture.check_current(&bar).is_ok());
    let geometry = capture
        .allocate_current(&bar, pixels(0, 0, 200, 30), &expansion, bar_provider)
        .unwrap();
    assert_eq!(geometry.children.len(), 1);
    let title_box = bar
        .snapshot()
        .builtin_title
        .as_ref()
        .unwrap()
        .display
        .object
        .clone();
    let labels: Vec<Label> = title_box
        .children()
        .unwrap()
        .iter()
        .filter_map(|child| child.downcast_ref::<Label>().cloned())
        .collect();
    assert!(
        !labels.is_empty(),
        "the builtin title box exposes its labels"
    );
    let changing = labels[0].clone();
    let once = Cell::new(true);
    let refused = capture.allocate_current(&bar, pixels(0, 0, 200, 30), &expansion, |query| {
        if once.replace(false) {
            changing
                .set_ellipsize(hex_toolkit::text_layout::TextEllipsizeMode::Middle)
                .unwrap();
            changing
                .set_ellipsize(hex_toolkit::text_layout::TextEllipsizeMode::End)
                .unwrap();
        }
        bar_provider(query)
    });
    assert!(matches!(refused, Err(HeaderBarError::StaleCapture)));
    let capture = bar.capture_layout();
    labels[0].widget().set_no_show_all(true).unwrap();
    assert!(
        matches!(
            capture.check_current(&bar),
            Err(HeaderBarError::StaleCapture)
        ),
        "recursive-show exclusion of a builtin label invalidates the layout"
    );
    let capture = bar.capture_layout();
    side.widget().hide().unwrap();
    side.widget().show().unwrap();
    assert!(matches!(
        capture.measure_current(&bar, H, None, bar_provider),
        Err(HeaderBarError::StaleCapture)
    ));
    let other = HeaderBar::new().unwrap();
    let capture = bar.capture_layout();
    assert!(matches!(
        capture.check_current(&other),
        Err(HeaderBarError::ForeignCapture)
    ));
    assert!(
        capture.measure(H, None, bar_provider).is_ok(),
        "the plain capture still measures its snapshot"
    );
    bar.widget().destroy();
    assert!(capture.check_current(&bar).is_err());
}

#[test]
fn fixed_geometry_caches_child_queries_and_rejects_changes_made_while_measuring() {
    let fixed = Fixed::new();
    fixed.widget().show().unwrap();
    fixed.set_border_width(2).unwrap();
    let a = leaf("a", 1, 1);
    let b = leaf("b", 1, 1);
    let hidden = leaf("hidden", 1, 1);
    hidden.hide().unwrap();
    let id_a = fixed.put(&owned(&a), 10, 5).unwrap();
    let id_b = fixed.put(&owned(&b), -3, 40).unwrap();
    fixed.put(&owned(&hidden), 0, 0).unwrap();
    let calls = Cell::new(0);
    let capture = fixed
        .capture_geometry(|query: &FixedGeometryQuery| {
            calls.set(calls.get() + 1);
            Ok(if query.id == id_a { (30, 20) } else { (7, 8) })
        })
        .unwrap();
    let geometry = capture.current(&fixed.widget()).unwrap();
    assert_eq!(
        geometry.children.len(),
        2,
        "hidden children take no geometry"
    );
    assert_eq!(
        (
            geometry.children[0].rectangle.x,
            geometry.children[0].rectangle.y
        ),
        (12, 7),
        "border plus literal position"
    );
    assert_eq!(geometry.children[1].id, id_b);
    assert_eq!(
        geometry.children[1].rectangle.x, -1,
        "signed positions stay literal"
    );
    assert_eq!((calls.get(), geometry.provider_calls), (2, 2));
    assert_eq!(capture.revision(), Some(fixed.revision()));
    let weak = fixed.downgrade();
    let refused = fixed.capture_geometry(|_| {
        if let Some(fixed) = weak.upgrade() {
            fixed.move_child(id_a, 11, 5).unwrap();
            fixed.move_child(id_a, 10, 5).unwrap();
        }
        Ok((1, 1))
    });
    assert!(matches!(
        refused,
        Err(FixedError::Stale(WidgetAncestryError::Stale))
    ));
    assert_eq!(
        fixed.child_position(id_a).unwrap(),
        (10, 5),
        "the move committed"
    );
    assert_eq!(
        capture.check(&fixed.widget()),
        Err(WidgetAncestryError::Stale),
        "the earlier capture is stale too"
    );
    assert!(matches!(
        fixed.capture_geometry(|_| Ok((-1, 1))),
        Err(FixedError::InvalidRequest)
    ));
    let capture = fixed.capture_geometry(|_| Ok((1, 1))).unwrap();
    let column = in_column(OwnedWidget::new(fixed.clone()));
    assert_eq!(
        capture.check(&fixed.widget()),
        Err(WidgetAncestryError::Reparented)
    );
    assert_eq!(
        capture.value().children.len(),
        2,
        "the owned geometry stays"
    );
    drop(column);
    fixed.widget().destroy();
    assert!(fixed.capture_geometry(|_| Ok((1, 1))).is_err());
}

#[test]
fn level_bar_geometry_hands_off_primitives_only_while_current() {
    let bar = LevelBar::new();
    bar.widget().show().unwrap();
    bar.set_value(0.5).unwrap();
    let metrics = LevelBarLayoutMetrics::unstyled(&bar);
    let capture = bar
        .capture_geometry(pixels(0, 0, 100, 10), &metrics)
        .unwrap();
    let primitives = bar
        .current_primitives(&capture, FlattenOptions::default())
        .unwrap();
    assert_eq!(primitives.len(), capture.value().blocks.len());
    assert!(primitives.iter().any(|primitive| primitive.filled));
    let revision = bar.revision();
    bar.set_value(0.25).unwrap();
    bar.set_value(0.5).unwrap();
    assert_eq!(bar.revision(), revision + 2);
    assert!(matches!(
        bar.current_primitives(&capture, FlattenOptions::default()),
        Err(LevelBarError::Stale(WidgetAncestryError::Stale))
    ));
    assert!(
        capture
            .value()
            .primitives(FlattenOptions::default())
            .is_ok(),
        "the immutable geometry still paints on request"
    );
    let other = LevelBar::new();
    let fresh = bar
        .capture_geometry(pixels(0, 0, 100, 10), &metrics)
        .unwrap();
    assert!(matches!(
        other.current_primitives(&fresh, FlattenOptions::default()),
        Err(LevelBarError::Stale(WidgetAncestryError::Foreign))
    ));
    let _column = in_column(OwnedWidget::new(bar.clone()));
    assert!(matches!(
        bar.current_primitives(&fresh, FlattenOptions::default()),
        Err(LevelBarError::Stale(WidgetAncestryError::Reparented))
    ));
    let last = bar
        .capture_geometry(pixels(0, 0, 100, 10), &metrics)
        .unwrap();
    bar.widget().destroy();
    assert!(matches!(
        bar.current_primitives(&last, FlattenOptions::default()),
        Err(LevelBarError::Stale(WidgetAncestryError::Expired))
    ));
}

fn notebook_provider(query: &NotebookMeasureQuery) -> Result<RequestedSize, NotebookError> {
    Ok(match (query.slot, query.axis) {
        (NotebookSlot::Content, WidgetLayoutAxis::Horizontal) => size(100, 100),
        (NotebookSlot::Content, WidgetLayoutAxis::Vertical) => size(80, 80),
        (NotebookSlot::Tab, WidgetLayoutAxis::Horizontal) => size(30, 30),
        (NotebookSlot::Tab, WidgetLayoutAxis::Vertical) => size(10, 10),
    })
}

#[test]
fn notebook_reports_select_tabs_only_while_their_capture_is_current() {
    let notebook = Notebook::new();
    notebook.widget().show().unwrap();
    let tab_widgets: Vec<_> = (0..2).map(|i| leaf(&format!("tab{i}"), 5, 5)).collect();
    let ids: Vec<_> = (0..2)
        .map(|i| {
            notebook
                .append_page(
                    &owned(&leaf(&format!("page{i}"), 10, 10)),
                    &owned(&tab_widgets[i]),
                )
                .unwrap()
        })
        .collect();
    let report = notebook
        .capture_layout()
        .unwrap()
        .allocate(pixels(0, 0, 300, 200), notebook_provider)
        .unwrap();
    let second = report.geometry().tabs[1].slot;
    let (x, y) = (second.x(), second.y());
    assert_eq!(
        report.current_tab_at(&notebook, x, y).unwrap(),
        Some(ids[1])
    );
    assert_eq!(
        report.current_tab_at(&notebook, second.right(), y).unwrap(),
        None,
        "slots are half-open"
    );
    assert_eq!(
        report.activate_current_tab(&notebook, x, y).unwrap(),
        Some(ids[1])
    );
    assert_eq!(notebook.current_page(), 1);
    assert!(
        matches!(
            report.check_current(&notebook),
            Err(NotebookError::Stale(WidgetAncestryError::Stale))
        ),
        "its own selection advanced the notebook"
    );
    assert!(
        report.tab_at(&notebook, x, y).is_ok(),
        "the unguarded lookup keeps the historical geometry"
    );
    let report = notebook
        .capture_layout()
        .unwrap()
        .allocate(pixels(0, 0, 300, 200), notebook_provider)
        .unwrap();
    tab_widgets[0].hide().unwrap();
    tab_widgets[0].show().unwrap();
    assert!(matches!(
        report.current_tab_at(&notebook, x, y),
        Err(NotebookError::Stale(WidgetAncestryError::Stale))
    ));
    let report = notebook
        .capture_layout()
        .unwrap()
        .allocate(pixels(0, 0, 300, 200), notebook_provider)
        .unwrap();
    let other = Notebook::new();
    assert!(matches!(
        report.check_current(&other),
        Err(NotebookError::Stale(WidgetAncestryError::Foreign))
    ));
    let _column = in_column(OwnedWidget::new(notebook.clone()));
    assert!(matches!(
        report.check_current(&notebook),
        Err(NotebookError::Stale(WidgetAncestryError::Reparented))
    ));
}

fn expander_request(minimum: u32, natural: u32) -> ExpanderRequest {
    ExpanderRequest::new(minimum, natural, None, false).unwrap()
}

fn arrow() -> ExpanderArrowMetrics {
    ExpanderArrowMetrics {
        horizontal: expander_request(12, 12),
        vertical: expander_request(12, 12),
    }
}

fn expander_provider(query: &ExpanderMeasureQuery) -> Result<ExpanderRequest, ExpanderError> {
    Ok(match (query.slot, query.axis) {
        (ExpanderSlot::Label, WidgetLayoutAxis::Horizontal) => expander_request(40, 60),
        (ExpanderSlot::Label, WidgetLayoutAxis::Vertical) => expander_request(10, 10),
        (ExpanderSlot::Content, WidgetLayoutAxis::Horizontal) => expander_request(100, 150),
        (ExpanderSlot::Content, WidgetLayoutAxis::Vertical) => expander_request(50, 80),
    })
}

#[test]
fn expander_frames_admit_half_open_title_activation_only_while_current() {
    let expander = Expander::new(Some("x")).unwrap();
    let content = leaf("content", 10, 10);
    expander
        .set_child(ExpanderSlot::Content, Some(owned(&content)))
        .unwrap();
    expander.widget().show_all().unwrap();
    let capture = expander
        .capture_allocation(pixels(0, 0, 200, 100), arrow(), &mut expander_provider)
        .unwrap();
    let title = capture.value().title;
    assert!(capture.value().triangle().is_ok());
    assert!(
        !expander
            .activate_current(&capture, title.right(), title.y())
            .unwrap(),
        "the right edge is outside the half-open title"
    );
    assert!(
        expander
            .activate_current(&capture, title.x(), title.y())
            .unwrap()
    );
    assert!(expander.expanded(), "activation toggled the expander");
    assert!(
        matches!(
            expander.activate_current(&capture, title.x(), title.y()),
            Err(ExpanderError::Stale(WidgetAncestryError::Stale))
        ),
        "the toggle made the frame stale"
    );
    let weak = expander.downgrade();
    let once = Cell::new(true);
    let refused = expander.capture_allocation(pixels(0, 0, 200, 100), arrow(), &mut |query| {
        if let (true, Some(expander)) = (once.replace(false), weak.upgrade()) {
            expander.set_label(Some("y")).unwrap();
            expander.set_label(Some("x")).unwrap();
        }
        expander_provider(query)
    });
    assert!(matches!(
        refused,
        Err(ExpanderError::Stale(WidgetAncestryError::Stale))
    ));
    let capture = expander
        .capture_allocation(pixels(0, 0, 200, 100), arrow(), &mut expander_provider)
        .unwrap();
    content.hide().unwrap();
    assert!(
        expander.activate_current(&capture, 0, 0).is_err(),
        "a child changed"
    );
    let capture = expander
        .capture_allocation(pixels(0, 0, 200, 100), arrow(), &mut expander_provider)
        .unwrap();
    let other = Expander::new(Some("x")).unwrap();
    assert!(matches!(
        other.activate_current(&capture, 0, 0),
        Err(ExpanderError::Stale(WidgetAncestryError::Foreign))
    ));
    expander.widget().destroy();
    assert!(expander.activate_current(&capture, 0, 0).is_err());
}

#[test]
fn event_box_measurement_forwards_visible_children_and_rejects_stale_results() {
    let event_box = EventBox::new();
    event_box.widget().show().unwrap();
    let never =
        |_: &OwnedWidget, _, _| -> Result<(WidgetAxisSize, WidgetBaselines), EventBoxError> {
            panic!("an empty box calls no provider")
        };
    let empty = event_box.measure(H, -1, never).unwrap();
    assert_eq!((empty.size.minimum, empty.size.natural), (0, 0));
    let child = leaf("child", 1, 1);
    event_box.add(&owned(&child)).unwrap();
    let forwarded = event_box
        .measure(WidgetLayoutAxis::Vertical, 40, |object, axis, for_size| {
            assert!(object.widget_state().is_visible());
            assert_eq!((axis, for_size), (WidgetLayoutAxis::Vertical, 40));
            Ok((
                WidgetAxisSize {
                    minimum: 10,
                    natural: 14,
                },
                WidgetBaselines {
                    minimum: 8,
                    natural: 11,
                },
            ))
        })
        .unwrap();
    assert_eq!(
        (forwarded.size.natural, forwarded.baselines.natural),
        (14, 11)
    );
    assert!(matches!(
        event_box.measure(H, -2, never),
        Err(EventBoxError::InvalidRequest)
    ));
    let bad_baseline = event_box.measure(WidgetLayoutAxis::Vertical, -1, |_, _, _| {
        Ok((
            WidgetAxisSize {
                minimum: 4,
                natural: 4,
            },
            WidgetBaselines {
                minimum: 9,
                natural: -1,
            },
        ))
    });
    assert!(matches!(bad_baseline, Err(EventBoxError::InvalidRequest)));
    let toggled = child.clone();
    let stale = event_box.measure(H, -1, move |_, _, _| {
        toggled.hide().unwrap();
        toggled.show().unwrap();
        Ok((
            WidgetAxisSize {
                minimum: 1,
                natural: 1,
            },
            WidgetBaselines {
                minimum: -1,
                natural: -1,
            },
        ))
    });
    assert!(matches!(
        stale,
        Err(EventBoxError::Stale(WidgetAncestryError::Stale))
    ));
    child.hide().unwrap();
    assert_eq!(event_box.measure(H, -1, never).unwrap().size.natural, 0);
    event_box.widget().destroy();
    assert!(matches!(
        event_box.measure(H, -1, never),
        Err(EventBoxError::Widget(WidgetError::Destroyed))
    ));
}

fn vertical_frame() -> (ScrollbarLayoutInput, ScrollbarLayoutMetrics) {
    let input = ScrollbarLayoutInput {
        widget: pixels(0, 0, 10, 120),
        contents_margin: pixels(0, 0, 10, 120),
        trough: pixels(0, 10, 10, 100),
        steppers: [
            Some(pixels(0, 0, 10, 10)),
            None,
            None,
            Some(pixels(0, 110, 10, 10)),
        ],
    };
    let metrics = ScrollbarLayoutMetrics {
        slider: BoxMeasurement {
            horizontal: size(6, 6),
            vertical: size(8, 8),
        },
    };
    (input, metrics)
}

#[test]
fn scrollbar_frames_drop_drags_and_require_fresh_geometry_after_reparenting() {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 25.0).unwrap();
    let scrollbar = Scrollbar::vertical(Some(adjustment.clone())).unwrap();
    scrollbar.widget().show().unwrap();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column.widget().show().unwrap();
    let id = column
        .pack_start(OwnedWidget::new(scrollbar.clone()), false, false, 0)
        .unwrap();
    let adapter = ScrollbarInputAdapter::new(&scrollbar);
    let (input, metrics) = vertical_frame();
    let geometry = adapter.install_frame(input, metrics).unwrap();
    let grab = geometry.thumb.y() + 2;
    adapter
        .primary_press(5, grab, ScrollbarTroughAction::Page)
        .unwrap();
    assert!(adapter.is_capturing());
    column.remove(id).unwrap();
    column
        .pack_start(OwnedWidget::new(scrollbar.clone()), false, false, 0)
        .unwrap();
    assert!(matches!(
        adapter.pointer_motion(5, grab + 10),
        Err(ScrollbarError::StaleFrame(WidgetAncestryError::Reparented))
    ));
    assert!(!adapter.is_capturing(), "the changed drag ended");
    assert_eq!(
        adjustment.get_value(),
        0.0,
        "nothing moved through the stale frame"
    );
    assert!(matches!(
        adapter.primary_press(5, grab, ScrollbarTroughAction::Page),
        Err(ScrollbarError::MissingFrame)
    ));
    adapter.install_frame(input, metrics).unwrap();
    assert!(
        adapter
            .primary_press(5, 100, ScrollbarTroughAction::Page)
            .is_ok(),
        "fresh geometry restores input"
    );
    scrollbar.widget().destroy();
    assert!(adapter.install_frame(input, metrics).is_err());
}

#[test]
fn viewport_observations_admit_value_only_history_and_latch_source_replacement() {
    let viewport = Viewport::new(None, None);
    viewport.widget().show().unwrap();
    viewport
        .set_child(Some(owned(&leaf("content", 400, 400))))
        .unwrap();
    viewport
        .widget()
        .size_allocate(rect(0, 0, 100, 100))
        .unwrap();
    let observation = viewport.observe_scrolls(H).unwrap();
    let report = observation.scroll_to(42.5).unwrap();
    assert_eq!(
        (report.before, report.expected, report.after),
        (0.0, 42.5, 42.5)
    );
    assert_eq!(report.history, [42.5], "one value-only change");
    let report = observation.scroll_to(1e9).unwrap();
    assert_eq!(
        report.expected, report.after,
        "clamped to the page-adjusted range"
    );
    assert!(observation.scroll_to(f64::NAN).is_err());
    let replacement = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    let original = viewport.hadjustment();
    viewport.set_hadjustment(Some(replacement)).unwrap();
    viewport.set_hadjustment(Some(original.clone())).unwrap();
    assert!(matches!(
        observation.scroll_to(3.0),
        Err(ViewportError::ObservationRejected(
            ViewportObservationFault::SourceReplaced
        ))
    ));
    // A source change clears the allocation; GTK skips an equal one, so the size differs.
    viewport
        .widget()
        .size_allocate(rect(0, 0, 100, 90))
        .unwrap();
    let fresh = viewport.observe_scrolls(H).unwrap();
    let source = original.clone();
    let handler = original.connect_value_changed(move |snapshot| {
        if snapshot.value == 5.0 {
            let _ = source.set_value(7.0);
        }
    });
    let refused = fresh.scroll_to(5.0);
    assert!(
        matches!(
            refused,
            Err(ViewportError::ObservationRejected(
                ViewportObservationFault::UnexpectedChange
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(original.get_value(), 7.0, "the committed values stay");
    original.disconnect_value_changed(handler);
    assert!(fresh.scroll_to(6.0).is_ok(), "the observation is reusable");
    drop(viewport);
}

#[test]
fn link_open_completions_check_body_request_and_uri_and_mark_visited_on_success_only() {
    let link = LinkButton::new("https://example.invalid/a").unwrap();
    let intent = link.begin_open().unwrap();
    assert_eq!(intent.uri(), "https://example.invalid/a");
    assert_eq!(link.complete_open(&intent, false).unwrap(), false);
    assert!(!link.get_visited(), "failure never marks visited");
    assert!(matches!(
        link.complete_open(&intent, true),
        Err(LinkButtonError::RetiredIntent)
    ));
    let older = link.begin_open().unwrap();
    let newer = link.begin_open().unwrap();
    assert!(matches!(
        link.complete_open(&older, true),
        Err(LinkButtonError::RetiredIntent)
    ));
    let other = LinkButton::new("https://example.invalid/a").unwrap();
    assert!(matches!(
        other.complete_open(&newer, true),
        Err(LinkButtonError::ForeignIntent)
    ));
    let reentered = std::rc::Rc::new(Cell::new(false));
    let flag = reentered.clone();
    let weak = link.downgrade();
    let pending = std::rc::Rc::new(std::cell::RefCell::new(Some(newer.clone())));
    let slot = pending.clone();
    link.connect_property_notify(move |_| {
        if let (Some(link), Some(intent)) = (weak.upgrade(), slot.borrow_mut().take()) {
            flag.set(matches!(
                link.complete_open(&intent, true),
                Err(LinkButtonError::RetiredIntent)
            ));
        }
    });
    assert_eq!(link.complete_open(&newer, true).unwrap(), true);
    assert!(link.get_visited());
    assert!(
        reentered.get(),
        "the intent was retired before the visited notification"
    );
    let changed = link.begin_open().unwrap();
    link.set_uri("https://example.invalid/b").unwrap();
    assert!(matches!(
        link.complete_open(&changed, true),
        Err(LinkButtonError::UriChanged)
    ));
    assert!(
        !link.get_visited(),
        "set_uri reset visited and the old URI did not set it"
    );
    let last = link.begin_open().unwrap();
    link.widget().destroy();
    assert!(link.complete_open(&last, true).is_err());
}

#[test]
fn reported_show_all_records_shown_excluded_detached_and_deep_bodies() {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let shown = leaf("shown", 1, 1);
    let excluded = leaf("excluded", 1, 1);
    excluded.hide().unwrap();
    shown.hide().unwrap();
    excluded.set_no_show_all(true).unwrap();
    column.pack_start(owned(&shown), false, false, 0).unwrap();
    column
        .pack_start(owned(&excluded), false, false, 0)
        .unwrap();
    let history = OwnedWidget::new(column.clone()).show_all_reported();
    assert!(history.interruption.is_none() && !history.truncated);
    let outcomes: Vec<_> = history
        .records
        .iter()
        .map(|r| (r.depth, r.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            (1, WidgetShowAllOutcome::Shown),
            (1, WidgetShowAllOutcome::Excluded),
            (0, WidgetShowAllOutcome::Shown)
        ],
        "children before their parent"
    );
    assert!(shown.is_visible() && !excluded.is_visible() && column.widget().is_visible());

    let mut nested = WidgetBox::new(BoxOrientation::Vertical, 0);
    let root = nested.clone();
    for _ in 0..MAX_SHOW_ALL_DEPTH {
        let inner = WidgetBox::new(BoxOrientation::Vertical, 0);
        nested
            .pack_start(OwnedWidget::new(inner.clone()), false, false, 0)
            .unwrap();
        nested = inner;
    }
    let history = OwnedWidget::new(root.clone()).show_all_reported();
    let deepest = history.records.first().unwrap();
    assert_eq!(
        (deepest.depth, deepest.outcome),
        (MAX_SHOW_ALL_DEPTH, WidgetShowAllOutcome::TooDeep)
    );
    assert!(
        !nested.widget().is_visible(),
        "the refused body was not shown"
    );
    assert!(root.widget().is_visible(), "the committed prefix stays");

    let broken = WidgetBox::new(BoxOrientation::Vertical, 0);
    let doomed = leaf("doomed", 1, 1);
    broken.pack_start(owned(&doomed), false, false, 0).unwrap();
    doomed.destroy();
    let history = OwnedWidget::new(broken.clone()).show_all_reported();
    assert!(
        history.interruption.is_none(),
        "destroyed children leave the box"
    );
    broken.widget().destroy();
    let history = OwnedWidget::new(broken).show_all_reported();
    assert_eq!(history.interruption, Some(WidgetError::Destroyed));
    assert!(history.records.is_empty());
}
