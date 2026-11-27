//! Module: hex_toolkit.tests.verify_smoke.s04.containers
//! Purpose: Smoke Paned, HPaned, VPaned and Overlay.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle with labels as children;
//! notify names come from the widget notify signal and from each class's own notification or
//! change signal.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::overlay::{Overlay, OverlayChangeKind};
use hex_toolkit::paned::{Paned, PanedError, PanedProperty, PanedPropertyValue, PanedSlot};
use hex_toolkit::range::RangeAction;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const DIVIDER_POSITION: i32 = 40;
const OVERLAY_BORDER: u16 = 3;
const OVERLAY_PLACEMENT: (i64, i64, u32, u32) = (1, 2, 10, 8);

fn label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn shown(object: impl WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

fn paned_name(property: PanedProperty) -> &'static str {
    match property {
        PanedProperty::MaximumPosition => "max-position",
        PanedProperty::MinimumPosition => "min-position",
        PanedProperty::Position => "position",
        PanedProperty::PositionSet => "position-set",
        PanedProperty::WideHandle => "wide-handle",
    }
}

#[test]
fn paned_constructors_and_defaults() {
    on_scenario_stack(|| {
        let generic = Paned::new(WidgetLayoutAxis::Vertical);
        let horizontal = Paned::horizontal();
        let vertical = Paned::vertical();
        assert_eq!(generic.orientation(), WidgetLayoutAxis::Vertical);
        assert_eq!(horizontal.orientation(), WidgetLayoutAxis::Horizontal);
        assert_eq!(vertical.orientation(), WidgetLayoutAxis::Vertical);
        let type_name = |paned: &Paned| paned.widget().style_class().get_type_name();
        assert_eq!(type_name(&generic), "GtkPaned");
        assert_eq!(type_name(&horizontal), "GtkHPaned");
        assert_eq!(type_name(&vertical), "GtkVPaned");
        for paned in [&generic, &horizontal, &vertical] {
            assert_eq!(paned.position(), 0);
            assert!(!paned.wide_handle());
            assert!(paned.child(PanedSlot::First).is_none());
            assert!(paned.child(PanedSlot::Second).is_none());
            assert!(
                paned.get_handle_window().is_none(),
                "no window before realize"
            );
            assert_eq!(
                paned.property(PanedProperty::PositionSet),
                PanedPropertyValue::Bool(false)
            );
            assert_eq!(
                paned.property(PanedProperty::MinimumPosition),
                PanedPropertyValue::Position(0)
            );
            assert_eq!(
                paned.property(PanedProperty::MaximumPosition),
                PanedPropertyValue::Position(i32::MAX)
            );
            assert!(paned.widget().can_focus(), "GtkPaned is focusable");
        }
        for paned in [horizontal, vertical] {
            paned.add_first(label("one")).unwrap();
            paned.add_second(label("two")).unwrap();
            OffscreenHost::cycle(&shown(paned.clone()));
            assert!(
                paned.child(PanedSlot::First).is_none(),
                "destroy drops children"
            );
        }
    });
}

#[test]
fn paned_properties_children_and_lifecycle() {
    on_scenario_stack(|| {
        let paned = Paned::horizontal();
        let log = NameLog::watch_widget(&paned.widget());
        let typed = NameLog::default();
        let sink = typed.clone();
        paned.connect_property_notify(move |change| sink.push(paned_name(change.property)));
        for _ in 0..2 {
            paned.set_position(DIVIDER_POSITION).unwrap();
            paned.set_wide_handle(true).unwrap();
        }
        assert_eq!(paned.position(), DIVIDER_POSITION);
        assert!(paned.wide_handle());
        for name in ["position", "position-set", "wide-handle"] {
            assert_eq!(log.count(name), 1, "{name}");
            assert_eq!(typed.count(name), 1, "typed {name}");
        }
        assert_eq!(
            paned.property(PanedProperty::PositionSet),
            PanedPropertyValue::Bool(true)
        );
        paned.set_position(-1).unwrap();
        assert_eq!(paned.position(), DIVIDER_POSITION, "negative only unsets");
        assert_eq!(
            paned.property(PanedProperty::PositionSet),
            PanedPropertyValue::Bool(false)
        );
        assert_eq!(log.count("position-set"), 2);
        assert_eq!(log.count("position"), 1);
        paned
            .set_property(PanedProperty::PositionSet, PanedPropertyValue::Bool(true))
            .unwrap();
        assert_eq!(log.count("position-set"), 3);
        assert!(matches!(
            paned.set_property(
                PanedProperty::MaximumPosition,
                PanedPropertyValue::Position(1)
            ),
            Err(PanedError::ReadOnlyProperty)
        ));
        assert!(matches!(
            paned.set_property(PanedProperty::WideHandle, PanedPropertyValue::Position(1)),
            Err(PanedError::WrongProperty)
        ));

        let first = label("first");
        let first_id = paned.pack_first(first.clone(), true, false).unwrap();
        let policy = paned.child(PanedSlot::First).unwrap().policy;
        assert!(policy.resize && !policy.shrink);
        assert!(
            paned
                .child(PanedSlot::First)
                .is_some_and(|child| same_widget(&child.widget, &first.widget_state()))
        );
        assert!(matches!(
            paned.add_first(label("again")),
            Err(PanedError::OccupiedSlot)
        ));
        paned.remove(first_id).unwrap();
        assert!(paned.child(PanedSlot::First).is_none());
        assert!(
            matches!(paned.remove(first_id), Err(_)),
            "an id is removed once"
        );
        paned.add_first(label("first")).unwrap();
        let second_id = paned.add_second(label("second")).unwrap();
        let policy = paned.child(PanedSlot::Second).unwrap().policy;
        assert!(policy.resize && policy.shrink, "add2 is resize and shrink");

        let moves = Rc::new(Cell::new(0));
        let counter = moves.clone();
        paned.connect_move_handle(move |_| {
            counter.set(counter.get() + 1);
            false
        });
        assert!(
            !paned.move_handle(RangeAction::Start).unwrap(),
            "needs focus"
        );
        assert_eq!(moves.get(), 1);

        let host = OffscreenHost::new();
        let owned = shown(paned.clone());
        host.map(&owned);
        assert!(matches!(
            paned.property(PanedProperty::MaximumPosition),
            PanedPropertyValue::Position(max) if max < i32::MAX
        ));
        paned.remove(second_id).unwrap();
        assert!(paned.child(PanedSlot::Second).is_none());
        host.unmap_and_destroy(&owned);
        assert!(paned.get_handle_window().is_none());
        assert!(paned.wide_handle(), "getters after destroy");
        assert!(paned.set_position(1).is_err());
    });
}

