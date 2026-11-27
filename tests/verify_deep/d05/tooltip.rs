//! Module: hex_toolkit.tests.verify_deep.d05.tooltip
//! Purpose: Verify GTK 3.24 tooltips: query-tooltip handler and class dispatch with the handled
//! accumulator, invisible or tooltip-less widgets never queried, tooltip text and markup
//! notification with has-tooltip and escaping, a custom tooltip window keeping has-tooltip,
//! and a real hover on Xvfb that queries the widget and shows then hides the tooltip.
//! Created: 2026-11-17
//! Architecture: Pure scenarios call WidgetState::query_tooltip with a fresh Tooltip; the hover
//! scenario opens the d01 Scene, installs a WidgetTooltipService on the scene's runtime and
//! the toplevel (HexTk passes the display tooltip explicitly), then warps the XTEST pointer.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene};
use crate::deep_d05_harness::take;
use crate::fixture::{NameLog, on_scenario_stack, same_widget};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::widget::{Button, Label, WidgetTooltipService};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowType};

const QUERY_X: i32 = 3;
const QUERY_Y: i32 = 4;

fn record_notify(widget: &hex_toolkit::widget::WidgetState, log: &NameLog) {
    for property in ["tooltip-text", "tooltip-markup", "has-tooltip"] {
        let sink = log.clone();
        widget.connect_notify(Some(property), move |event| {
            sink.push(&format!("notify::{}", event.name));
        });
    }
}

#[test]
fn query_tooltip_handlers_run_before_the_class_until_one_handles_it() {
    let label = Label::new("target");
    label.widget().show().unwrap();
    label.widget().set_tooltip_text(Some("class text")).unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    label
        .widget()
        .connect_query_tooltip(move |query| {
            sink.push(&format!("first:{}:{}:{}", query.x, query.y, query.keyboard));
            false
        })
        .unwrap();
    let tooltip = Tooltip::new();
    assert!(
        label
            .widget()
            .query_tooltip(QUERY_X, QUERY_Y, true, &tooltip)
            .unwrap()
    );
    assert_eq!(take(&log), [format!("first:{QUERY_X}:{QUERY_Y}:true")]);
    assert_eq!(
        tooltip.label().text(),
        "class text",
        "the class handler filled it"
    );

    let sink = log.clone();
    label
        .widget()
        .connect_query_tooltip(move |query| {
            sink.push("second");
            query.tooltip.set_text(Some("handler text")).unwrap();
            true
        })
        .unwrap();
    let sink = log.clone();
    label
        .widget()
        .connect_query_tooltip(move |_| {
            sink.push("third");
            true
        })
        .unwrap();
    let tooltip = Tooltip::new();
    assert!(
        label
            .widget()
            .query_tooltip(QUERY_X, QUERY_Y, true, &tooltip)
            .unwrap()
    );
    assert_eq!(
        take(&log),
        [
            format!("first:{QUERY_X}:{QUERY_Y}:true"),
            "second".to_owned()
        ]
    );
    assert_eq!(
        tooltip.label().text(),
        "handler text",
        "a TRUE handler skips the class handler"
    );
}

#[test]
fn hidden_or_tooltip_less_widgets_are_not_queried() {
    let label = Label::new("target");
    let log = NameLog::default();
    let sink = log.clone();
    label
        .widget()
        .connect_query_tooltip(move |_| {
            sink.push("query");
            true
        })
        .unwrap();
    let tooltip = Tooltip::new();
    label.widget().show().unwrap();
    assert!(!label.widget().get_has_tooltip());
    assert!(!label.widget().query_tooltip(0, 0, true, &tooltip).unwrap());
    label.widget().set_has_tooltip(true).unwrap();
    label.widget().hide().unwrap();
    assert!(!label.widget().query_tooltip(0, 0, true, &tooltip).unwrap());
    assert!(log.names().is_empty());
    label.widget().show().unwrap();
    assert!(label.widget().query_tooltip(0, 0, true, &tooltip).unwrap());
    assert_eq!(take(&log), ["query"]);
}

