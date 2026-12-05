//! Module: hex_toolkit.tests.verify_hex.b4.misc
//! Purpose: Verify Calendar detail text pass-through (empty Some versus None, raw markup) and
//! provider life, and Fixed request/allocation boundaries and life.
//! Created: 2026-11-29
//! Architecture: Calendar details come from a recording provider; Fixed holds support leaves
//! and is allocated directly, so rectangles are its literal coordinate arithmetic.

use crate::hex_h07_support::{leaf, owned, placed, rect, width_of};
use hex_toolkit::calendar::Calendar;
use hex_toolkit::fixed::Fixed;
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn calendar_details_keep_empty_some_distinct_and_markup_raw_until_the_provider_goes() {
    let calendar = Calendar::new().unwrap();
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    calendar
        .set_detail_func(Some(Box::new(move |_, date| {
            counter.set(counter.get() + 1);
            match date.day % 3 {
                0 => None,
                1 => Some(String::new()),
                _ => Some("<b>due</b> &amp; more".to_owned()),
            }
        })))
        .unwrap();
    let details: Vec<_> = (0..42)
        .map(|cell| calendar.query_detail(cell).unwrap())
        .collect();
    assert!(details.iter().any(|detail| detail.as_deref() == Some("")));
    assert!(details.iter().any(Option::is_none));
    assert!(
        details
            .iter()
            .any(|detail| detail.as_deref() == Some("<b>due</b> &amp; more")),
        "markup is returned literally, never parsed"
    );
    assert_eq!(calls.get(), 42, "one provider call per query");
    assert!(
        calendar.widget().get_has_tooltip(),
        "a provider enables the tooltip intent"
    );
    calendar.set_detail_func(None).unwrap();
    assert_eq!(
        calendar.query_detail(0).unwrap(),
        None,
        "a cleared provider gives no detail"
    );
    assert!(!calendar.widget().get_has_tooltip());
    calendar.widget().destroy();
    assert!(
        calendar
            .set_detail_func(Some(Box::new(|_, _| Some("late".to_owned()))))
            .is_err(),
        "a destroyed calendar refuses a provider"
    );
    assert_eq!(calendar.query_detail(0).unwrap_or(None), None);
    assert_eq!(calls.get(), 42, "the retired provider never runs again");
}

#[test]
fn fixed_requests_use_signed_positions_and_allocations_follow_moves_until_destroy() {
    let fixed = Fixed::new();
    fixed.widget().show().unwrap();
    let (a, b) = (leaf("a", 10, 4), leaf("b", 20, 6));
    let id_a = fixed.put(&owned(&a), -15, -3).unwrap();
    assert_eq!(
        width_of(&fixed.widget()),
        (0, 0),
        "a child entirely left of the origin requests nothing (max of zero)"
    );
    let id_b = fixed.put(&owned(&b), i32::from(i16::MAX), 0).unwrap();
    let wide = width_of(&fixed.widget());
    assert_eq!(
        wide.0,
        i32::from(i16::MAX) + 20,
        "large positions add up exactly"
    );
    fixed.move_child(id_b, 7, 2).unwrap();
    fixed.widget().size_allocate(rect(100, 50, 30, 10)).unwrap();
    assert_eq!(
        placed(&a),
        "85,47 10x4",
        "negative offsets escape the parent"
    );
    assert_eq!(
        placed(&b),
        "107,52 20x6",
        "children keep their request even past the parent"
    );
    fixed.move_child(id_a, 0, 0).unwrap();
    fixed.widget().size_allocate(rect(0, 0, 30, 10)).unwrap();
    assert_eq!(placed(&a), "0,0 10x4");
    fixed.set_border_width(2).unwrap();
    assert_eq!(
        width_of(&fixed.widget()),
        (31, 31),
        "x + width + both borders"
    );
    fixed.widget().size_allocate(rect(0, 0, 40, 20)).unwrap();
    assert_eq!(
        placed(&b),
        "9,4 20x6",
        "the border offsets literal positions"
    );
    let body = fixed.remove(id_a).unwrap();
    assert!(body.widget_state().container_parent().is_none());
    assert!(
        fixed.move_child(id_a, 1, 1).is_err(),
        "a removed id is refused"
    );
    fixed.widget().destroy();
    assert!(b.is_destroyed(), "destruction destroys children");
    assert!(fixed.put(&owned(&leaf("late", 1, 1)), 0, 0).is_err());
    assert!(!a.is_destroyed(), "the removed child is independent");
}
