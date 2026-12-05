//! Module: hex_toolkit.tests.verify_hex.fb.deviations
//! Purpose: Record contracts that conflict with the crate's no-catch_unwind rule (callback panic
//! reports) or with GTK 3.24.52 (layout size caps, style parents limited to widget ancestry).
//! Created: 2026-12-02
//! Architecture: Ignored tests assert what each contract promises; they fail because HexTk
//! follows the crate rule or GTK (probe V/probes/fin-hex-b/limits.c). Passing companions pin
//! the GTK-faithful behaviour actually implemented.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::progress_bar::ProgressBar;
use hex_toolkit::stack::Stack;
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::panic::{AssertUnwindSafe, catch_unwind};

const PANIC_RULE: &str = "deviation: callback panics unwind; the crate forbids catch_unwind \
                          outside worker and waker boundaries (BRIEF crate rules, signal.rs)";

#[test]
#[ignore = "deviation: callback panics unwind; the crate forbids catch_unwind outside worker and \
            waker boundaries"]
fn progress_bar_forwarding_panics_are_reported_instead_of_unwinding() {
    let bar = ProgressBar::new();
    bar.connect_property_notify(|_| panic!("forwarded"));
    let result = catch_unwind(AssertUnwindSafe(|| bar.set_fraction(0.5)));
    assert!(result.is_ok(), "{PANIC_RULE}");
}

#[test]
#[ignore = "deviation: callback panics unwind; the crate forbids catch_unwind outside worker and \
            waker boundaries"]
fn stack_forwarder_panics_are_reported_separately() {
    let stack = Stack::new();
    stack.connect_changed(|_| panic!("forwarder"));
    let result = catch_unwind(AssertUnwindSafe(|| {
        stack.add_named(OwnedWidget::new(Label::new("a")), "a".to_owned())
    }));
    assert!(result.is_ok(), "{PANIC_RULE}");
}

#[test]
#[ignore = "deviation: callback panics unwind; the crate forbids catch_unwind outside worker and \
            waker boundaries"]
fn widget_box_callback_panics_are_reported_separately() {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.connect_changed(|_| panic!("box callback"));
    let result = catch_unwind(AssertUnwindSafe(|| row.set_spacing(3)));
    assert!(result.is_ok(), "{PANIC_RULE}");
}

#[test]
#[ignore = "deviation: callback panics unwind; the crate forbids catch_unwind outside worker and \
            waker boundaries"]
fn child_traversal_callback_panics_return_owned_payloads() {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.pack_start(OwnedWidget::new(Label::new("a")), false, false, 0)
        .unwrap();
    let owned = OwnedWidget::new(row);
    let result = catch_unwind(AssertUnwindSafe(|| owned.foreach(|_| panic!("visit"))));
    assert!(result.is_ok(), "{PANIC_RULE}");
}

#[test]
fn callback_panics_unwind_to_the_caller_as_the_crate_rule_requires() {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.pack_start(OwnedWidget::new(Label::new("a")), false, false, 0)
        .unwrap();
    let owned = OwnedWidget::new(row.clone());
    let visited = catch_unwind(AssertUnwindSafe(|| owned.foreach(|_| panic!("visit"))));
    assert!(visited.is_err(), "the traversal panic reaches its caller");
    assert_eq!(
        owned.children().unwrap().len(),
        1,
        "the traversal left the children intact"
    );
    row.set_spacing(2).unwrap();
}

#[test]
#[ignore = "deviation: GTK 3.24.52 lays out labels and entries of any size (probe limits.c: \
            300-line 6300-scalar label and 17000-scalar entry measure); the contract's caps would \
            refuse them"]
fn long_text_layouts_are_refused_above_the_contract_caps() {
    let text = "abcdefghijklmnopqrst\n".repeat(300);
    let label = Label::new(text);
    let request = label.horizontal_request(
        hex_toolkit::widget::LabelWidthMetrics {
            approximate_character_width: 7.0,
            approximate_digit_width: 7.0,
        },
        |_| Ok::<_, ()>(100.0),
    );
    assert!(
        request.is_err(),
        "the contract caps text layout at 4096 scalars / 16384 bytes / 256 lines"
    );
}

#[test]
#[ignore = "deviation: gtk_style_context_set_parent accepts the context of an unrelated widget \
            and of a free context (probe limits.c); the contract limits parents to immediate \
            widget ancestry"]
fn style_parents_must_match_immediate_widget_ancestry() {
    let a = Label::new("a");
    let b = Label::new("b");
    let context_a = a.widget().get_style_context().unwrap();
    let context_b = b.widget().get_style_context().unwrap();
    assert!(
        context_a.set_parent(Some(&context_b)).is_err(),
        "b is not a's container parent"
    );
}

#[test]
fn style_parents_follow_gtk_and_accept_unrelated_contexts_but_not_cycles() {
    let a = Label::new("a");
    let b = Label::new("b");
    let context_a = a.widget().get_style_context().unwrap();
    let context_b = b.widget().get_style_context().unwrap();
    context_a.set_parent(Some(&context_b)).unwrap();
    assert!(
        context_a
            .get_parent()
            .is_some_and(|parent| parent.id() == context_b.id())
    );
    let free = StyleContext::new_standalone().unwrap();
    free.set_parent(Some(&context_a)).unwrap();
    assert!(
        context_b.set_parent(Some(&free)).is_err(),
        "a parent cycle is still refused"
    );
}