#[test]
fn tooltip_text_and_markup_notify_and_drive_has_tooltip() {
    let label = Label::new("target");
    let widget = label.widget();
    let log = NameLog::default();
    record_notify(&widget, &log);
    widget.set_tooltip_text(Some("a<b & c")).unwrap();
    let mut names = take(&log);
    names.sort();
    assert_eq!(names, ["notify::has-tooltip", "notify::tooltip-text"]);
    assert!(widget.get_has_tooltip());
    assert_eq!(widget.get_tooltip_text().as_deref(), Some("a<b & c"));
    assert_eq!(
        widget.get_tooltip_markup().as_deref(),
        Some("a&lt;b &amp; c"),
        "text is stored escaped as markup"
    );
    widget.set_tooltip_markup(Some("<b>bold</b> tip")).unwrap();
    assert_eq!(
        take(&log),
        ["notify::tooltip-markup"],
        "has-tooltip stays TRUE"
    );
    assert_eq!(widget.get_tooltip_text().as_deref(), Some("bold tip"));
    // An empty string counts as unset and turns has-tooltip off.
    widget.set_tooltip_text(Some("")).unwrap();
    let mut names = take(&log);
    names.sort();
    assert_eq!(names, ["notify::has-tooltip", "notify::tooltip-text"]);
    assert!(!widget.get_has_tooltip());
    assert!(widget.get_tooltip_markup().is_none());
    widget.set_has_tooltip(true).unwrap();
    widget.set_has_tooltip(true).unwrap();
    assert_eq!(take(&log), ["notify::has-tooltip"]);
    assert!(widget.get_tooltip_text().is_none());
}

#[test]
fn a_custom_tooltip_window_keeps_has_tooltip_until_both_are_cleared() {
    let label = Label::new("target");
    let widget = label.widget();
    let custom = Window::new_with_type(WindowType::Popup);
    let log = NameLog::default();
    record_notify(&widget, &log);
    widget.set_tooltip_window(Some(&custom)).unwrap();
    assert_eq!(take(&log), ["notify::has-tooltip"]);
    assert!(
        widget
            .get_tooltip_window()
            .is_some_and(|window| same_widget(&window.widget(), &custom.widget()))
    );
    widget.set_tooltip_text(Some("text")).unwrap();
    widget.set_tooltip_text(None).unwrap();
    assert!(
        widget.get_has_tooltip(),
        "the custom window keeps the tooltip"
    );
    assert!(
        !take(&log).contains(&"notify::has-tooltip".to_owned()),
        "has-tooltip never changed"
    );
    widget.set_tooltip_window(None).unwrap();
    assert!(!widget.get_has_tooltip());
    assert_eq!(take(&log), ["notify::has-tooltip"]);
    custom.widget().destroy();
    widget.set_tooltip_window(Some(&custom)).unwrap_err();
}

#[test]
fn hovering_a_widget_queries_it_and_shows_then_hides_the_tooltip() {
    on_scenario_stack(|| {
        let tipped = Button::new("tipped");
        let plain = Button::new("plain");
        tipped.widget().set_tooltip_text(Some("the tip")).unwrap();
        tipped.widget().set_name(Some("tipped")).unwrap();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.add(OwnedWidget::new(tipped.clone())).unwrap();
        column.add(OwnedWidget::new(plain.clone())).unwrap();
        let scene = Scene::open(&OwnedWidget::new(column));
        let display = scene.toplevel().get_display().unwrap();
        let events = scene.events();
        let service = WidgetTooltipService::new(&display, &events, |_| Ok(None)).unwrap();
        crate::fixture::bind_text_services(&service.tooltip_window().widget());
        events.set_tooltip_service(Some(&service));
        scene
            .toplevel()
            .bind_tooltip_service(Some(&service))
            .unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        tipped
            .widget()
            .connect_query_tooltip(move |query| {
                sink.push(&format!("query:keyboard={}", query.keyboard));
                false
            })
            .unwrap();
        scene.move_to(scene.center_of(&plain.widget()));
        scene.settle_for(QUIET_PERIOD);
        scene.move_to(scene.center_of(&tipped.widget()));
        assert!(
            scene.settle_until(|| service.is_visible()),
            "the hover timeout shows the tooltip: {:?}",
            service.take_error()
        );
        assert!(
            service
                .tooltip_widget()
                .is_some_and(|widget| &*widget.get_name() == "tipped")
        );
        assert!(log.count("query:keyboard=false") >= 1, "{:?}", log.names());
        assert_eq!(service.tooltip().label().text(), "the tip");
        // Leaving for a widget without a tooltip hides it.
        scene.move_to(scene.center_of(&plain.widget()));
        assert!(scene.settle_until(|| !service.is_visible()));
        events.set_tooltip_service(None);
    });
}
