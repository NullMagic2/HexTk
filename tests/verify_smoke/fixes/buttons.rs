//! Module: hex_toolkit.tests.verify_smoke.fixes.buttons
//! Purpose: Regression tests for the button group: ToggleButton, CheckButton, RadioButton and
//! MenuButton measure, allocate, draw and map through the Button class.
//! Created: 2026-11-17
//! Architecture: Each scenario packs its buttons in a vertical box inside the shared offscreen
//! host; a pinned stylesheet zeroes the button boxes and fixes the indicator node size, so the
//! requests are exact sums of the caption label and the CSS box as in GTK 3.24.

use crate::fixes::{Request, assert_allocated_inside};
use crate::fixture::{OffscreenHost, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::menu_button::MenuButton;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::widget::{Button, Label, ToggleButton, WidgetState, WidgetStateFlags};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Pinned indicator node extent of the stylesheet below.
const INDICATOR_WIDTH: i32 = 20;
const INDICATOR_HEIGHT: i32 = 18;
/// Button-like nodes lose their theme box; check and radio nodes take the pinned extent.
const PINNED_CSS: &str = "button, checkbutton, radiobutton { padding: 0; border-width: 0; \
     margin: 0; min-width: 0; min-height: 0; } \
     check, radio { min-width: 20px; min-height: 18px; padding: 0; border-width: 0; margin: 0; }";

fn pin_style(widget: &WidgetState) {
    let sheet = CssStylesheet::parse(PINNED_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    widget
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet));
}

/// A vertical box holding the shown, pinned buttons; the host maps it.
fn column(buttons: &[OwnedWidget]) -> OwnedWidget {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    for button in buttons {
        let widget = button.widget_state();
        pin_style(&widget);
        widget.show().unwrap();
        column.pack_start(button.clone(), false, false, 0).unwrap();
    }
    OwnedWidget::new(column)
}

fn caption(button: &Button) -> Label {
    button
        .caption_label()
        .expect("button keeps its caption label")
}

fn assert_mapped(widget: &WidgetState) {
    assert!(widget.get_realized(), "button realizes in the host");
    assert!(widget.get_mapped(), "button maps in the host");
}

