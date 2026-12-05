//! Module: hex_toolkit.tests.verify_hex.fa.containers
//! Purpose: Verify Notebook, Expander and SearchBar layout captures (requests, RTL, expand and
//! fill, undersized bounds, provider failures and capture lifetimes), EventBox geometry and
//! picking lifecycles, and radio clicks through the InputRouter.
//! Created: 2026-12-02
//! Architecture: Children are support Leaf widgets whose requests come from explicit providers,
//! so expected rectangles follow the GTK gadget arithmetic of each class; CSS boxes are read from
//! the capture where the theme supplies them. Radio input uses caller bounds without X11.

use crate::hex_h07_support::{leaf, owned, pixels, placed, rect, show};
use hex_toolkit::event_box::{EventBox, EventBoxHit};
use hex_toolkit::expander::{
    Expander, ExpanderArrowMetrics, ExpanderError, ExpanderMeasureQuery, ExpanderRequest,
    ExpanderSlot,
};
use hex_toolkit::input::{ActivationKey, InputError, InputOutcome, InputRouter};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::notebook::{
    Notebook, NotebookError, NotebookGeometry, NotebookMeasureQuery, NotebookSlot,
    NotebookTabPosition,
};
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::revealer_layout::RevealerLayoutStyle;
use hex_toolkit::search_bar::{SearchBar, SearchBarButtonRequest, SearchBarLayoutRequests};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_box::WidgetBoxChildRequest;
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection};
use std::cell::Cell;

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;