#[test]
fn overlay_children_pass_through_and_lifecycle() {
    on_scenario_stack(|| {
        let overlay = Overlay::new();
        assert!(overlay.snapshot().children.is_empty());
        assert!(overlay.snapshot().main().is_none());
        assert_eq!(overlay.border_width(), 0);

        let changes = Rc::new(RefCell::new(Vec::new()));
        let sink = changes.clone();
        overlay.connect_changed(move |kind| sink.borrow_mut().push(*kind));
        let main = label("main");
        let main_id = overlay.add(&main).unwrap();
        assert!(
            overlay.add(&label("second main")).is_err(),
            "one main child"
        );
        let top = label("top");
        let top_id = overlay.add_overlay(&top).unwrap();
        let upper = label("upper");
        let upper_id = overlay.add_overlay(&upper).unwrap();
        assert_eq!(overlay.child_index(main_id).unwrap(), -1);
        assert_eq!(overlay.child_index(top_id).unwrap(), 0);
        assert_eq!(overlay.child_index(upper_id).unwrap(), 1);
        assert_eq!(overlay.snapshot().overlays().len(), 2);

        assert!(!overlay.overlay_pass_through(top_id).unwrap());
        let child_log = NameLog::default();
        let sink = child_log.clone();
        top.widget_state()
            .connect_child_notify(move |change| sink.push(&change.property))
            .unwrap();
        for _ in 0..2 {
            overlay.set_overlay_pass_through(top_id, true).unwrap();
        }
        assert!(overlay.overlay_pass_through(top_id).unwrap());
        // GTK 3.24 (gtk-k09 probe bins): an equal pass-through write child-notifies again.
        assert_eq!(child_log.count("pass-through"), 2);
        overlay.set_overlay_pass_through(main_id, true).unwrap();
        assert!(
            !overlay.overlay_pass_through(main_id).unwrap(),
            "main never passes"
        );
        let passes = changes
            .borrow()
            .iter()
            .filter(|kind| matches!(kind, OverlayChangeKind::PassThrough(_)))
            .count();
        assert_eq!(passes, 1);

        overlay.reorder_overlay(top_id, -1).unwrap();
        assert_eq!(overlay.child_index(top_id).unwrap(), 1, "negative appends");
        assert_eq!(overlay.child_index(upper_id).unwrap(), 0);
        assert!(child_log.count("index") >= 1);
        overlay.reorder_overlay(main_id, 0).unwrap();
        assert_eq!(
            overlay.child_index(main_id).unwrap(),
            -1,
            "main is not reordered"
        );

        let log = NameLog::watch_widget(&overlay.widget());
        overlay.set_border_width(OVERLAY_BORDER).unwrap();
        overlay.set_border_width(OVERLAY_BORDER).unwrap();
        assert_eq!(overlay.border_width(), OVERLAY_BORDER);
        assert_eq!(log.count("border-width"), 1);

        let removed = overlay.remove(upper_id).unwrap();
        assert!(same_widget(&removed.widget_state(), &upper.widget_state()));
        assert!(overlay.remove(upper_id).is_err(), "an id is removed once");
        assert_eq!(overlay.child_index(top_id).unwrap(), 0);

        let placements = Rc::new(Cell::new(0));
        let counter = placements.clone();
        overlay.connect_get_child_position(move |_| {
            counter.set(counter.get() + 1);
            let (x, y, width, height) = OVERLAY_PLACEMENT;
            Ok(Some(PixelRect::new(x, y, width, height).unwrap()))
        });
        let host = OffscreenHost::new();
        let owned = shown(overlay.clone());
        host.map(&owned);
        assert!(placements.get() >= 1, "allocation asks get-child-position");
        let allocation = top.widget_state().allocation();
        assert_eq!(allocation.width, OVERLAY_PLACEMENT.2 as i32);
        assert_eq!(allocation.height, OVERLAY_PLACEMENT.3 as i32);
        host.unmap_and_destroy(&owned);
        assert!(
            overlay.snapshot().children.is_empty(),
            "destroy drops children"
        );
        assert_eq!(
            overlay.border_width(),
            OVERLAY_BORDER,
            "getters after destroy"
        );
        assert!(overlay.add_overlay(&label("late")).is_err());
    });
}