#[test]
fn toggle_button_sizes_and_allocates_like_a_button() {
    on_scenario_stack(|| {
        let toggle = ToggleButton::new("Toggle");
        let button = Button::new("Toggle");
        let owned = column(&[
            OwnedWidget::new(toggle.clone()),
            OwnedWidget::new(button.clone()),
        ]);
        let host = OffscreenHost::new();
        host.map(&owned);
        assert_mapped(toggle.widget());
        let label = caption(&toggle.button());
        let request = Request::of(toggle.widget());
        assert!(
            request.is_non_zero(),
            "toggle requests its caption: {request:?}"
        );
        assert_eq!(
            request,
            Request::of(&label.widget()),
            "zero CSS box adds nothing"
        );
        assert_eq!(
            request,
            Request::of(button.widget()),
            "GtkToggleButton sizes as GtkButton"
        );
        assert_allocated_inside(&label.widget(), toggle.widget());
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn check_button_request_grows_with_its_indicator() {
    on_scenario_stack(|| {
        let check = CheckButton::new("Check");
        let owned = column(&[OwnedWidget::new(check.clone())]);
        let host = OffscreenHost::new();
        host.map(&owned);
        let widget = check.widget();
        assert_mapped(&widget);
        assert!(
            check.presentation().draw_indicator,
            "GTK draws the indicator by default"
        );
        let label = caption(&check.button());
        let caption_request = Request::of(&label.widget());
        let request = Request::of(&widget);
        assert!(request.is_non_zero(), "check requests a size: {request:?}");
        assert_eq!(
            request.width.minimum,
            caption_request.width.minimum + INDICATOR_WIDTH
        );
        assert_eq!(
            request.width.natural,
            caption_request.width.natural + INDICATOR_WIDTH
        );
        assert_eq!(
            request.height.minimum,
            caption_request.height.minimum.max(INDICATOR_HEIGHT)
        );
        assert_allocated_inside(&label.widget(), &widget);
        let allocation = widget.allocation();
        assert_eq!(
            label.widget().allocation().x,
            allocation.x + INDICATOR_WIDTH,
            "the caption follows the leading indicator"
        );
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn check_button_without_indicator_sizes_like_a_toggle_button() {
    on_scenario_stack(|| {
        let check = CheckButton::new("Same");
        let toggle = ToggleButton::new("Same");
        let owned = column(&[
            OwnedWidget::new(check.clone()),
            OwnedWidget::new(toggle.clone()),
        ]);
        let host = OffscreenHost::new();
        host.map(&owned);
        let widget = check.widget();
        let with_indicator = Request::of(&widget);
        check.set_draw_indicator(false).unwrap();
        let style = widget.get_style_context().unwrap();
        assert!(
            style.has_class("check"),
            "button.check node without indicator"
        );
        let without = Request::of(&widget);
        assert_eq!(without, Request::of(toggle.widget()), "button-like sizing");
        assert_eq!(
            without.width.minimum + INDICATOR_WIDTH,
            with_indicator.width.minimum
        );
        assert!(!check.is_active(), "draw-indicator leaves active alone");
        host.unmap_and_destroy(&owned);
        let check = CheckButton::new("Again");
        check.set_draw_indicator(false).unwrap();
        check.set_draw_indicator(true).unwrap();
        let style = check.widget().get_style_context().unwrap();
        assert!(
            !style.has_class("check"),
            "indicator restores the checkbutton node"
        );
    });
}

#[test]
fn radio_buttons_measure_their_indicator_and_keep_their_group() {
    on_scenario_stack(|| {
        let first = RadioButton::new("One");
        let second = RadioButton::new_from("Two", &first).unwrap();
        let owned = column(&[
            OwnedWidget::new(first.clone()),
            OwnedWidget::new(second.clone()),
        ]);
        let host = OffscreenHost::new();
        host.map(&owned);
        assert_mapped(&first.widget());
        assert_mapped(&second.widget());
        for radio in [&first, &second] {
            let label = caption(&radio.button());
            let request = Request::of(&radio.widget());
            assert_eq!(
                request.width.minimum,
                Request::of(&label.widget()).width.minimum + INDICATOR_WIDTH
            );
            assert!(request.height.minimum >= INDICATOR_HEIGHT);
            assert_allocated_inside(&label.widget(), &radio.widget());
        }
        let toggles = Rc::new(Cell::new(0));
        let sink = toggles.clone();
        first
            .connect_toggled(move |_| sink.set(sink.get() + 1))
            .unwrap();
        assert!(
            first.is_active() && !second.is_active(),
            "group head stays active"
        );
        second.set_active(true).unwrap();
        assert!(
            !first.is_active() && second.is_active(),
            "exclusive selection"
        );
        assert_eq!(toggles.get(), 1, "the deselected member emits toggled once");
        second.set_draw_indicator(false).unwrap();
        let style = second.widget().get_style_context().unwrap();
        assert!(
            style.has_class("radio"),
            "button.radio node without indicator"
        );
        let label = caption(&second.button());
        assert_eq!(
            Request::of(&second.widget()).width,
            Request::of(&label.widget()).width,
            "indicatorless radio sizes as its caption inside a zero button box"
        );
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn menu_button_sizes_from_its_arrow_or_caption() {
    on_scenario_stack(|| {
        let arrow = MenuButton::new();
        let captioned = MenuButton::new();
        captioned.set_caption("Menu").unwrap();
        let owned = column(&[
            OwnedWidget::new(arrow.clone()),
            OwnedWidget::new(captioned.clone()),
        ]);
        let host = OffscreenHost::new();
        host.map(&owned);
        assert_mapped(&arrow.widget());
        assert_mapped(&captioned.widget());
        let image = arrow.arrow_image().expect("default arrow image child");
        let request = Request::of(&arrow.widget());
        assert!(
            request.is_non_zero(),
            "menu button requests its arrow: {request:?}"
        );
        assert_eq!(
            request,
            Request::of(&image.widget()),
            "zero box around the arrow"
        );
        assert_allocated_inside(&image.widget(), &arrow.widget());
        let label = caption(&captioned.body().button());
        assert_eq!(
            Request::of(&captioned.widget()),
            Request::of(&label.widget()),
            "a caption replaces the arrow as the sized child"
        );
        assert_allocated_inside(&label.widget(), &captioned.widget());
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn toggle_and_check_activation_survive_the_class() {
    on_scenario_stack(|| {
        let toggle = ToggleButton::new("Toggle");
        let check = CheckButton::new("Check");
        let owned = column(&[
            OwnedWidget::new(toggle.clone()),
            OwnedWidget::new(check.clone()),
        ]);
        let host = OffscreenHost::new();
        host.map(&owned);
        let toggled = Rc::new(Cell::new(0));
        let clicked = Rc::new(Cell::new(0));
        let sink = toggled.clone();
        toggle
            .connect_toggled(move |_| sink.set(sink.get() + 1))
            .unwrap();
        let sink = clicked.clone();
        toggle
            .connect_clicked(move |_| sink.set(sink.get() + 1))
            .unwrap();
        toggle.set_active(true).unwrap();
        assert!(toggle.is_active());
        assert!(
            toggle
                .widget()
                .get_state_flags()
                .contains(WidgetStateFlags::CHECKED)
        );
        toggle.activate().unwrap();
        assert!(!toggle.is_active(), "activation toggles back");
        assert_eq!((toggled.get(), clicked.get()), (2, 2));
        let check_toggled = Rc::new(Cell::new(0));
        let sink = check_toggled.clone();
        check
            .connect_toggled(move |_| sink.set(sink.get() + 1))
            .unwrap();
        check.set_inconsistent(true).unwrap();
        check.set_active(true).unwrap();
        assert!(check.is_active() && check.presentation().inconsistent);
        assert_eq!(check_toggled.get(), 1);
        host.unmap_and_destroy(&owned);
    });
}