fn size(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

/// Content pages ask 100x80, tab labels 30x10.
fn notebook_provider(query: &NotebookMeasureQuery) -> Result<RequestedSize, NotebookError> {
    Ok(match (query.slot, query.axis) {
        (NotebookSlot::Content, WidgetLayoutAxis::Horizontal) => size(100, 100),
        (NotebookSlot::Content, WidgetLayoutAxis::Vertical) => size(80, 80),
        (NotebookSlot::Tab, WidgetLayoutAxis::Horizontal) => size(30, 30),
        (NotebookSlot::Tab, WidgetLayoutAxis::Vertical) => size(10, 10),
    })
}

fn notebook_with_pages(count: usize) -> (Notebook, Vec<hex_toolkit::notebook::NotebookPageId>) {
    let notebook = Notebook::new();
    notebook.widget().show().unwrap();
    let ids = (0..count)
        .map(|index| {
            notebook
                .append_page(
                    &owned(&leaf(&format!("page{index}"), 10, 10)),
                    &owned(&leaf(&format!("tab{index}"), 5, 5)),
                )
                .unwrap()
        })
        .collect();
    (notebook, ids)
}

fn notebook_geometry(notebook: &Notebook, width: u32, height: u32) -> NotebookGeometry {
    notebook
        .capture_layout()
        .unwrap()
        .allocate(pixels(0, 0, width, height), notebook_provider)
        .unwrap()
        .geometry()
        .clone()
}

#[test]
fn notebook_layout_stacks_header_and_pages_with_packing_and_rtl_tabs() {
    let (notebook, ids) = notebook_with_pages(2);
    let capture = notebook.capture_layout().unwrap();
    let width = capture.measure(H, None, notebook_provider).unwrap();
    let height = capture.measure(V, None, notebook_provider).unwrap();
    let geometry = notebook_geometry(&notebook, 300, 200);
    let header = geometry.header.expect("tabs are shown");
    assert!(
        header.bottom() <= geometry.stack.y(),
        "top tabs precede the stack"
    );
    assert!(
        width.minimum() >= 100 && height.minimum() >= 80 + header.height(),
        "the request covers the page and the header: {width:?} {height:?}"
    );
    assert_eq!(geometry.pages.len(), 2);
    assert!(
        geometry
            .pages
            .iter()
            .all(|page| page.content == geometry.content),
        "every page shares the stack content box"
    );
    let drawable: Vec<bool> = geometry.pages.iter().map(|page| page.drawable).collect();
    assert_eq!(
        drawable,
        [geometry.drawable, false],
        "only the current page may draw"
    );
    let tabs = &geometry.tabs;
    assert_eq!(tabs.len(), 2);
    assert!(
        tabs[0].slot.right() <= tabs[1].slot.x(),
        "LTR tabs run left to right"
    );
    assert_eq!(tabs[0].slot.width(), tabs[1].slot.width());
    assert!(tabs[0].selected && !tabs[1].selected);
    let strip = geometry.tabs_area.unwrap();

    notebook.set_tab_packing(ids[0], true, false).unwrap();
    let packed = notebook_geometry(&notebook, 300, 200);
    assert_eq!(
        packed.tabs[0].slot.right(),
        packed.tabs[1].slot.x(),
        "the expanding tab takes the free space before its neighbour"
    );
    assert!(packed.tabs[1].slot.right() <= strip.right());
    assert!(packed.tabs[0].slot.width() > tabs[0].slot.width());
    let label = packed.tabs[0].label;
    assert_eq!(label.width(), 30, "a non-filling label keeps its minimum");
    let inner_center = packed.tabs[0].slot.x() + i64::from(packed.tabs[0].slot.width()) / 2;
    assert!(
        (label.x() + 15 - inner_center).abs() <= 1,
        "and is centred in its tab: {label:?} in {:?}",
        packed.tabs[0].slot
    );

    notebook
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    let rtl = notebook_geometry(&notebook, 300, 200);
    assert!(
        rtl.tabs[1].slot.right() <= rtl.tabs[0].slot.x(),
        "RTL places the first tab rightmost"
    );
    notebook
        .set_tab_position(NotebookTabPosition::Bottom)
        .unwrap();
    let bottom = notebook_geometry(&notebook, 300, 200);
    assert!(
        bottom.stack.bottom() <= bottom.header.unwrap().y(),
        "bottom tabs follow"
    );
    notebook.widget().destroy();
}

#[test]
fn notebook_layout_clips_undersized_bounds_and_propagates_provider_refusals() {
    let (notebook, ids) = notebook_with_pages(3);
    let capture = notebook.capture_layout().unwrap();
    let tiny = capture
        .allocate(pixels(0, 0, 4, 4), notebook_provider)
        .unwrap()
        .geometry()
        .clone();
    assert!(
        tiny.stack.width() <= 4 && tiny.stack.height() <= 4,
        "undersized nodes are clipped, not refused: {:?}",
        tiny.stack
    );
    let refused = capture.measure(H, None, |query| match query.slot {
        NotebookSlot::Tab => Err(NotebookError::ProviderRejected("tab".into())),
        NotebookSlot::Content => notebook_provider(query),
    });
    assert!(matches!(refused, Err(NotebookError::ProviderRejected(_))));
    assert!(matches!(
        capture.allocate(pixels(i64::from(i32::MAX), 0, 10, 10), notebook_provider),
        Err(NotebookError::ArithmeticOverflow)
    ));
    assert!(
        capture.measure(H, None, notebook_provider).is_ok(),
        "a refusal leaves the capture usable"
    );
    notebook.set_show_tabs(false).unwrap();
    let bare = notebook_geometry(&notebook, 300, 200);
    assert!(bare.header.is_none() && bare.tabs.is_empty());
    notebook.set_show_tabs(true).unwrap();
    let page = notebook.nth_page(1).unwrap();
    page.content.widget.hide().unwrap();
    let hidden = notebook_geometry(&notebook, 300, 200);
    assert_eq!(
        hidden.pages.len(),
        2,
        "hidden content has no page allocation"
    );
    assert!(hidden.tabs.iter().all(|tab| tab.id != ids[1]), "nor a tab");
    notebook.widget().destroy();
}

#[test]
fn notebook_layout_captures_are_snapshots_that_outlive_their_notebook() {
    let (notebook, _) = notebook_with_pages(1);
    let capture = notebook.capture_layout().unwrap();
    notebook
        .append_page(
            &owned(&leaf("late", 10, 10)),
            &owned(&leaf("late tab", 5, 5)),
        )
        .unwrap();
    let report = capture
        .allocate(pixels(0, 0, 300, 200), notebook_provider)
        .unwrap();
    assert_eq!(
        report.geometry().pages.len(),
        1,
        "the capture is a snapshot"
    );
    assert_eq!(notebook_geometry(&notebook, 300, 200).pages.len(), 2);
    let owned_geometry = report.owned_geometry();
    notebook.widget().destroy();
    assert!(matches!(
        notebook.capture_layout(),
        Err(NotebookError::Widget(WidgetError::Destroyed))
    ));
    let after = capture
        .allocate(pixels(0, 0, 300, 200), notebook_provider)
        .unwrap();
    assert_eq!(after.geometry().content, owned_geometry.content);
    drop(notebook);
    assert!(
        capture
            .measure(H, None, notebook_provider)
            .unwrap()
            .minimum()
            >= 100
    );
}

fn request(minimum: u32, natural: u32) -> ExpanderRequest {
    ExpanderRequest::new(minimum, natural, None, false).unwrap()
}

fn arrow() -> ExpanderArrowMetrics {
    ExpanderArrowMetrics {
        horizontal: request(12, 12),
        vertical: request(12, 12),
    }
}

/// Label 40/60 x 10, content 100/150 x 50/80.
fn expander_provider(query: &ExpanderMeasureQuery) -> Result<ExpanderRequest, ExpanderError> {
    Ok(match (query.slot, query.axis) {
        (ExpanderSlot::Label, WidgetLayoutAxis::Horizontal) => request(40, 60),
        (ExpanderSlot::Label, WidgetLayoutAxis::Vertical) => request(10, 10),
        (ExpanderSlot::Content, WidgetLayoutAxis::Horizontal) => request(100, 150),
        (ExpanderSlot::Content, WidgetLayoutAxis::Vertical) => request(50, 80),
    })
}

fn expander() -> Expander {
    let expander = Expander::new(Some("x")).unwrap();
    expander
        .set_child(ExpanderSlot::Content, Some(owned(&leaf("content", 10, 10))))
        .unwrap();
    expander.widget().show_all().unwrap();
    expander.set_expanded(true).unwrap();
    expander
}

#[test]
fn expander_layout_stacks_title_and_content_and_mirrors_rtl_titles() {
    let expander = expander();
    let measure = |axis| {
        let request = expander
            .measure(axis, None, arrow(), &mut expander_provider)
            .unwrap();
        (request.minimum, request.natural)
    };
    assert_eq!(
        measure(H),
        (100, 150),
        "the widest of title (52/72) and content"
    );
    assert_eq!(measure(V), (62, 92), "title 12 plus content 50/80");
    let geometry = expander
        .allocate(pixels(0, 0, 200, 100), arrow(), &mut expander_provider)
        .unwrap();
    assert_eq!(
        show(geometry.title),
        "0,0 72x12",
        "the title takes its natural width"
    );
    assert_eq!(show(geometry.arrow), "0,0 12x12");
    assert_eq!(show(geometry.label.unwrap().bounds), "12,0 60x12");
    assert_eq!(
        show(geometry.content.unwrap().bounds),
        "0,12 200x80",
        "38 spare pixels fill the content's natural gap first"
    );
    expander
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    let rtl = expander
        .allocate(pixels(0, 0, 200, 100), arrow(), &mut expander_provider)
        .unwrap();
    assert_eq!(
        show(rtl.title),
        "128,0 72x12",
        "the title hugs the right edge"
    );
    assert_eq!(
        show(rtl.arrow),
        "188,0 12x12",
        "the arrow leads from the right"
    );
    assert_eq!(show(rtl.label.unwrap().bounds), "128,0 60x12");
    expander.set_expanded(false).unwrap();
    assert_eq!(
        measure(V),
        (12, 12),
        "a collapsed expander measures only its title"
    );
    expander.widget().destroy();
}

#[test]
fn expander_layout_keeps_raw_undersized_overflow_and_refuses_bad_requests() {
    let expander = expander();
    let small = expander
        .allocate(pixels(0, 0, 30, 40), arrow(), &mut expander_provider)
        .unwrap();
    assert_eq!(show(small.title), "0,0 30x12");
    assert_eq!(
        show(small.label.unwrap().bounds),
        "12,0 40x12",
        "the label keeps its minimum past the title"
    );
    assert_eq!(
        show(small.content.unwrap().bounds),
        "0,12 30x50",
        "the content keeps its minimum height past the bounds"
    );
    let calls = Cell::new(0);
    let mut counting = |query: &ExpanderMeasureQuery| {
        calls.set(calls.get() + 1);
        expander_provider(query)
    };
    expander
        .allocate(pixels(0, 0, 200, 100), arrow(), &mut counting)
        .unwrap();
    let first = calls.replace(0);
    assert!(
        first > 0 && first <= 12,
        "queries are cached per operation: {first}"
    );
    let mut inverted = |query: &ExpanderMeasureQuery| {
        let mut request = expander_provider(query)?;
        if query.slot == ExpanderSlot::Content {
            request.natural = 0;
        }
        Ok(request)
    };
    assert!(matches!(
        expander.measure(V, None, arrow(), &mut inverted),
        Err(ExpanderError::InvalidRequest)
    ));
    let mut failing = |_: &ExpanderMeasureQuery| Err(ExpanderError::WrongProperty);
    assert!(matches!(
        expander.measure(H, None, arrow(), &mut failing),
        Err(ExpanderError::WrongProperty)
    ));
    let bad_arrow = ExpanderArrowMetrics {
        horizontal: ExpanderRequest {
            minimum: 5,
            natural: 1,
            baselines: None,
            expand: false,
        },
        vertical: request(1, 1),
    };
    assert!(matches!(
        expander.measure(H, None, bad_arrow, &mut expander_provider),
        Err(ExpanderError::InvalidRequest)
    ));
    expander.widget().destroy();
}

#[test]
fn expander_layout_follows_child_lifecycle_and_refuses_after_destroy() {
    let expander = expander();
    let content = expander.child(ExpanderSlot::Content).unwrap();
    content.widget_state().hide().unwrap();
    let hidden = expander
        .allocate(pixels(0, 0, 200, 100), arrow(), &mut expander_provider)
        .unwrap();
    assert!(hidden.content.is_none(), "hidden content is not allocated");
    content.widget_state().show().unwrap();
    content.widget_state().set_expand(V, true).unwrap();
    let grown = expander
        .allocate(pixels(0, 0, 200, 300), arrow(), &mut expander_provider)
        .unwrap();
    assert_eq!(
        show(grown.content.unwrap().bounds),
        "0,12 200x288",
        "an expanding content takes the remaining height"
    );
    expander.set_child(ExpanderSlot::Content, None).unwrap();
    let measured = expander
        .measure(V, None, arrow(), &mut expander_provider)
        .unwrap();
    assert_eq!(measured.minimum, 12, "a removed child drops out");
    expander.widget().destroy();
    assert!(matches!(
        expander.measure(V, None, arrow(), &mut expander_provider),
        Err(ExpanderError::Widget(WidgetError::Destroyed))
    ));
}

fn revealed_bar() -> (SearchBar, hex_toolkit::widget_box::WidgetBoxChildId) {
    let bar = SearchBar::new().unwrap();
    let content = bar.add(&owned(&leaf("content", 10, 10))).unwrap();
    bar.revealer().set_transition_duration(0).unwrap();
    bar.widget().show_all().unwrap();
    bar.set_search_mode(true).unwrap();
    bar.advance_frame(1_000_000_000).unwrap();
    (bar, content)
}

fn bar_requests(content: hex_toolkit::widget_box::WidgetBoxChildId) -> SearchBarLayoutRequests {
    SearchBarLayoutRequests {
        content: vec![WidgetBoxChildRequest {
            id: content,
            horizontal: size(100, 150),
            vertical: size(20, 20),
            computed_expand: false,
            baselines: None,
        }],
        content_horizontal_expand: false,
        close: None,
    }
}

#[test]
fn search_bar_layout_measures_nested_boxes_and_balances_side_peers() {
    let (bar, content) = revealed_bar();
    let capture = bar.capture_layout(RevealerLayoutStyle::default()).unwrap();
    let requests = bar_requests(content);
    let measured = capture.measure(&requests).unwrap();
    assert!(
        measured.horizontal.natural() >= 150 && measured.vertical.minimum() >= 20,
        "{measured:?}"
    );
    let geometry = capture.allocate(&requests, pixels(0, 0, 400, 60)).unwrap();
    let center = geometry.center.as_ref().unwrap();
    let slot = center
        .children
        .iter()
        .find(|child| child.id == content)
        .unwrap();
    assert!(slot.content.width() >= 100, "{slot:?}");
    let (left, right) = (
        geometry.left.unwrap().parent,
        geometry.right.unwrap().parent,
    );
    assert_eq!(
        left.width(),
        right.width(),
        "the side boxes share one Both size group"
    );
    assert!(left.right() <= center.parent.x() && center.parent.right() <= right.x());
    assert!(
        geometry.close.is_none(),
        "the close button is hidden by default"
    );
    bar.widget().destroy();
}

#[test]
fn search_bar_layout_requires_close_requests_and_refuses_a_hidden_revealer() {
    let (bar, content) = revealed_bar();
    bar.set_show_close_button(true).unwrap();
    let capture = bar.capture_layout(RevealerLayoutStyle::default()).unwrap();
    let mut requests = bar_requests(content);
    assert!(
        capture.measure(&requests).is_err(),
        "a visible close needs a request"
    );
    requests.close = Some(SearchBarButtonRequest {
        horizontal: size(16, 16),
        vertical: size(16, 16),
    });
    let geometry = capture.allocate(&requests, pixels(0, 0, 400, 60)).unwrap();
    let close = geometry.close.unwrap();
    assert!(close.width() >= 16 && close.right() <= 400);
    bar.revealer().widget().hide().unwrap();
    assert!(
        capture.allocate(&requests, pixels(0, 0, 400, 60)).is_err(),
        "a hidden revealer refuses allocation"
    );
    bar.widget().destroy();
}

#[test]
fn search_bar_layout_follows_search_mode_and_its_bar_lifetime() {
    let (bar, content) = revealed_bar();
    let requests = bar_requests(content);
    bar.set_search_mode(false).unwrap();
    bar.advance_frame(2_000_000_000).unwrap();
    let capture = bar.capture_layout(RevealerLayoutStyle::default()).unwrap();
    let hidden = capture.allocate(&requests, pixels(0, 0, 400, 60)).unwrap();
    assert!(
        !hidden.revealer.child_visible,
        "a concealed revealer keeps its toolbar child-invisible: {:?}",
        hidden.revealer
    );
    assert_eq!(
        capture.measure(&requests).unwrap().vertical.minimum(),
        0,
        "a concealed revealer requests no height"
    );
    let weak = bar.downgrade();
    bar.widget().destroy();
    drop(bar);
    assert!(weak.upgrade().is_some(), "the capture keeps its bar alive");
    drop(capture);
    assert!(weak.upgrade().is_none(), "dropping the capture releases it");
}

fn shown_box(x: i32, y: i32) -> (EventBox, hex_toolkit::widget::WidgetState) {
    let event_box = EventBox::new();
    let child = leaf("child", 30, 10);
    event_box.add(&owned(&child)).unwrap();
    event_box.widget().show_all().unwrap();
    event_box
        .widget()
        .size_allocate(rect(x, y, 30, 10))
        .unwrap();
    (event_box, child)
}

fn hit(event_box: &EventBox, x: i32, y: i32, child_hit: bool) -> String {
    match event_box.pick(x, y, child_hit) {
        Some(EventBoxHit::EventBox { x, y, .. }) => format!("box {x},{y}"),
        Some(EventBoxHit::Child { object, x, y }) => {
            format!("{} {x},{y}", object.widget_state().get_name())
        }
        None => "none".to_owned(),
    }
}

#[test]
fn event_box_geometry_handles_empty_and_negative_allocations_in_both_coordinate_spaces() {
    let (event_box, child) = shown_box(-10, -5);
    assert_eq!(
        placed(&child),
        "0,0 30x10",
        "a visible window localizes negative origins"
    );
    event_box.set_visible_window(false).unwrap();
    event_box
        .widget()
        .size_allocate(rect(-10, -5, 30, 10))
        .unwrap();
    assert_eq!(
        placed(&child),
        "-10,-5 30x10",
        "input-only keeps parent coordinates"
    );
    event_box.widget().size_allocate(rect(3, 4, 0, 0)).unwrap();
    assert_eq!(
        placed(&child),
        "3,4 1x1",
        "an empty allocation reaches the child as GTK's 1x1"
    );
    assert_eq!(hit(&event_box, 3, 4, true), "child 3,4");
    assert_eq!(hit(&event_box, 4, 4, true), "none", "half-open at 1x1");
    event_box.set_visible_window(true).unwrap();
    event_box.widget().size_allocate(rect(3, 4, 0, 0)).unwrap();
    assert_eq!(placed(&child), "0,0 1x1");
    event_box.widget().destroy();
}

#[test]
fn event_box_geometry_and_picking_follow_child_removal_readding_and_destroy() {
    let (event_box, child) = shown_box(50, 40);
    assert_eq!(
        hit(&event_box, 55, 45, true),
        "child 5,5",
        "GTK default below-child: an eligible direct child wins"
    );
    event_box.remove(&owned(&child)).unwrap();
    assert!(event_box.child().is_none());
    assert_eq!(
        hit(&event_box, 55, 45, true),
        "box 5,5",
        "without a child the box catches"
    );
    event_box
        .widget()
        .size_allocate(rect(50, 40, 30, 10))
        .unwrap();
    let again = leaf("again", 30, 10);
    event_box.add(&owned(&again)).unwrap();
    again.show().unwrap();
    event_box.set_above_child(false).unwrap();
    event_box
        .widget()
        .size_allocate(rect(60, 40, 30, 10))
        .unwrap();
    assert_eq!(placed(&again), "0,0 30x10");
    assert_eq!(hit(&event_box, 65, 45, true), "again 5,5");
    assert_eq!(
        hit(&event_box, 55, 45, true),
        "none",
        "the old origin is outside"
    );
    again.hide().unwrap();
    assert_eq!(
        hit(&event_box, 65, 45, true),
        "box 5,5",
        "a hidden child is not eligible"
    );
    event_box.widget().hide().unwrap();
    assert_eq!(
        hit(&event_box, 65, 45, true),
        "none",
        "a hidden box picks nothing"
    );
    event_box.widget().show().unwrap();
    event_box.widget().destroy();
    assert_eq!(
        hit(&event_box, 65, 45, true),
        "none",
        "a destroyed box picks nothing"
    );
    assert!(again.is_destroyed(), "the child dies with its box");
}

fn radios() -> (RadioButton, RadioButton) {
    let first = RadioButton::new("first");
    let second = RadioButton::new_from("second", &first).unwrap();
    first.widget().show().unwrap();
    second.widget().show().unwrap();
    (first, second)
}

#[test]
fn router_clicks_select_radios_once_and_keyboard_activation_reaches_the_focus() {
    let (first, second) = radios();
    assert!(
        first.is_active() && !second.is_active(),
        "the group leader starts active"
    );
    let router = InputRouter::new();
    let a = router.register_radio(&first, pixels(0, 0, 50, 20)).unwrap();
    let b = router
        .register_radio(&second, pixels(0, 20, 50, 20))
        .unwrap();
    assert_eq!(router.pointer_press(10, 30), Ok(InputOutcome::Captured(b)));
    assert_eq!(
        router.focused(),
        Some(b),
        "focus-on-click focuses the radio"
    );
    assert_eq!(router.pointer_release(10, 30), InputOutcome::Activated(b));
    assert!(
        second.is_active() && !first.is_active(),
        "the click moved the selection"
    );
    assert_eq!(router.pointer_press(10, 30), Ok(InputOutcome::Captured(b)));
    assert_eq!(router.pointer_release(10, 30), InputOutcome::Activated(b));
    assert!(second.is_active(), "clicking the active member keeps it");
    router.set_focus(Some(a)).unwrap();
    assert_eq!(
        router.key_activate(ActivationKey::Space),
        InputOutcome::Activated(a)
    );
    assert!(first.is_active() && !second.is_active());
    first.widget().destroy();
    second.widget().destroy();
}

#[test]
fn router_radio_presses_refuse_outside_bounds_duplicates_and_ineligible_targets() {
    let (first, second) = radios();
    let router = InputRouter::new();
    let b = router
        .register_radio(&second, pixels(0, 20, 50, 20))
        .unwrap();
    assert_eq!(router.pointer_press(100, 100), Ok(InputOutcome::Ignored));
    assert_eq!(router.pointer_press(10, 30), Ok(InputOutcome::Captured(b)));
    assert_eq!(
        router.pointer_press(10, 30),
        Err(InputError::CaptureAlreadyActive)
    );
    assert_eq!(router.pointer_move(200, 200), InputOutcome::Cancelled(b));
    assert_eq!(router.pointer_release(10, 30), InputOutcome::Ignored);
    assert!(!second.is_active(), "a cancelled press selects nothing");
    assert_eq!(router.pointer_press(10, 30), Ok(InputOutcome::Captured(b)));
    assert_eq!(router.pointer_release(200, 200), InputOutcome::Cancelled(b));
    second.widget().set_sensitive(false).unwrap();
    assert_eq!(
        router.pointer_press(10, 30),
        Ok(InputOutcome::Ignored),
        "insensitive radios are not hit"
    );
    assert!(first.is_active());
    first.widget().destroy();
    second.widget().destroy();
}

#[test]
fn router_radio_targets_are_weak_and_die_with_their_widgets() {
    let (first, second) = radios();
    let router = InputRouter::new();
    let b = router
        .register_radio(&second, pixels(0, 20, 50, 20))
        .unwrap();
    assert_eq!(router.pointer_press(10, 30), Ok(InputOutcome::Captured(b)));
    second.widget().destroy();
    assert_eq!(router.captured(), None, "destroy drops the capture");
    assert_eq!(router.pointer_release(10, 30), InputOutcome::Ignored);
    assert!(first.is_active(), "the destroyed member selected nothing");
    assert!(matches!(
        router.register_radio(&second, pixels(0, 0, 1, 1)),
        Err(InputError::UnavailableTarget)
    ));
    let third = RadioButton::new_from("third", &first).unwrap();
    third.widget().show().unwrap();
    let c = router
        .register_radio(&third, pixels(0, 40, 50, 20))
        .unwrap();
    let weak = third.downgrade();
    third.widget().destroy();
    drop(third);
    assert!(
        weak.upgrade().is_none(),
        "the router keeps no strong target"
    );
    assert_eq!(router.pointer_press(10, 50), Ok(InputOutcome::Ignored));
    assert!(router.unregister(c) && !router.unregister(c));
    first.widget().destroy();
}
