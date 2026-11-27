//! Module: hex_toolkit.tests.verify_hex.h07.containers
//! Purpose: Verify the single-purpose containers: Fixed, Overlay, EventBox, Stack, Frame,
//! Revealer and Expander ownership, policy, layout and caller-clocked animation.
//! Created: 2026-11-18
//! Architecture: Each container holds support Leaf children; shared admission refusals come from
//! the support helper. Animations use explicit monotonic nanosecond frames, so every eased
//! position and selection is exact; geometry comes from size_allocate on real widgets.

use crate::hex_h07_support::{
    Log, assert_admission_refusals, leaf, owned, pixels, placed, rect, show, width_of,
};
use hex_toolkit::event_box::{EventBox, EventBoxError, EventBoxHit};
use hex_toolkit::expander::{Expander, ExpanderSlot};
use hex_toolkit::fixed::{Fixed, FixedError};
use hex_toolkit::frame::{
    AspectFramePolicy, Frame, FrameError, FrameLabelAlignment, FrameShadowType, FrameSlot,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::overlay::{Overlay, OverlayChildCapability, OverlayChildRole, OverlayError};
use hex_toolkit::revealer::{Revealer, RevealerError, RevealerTransitionType};
use hex_toolkit::stack::{Stack, StackError, StackTransitionType};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::{
    WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use hex_toolkit::widget_object::OwnedWidget;

const MS: u64 = 1_000_000;

fn shown(widget: &WidgetState) {
    widget.show().unwrap();
}

#[test]
fn fixed_children_sit_at_signed_literal_positions_without_rtl_mirroring() {
    let fixed = Fixed::new();
    shown(&fixed.widget());
    assert_admission_refusals(&OwnedWidget::new(fixed.clone()), |child| {
        fixed
            .put(child, 0, 0)
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    });
    let (a, b, hidden) = (leaf("a", 10, 4), leaf("b", 20, 6), leaf("hidden", 500, 500));
    let id_a = fixed.put(&owned(&a), -5, 2).unwrap();
    assert_eq!(fixed.child_position(id_a).unwrap(), (-5, 2));
    assert_eq!(
        width_of(&fixed.widget()),
        (5, 5),
        "a negative position shrinks the request"
    );
    let id_b = fixed.add(&owned(&b)).unwrap();
    assert_eq!(
        fixed.child_position(id_b).unwrap(),
        (0, 0),
        "add places at the origin"
    );
    let id_hidden = fixed.put(&owned(&hidden), 100, 100).unwrap();
    hidden.hide().unwrap();
    assert_eq!(
        width_of(&fixed.widget()),
        (20, 20),
        "hidden children add nothing"
    );
    fixed.move_child(id_b, 30, 1).unwrap();
    fixed.set_border_width(3).unwrap();
    assert_eq!(
        width_of(&fixed.widget()),
        (56, 56),
        "x plus width plus both borders"
    );
    fixed
        .widget()
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    fixed
        .widget()
        .size_allocate(rect(10, 20, 200, 100))
        .unwrap();
    assert_eq!(
        placed(&a),
        "8,25 10x4",
        "literal coordinates, never mirrored"
    );
    assert_eq!(placed(&b), "43,24 20x6");
    let body = fixed.remove(id_hidden).unwrap();
    assert!(body.widget_state().container_parent().is_none());
    assert!(!hidden.is_destroyed(), "removal returns the owned body");
    assert!(matches!(
        fixed.remove(id_hidden),
        Err(FixedError::MissingChild)
    ));
    assert!(matches!(
        Fixed::new().move_child(id_a, 0, 0),
        Err(FixedError::ForeignChild)
    ));
    b.destroy();
    assert_eq!(fixed.children().len(), 1, "a destroyed child leaves");
    fixed.widget().destroy();
    assert!(a.is_destroyed());
    assert!(fixed.put(&owned(&leaf("late", 1, 1)), 0, 0).is_err());
}

fn capability(id: hex_toolkit::overlay::OverlayChildId) -> OverlayChildCapability {
    OverlayChildCapability {
        id,
        mode: WidgetRequestMode::ConstantSize,
        direction: WidgetLayoutDirection::LeftToRight,
    }
}

#[test]
fn overlays_stack_in_order_reorder_like_gtk_and_pick_the_topmost_solid_child() {
    let overlay = Overlay::new();
    shown(&overlay.widget());
    assert_admission_refusals(&OwnedWidget::new(overlay.clone()), |child| {
        overlay
            .add_overlay(child)
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    });
    let main = leaf("main", 100, 60);
    let main_id = overlay.add(&owned(&main)).unwrap();
    assert!(matches!(
        overlay.add(&owned(&leaf("second main", 1, 1))),
        Err(OverlayError::MainOccupied)
    ));
    let ids: Vec<_> = ["x", "y", "z"]
        .iter()
        .map(|name| overlay.add_overlay(&owned(&leaf(name, 20, 10))).unwrap())
        .collect();
    let order = |overlay: &Overlay| -> Vec<String> {
        overlay
            .snapshot()
            .overlays()
            .iter()
            .map(|child| child.widget.get_name().to_string())
            .collect()
    };
    assert_eq!(overlay.child_index(main_id).unwrap(), -1);
    overlay.reorder_overlay(ids[0], 1).unwrap();
    assert_eq!(
        order(&overlay),
        ["x", "y", "z"],
        "forward to index 1 lands before y again"
    );
    overlay.reorder_overlay(ids[0], 2).unwrap();
    assert_eq!(order(&overlay), ["y", "x", "z"]);
    overlay.reorder_overlay(ids[0], 9).unwrap();
    assert_eq!(order(&overlay), ["y", "z", "x"], "out of range appends");
    overlay.reorder_overlay(main_id, 0).unwrap();
    assert_eq!(
        overlay.snapshot().main().unwrap().role,
        OverlayChildRole::Main
    );
    assert!(!overlay.overlay_pass_through(main_id).unwrap());
    overlay.set_overlay_pass_through(main_id, true).unwrap();
    assert!(
        !overlay.overlay_pass_through(main_id).unwrap(),
        "main writes are no-ops"
    );
    overlay.set_overlay_pass_through(ids[0], true).unwrap();
    let mut capabilities = vec![capability(main_id)];
    capabilities.extend(ids.iter().map(|id| capability(*id)));
    let geometry = overlay
        .allocate(
            pixels(0, 0, 100, 60),
            None,
            &capabilities,
            |query| {
                Ok(match (query.id == main_id, query.axis) {
                    (true, WidgetLayoutAxis::Horizontal) => RequestedSize::new(100, 100).unwrap(),
                    (true, WidgetLayoutAxis::Vertical) => RequestedSize::new(60, 60).unwrap(),
                    (false, WidgetLayoutAxis::Horizontal) => RequestedSize::new(20, 20).unwrap(),
                    (false, WidgetLayoutAxis::Vertical) => RequestedSize::new(10, 10).unwrap(),
                })
            },
            |_| Ok(None),
        )
        .unwrap();
    let pick = |x, y| {
        overlay
            .pick(&geometry, x, y)
            .unwrap()
            .map(|hit| hit.object.widget_state().get_name().to_string())
    };
    assert_eq!(
        pick(5, 5).as_deref(),
        Some("z"),
        "filling overlays cover the main child; pass-through x is skipped, z is on top"
    );
    let z = overlay.snapshot().overlays()[1].widget.clone();
    z.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End)
        .unwrap();
    z.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Start)
        .unwrap();
    let geometry = overlay
        .allocate(
            pixels(0, 0, 100, 60),
            None,
            &capabilities,
            |query| {
                Ok(if query.id == main_id {
                    RequestedSize::new(100, 100).unwrap()
                } else {
                    RequestedSize::new(20, 20).unwrap()
                })
            },
            |_| Ok(None),
        )
        .unwrap();
    let z_rect = geometry
        .children
        .iter()
        .find(|child| child.id == ids[2])
        .unwrap();
    assert_eq!(
        show(z_rect.dispatch),
        "80,0 20x20",
        "End/Start places top right"
    );
    assert_eq!(
        overlay.pick(&geometry, 85, 5).unwrap().map(|hit| hit.id),
        Some(ids[2])
    );
    assert_eq!(
        overlay.pick(&geometry, 99, 59).unwrap().map(|hit| hit.id),
        Some(ids[1]),
        "y still fills; z only covers its corner"
    );
    let body = overlay.remove(ids[1]).unwrap();
    assert!(body.widget_state().container_parent().is_none());
    assert!(matches!(
        overlay.remove(ids[1]),
        Err(OverlayError::MissingChild)
    ));
    overlay.widget().destroy();
    assert!(main.is_destroyed());
}

#[test]
fn event_boxes_hold_one_child_and_pick_the_box_or_the_child_by_policy() {
    let event_box = EventBox::new();
    shown(&event_box.widget());
    assert_admission_refusals(&OwnedWidget::new(event_box.clone()), |child| {
        event_box.add(child).map_err(|e| format!("{e:?}"))
    });
    assert!(
        event_box.visible_window() && !event_box.above_child(),
        "GTK defaults"
    );
    let child = leaf("child", 30, 10);
    event_box.add(&owned(&child)).unwrap();
    assert!(matches!(
        event_box.add(&owned(&leaf("other", 1, 1))),
        Err(EventBoxError::Occupied)
    ));
    let log = Log::default();
    let sink = log.clone();
    event_box.connect_changed(move |change| sink.push(format!("{:?}", change.kind)));
    event_box.set_above_child(false).unwrap();
    event_box.set_above_child(true).unwrap();
    event_box.set_above_child(true).unwrap();
    assert_eq!(
        log.take(),
        ["AboveChild"],
        "idempotent setters emit nothing"
    );
    event_box
        .widget()
        .size_allocate(rect(50, 40, 30, 10))
        .unwrap();
    assert_eq!(
        placed(&child),
        "0,0 30x10",
        "a visible window gives the child local origin"
    );
    let hit = |x, y, child_hit| match event_box.pick(x, y, child_hit) {
        Some(EventBoxHit::EventBox { x, y, .. }) => format!("box {x},{y}"),
        Some(EventBoxHit::Child { object, x, y }) => {
            format!("{} {x},{y}", object.widget_state().get_name())
        }
        None => "none".to_owned(),
    };
    assert_eq!(
        hit(55, 45, true),
        "box 5,5",
        "above-child: the box catches first"
    );
    event_box.set_above_child(false).unwrap();
    assert_eq!(
        hit(55, 45, true),
        "child 5,5",
        "below-child: a direct child hit wins"
    );
    assert_eq!(hit(55, 45, false), "box 5,5");
    assert_eq!(hit(80, 45, true), "none", "the right edge is excluded");
    event_box.set_visible_window(false).unwrap();
    event_box
        .widget()
        .size_allocate(rect(50, 40, 30, 10))
        .unwrap();
    assert_eq!(
        placed(&child),
        "50,40 30x10",
        "windowless boxes keep parent coordinates"
    );
    assert_eq!(hit(55, 45, true), "child 55,45");
    child.set_sensitive(false).unwrap();
    assert_eq!(
        hit(55, 45, true),
        "box 5,5",
        "an ineligible child is skipped"
    );
    event_box.widget().set_sensitive(false).unwrap();
    assert_eq!(hit(55, 45, true), "none");
    event_box.remove(&owned(&child)).unwrap();
    assert!(matches!(
        event_box.remove(&owned(&child)),
        Err(EventBoxError::MissingChild)
    ));
    assert!(child.container_parent().is_none() && !child.is_destroyed());
    event_box.widget().destroy();
}

fn stack_names(stack: &Stack) -> Vec<String> {
    stack
        .snapshot()
        .children
        .iter()
        .map(|child| child.widget.get_name().to_string())
        .collect()
}

#[test]
fn stacks_select_the_first_visible_page_and_fall_back_on_hide_and_removal() {
    let stack = Stack::new();
    shown(&stack.widget());
    assert_admission_refusals(&OwnedWidget::new(stack.clone()), |child| {
        stack
            .add(child.clone())
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    });
    let (a, b, c) = (leaf("a", 10, 10), leaf("b", 20, 5), leaf("c", 5, 30));
    a.hide().unwrap();
    let id_a = stack.add_named(owned(&a), "page".to_owned()).unwrap();
    assert_eq!(
        stack.visible_child().map(|child| child.id),
        None,
        "hidden pages are skipped"
    );
    let id_b = stack
        .add_titled(owned(&b), "page".to_owned(), "Bee".to_owned())
        .unwrap();
    let id_c = stack.add(owned(&c)).unwrap();
    assert_eq!(
        stack.visible_child().unwrap().id,
        id_b,
        "the first visible page is selected"
    );
    assert_eq!(
        stack.child_by_name("page").unwrap().id,
        id_a,
        "duplicate names resolve to the first match"
    );
    let log = Log::default();
    let sink = log.clone();
    stack.connect_property_notified(move |note| sink.push(format!("{:?}", note.property)));
    stack.set_visible_child(id_a).unwrap();
    assert_eq!(
        stack.visible_child().unwrap().id,
        id_b,
        "selecting a hidden page is a no-op"
    );
    stack.set_visible_child(id_c).unwrap();
    assert!(log.take().contains(&"VisibleChild".to_owned()));
    c.hide().unwrap();
    assert_eq!(
        stack.visible_child().unwrap().id,
        id_b,
        "hiding the visible page selects the first visible one"
    );
    stack.set_child_position(id_c, 0).unwrap();
    assert_eq!(stack_names(&stack), ["c", "a", "b"]);
    stack.set_child_position(id_c, -2).unwrap();
    assert_eq!(
        stack_names(&stack),
        ["a", "b", "c"],
        "negative positions append"
    );
    assert_eq!(stack.child_by_name("page").unwrap().id, id_a);
    assert_eq!(
        stack.set_visible_child_name("missing"),
        Err(StackError::MissingChild)
    );
    assert_eq!(stack.visible_child().unwrap().id, id_b);
    stack.set_homogeneous(true).unwrap();
    c.show().unwrap();
    assert_eq!(
        width_of(&stack.widget()),
        (20, 20),
        "homogeneous maxima over visible pages"
    );
    stack
        .set_axis_homogeneous(WidgetLayoutAxis::Horizontal, false)
        .unwrap();
    assert_eq!(
        width_of(&stack.widget()),
        (20, 20),
        "the visible page alone sizes it"
    );
    stack.remove(id_b).unwrap();
    assert!(!b.is_destroyed() && b.container_parent().is_none());
    assert_eq!(
        stack.visible_child().unwrap().id,
        id_c,
        "removing the visible page selects the first visible remaining page"
    );
    assert_eq!(stack.remove(id_b), Err(StackError::MissingChild));
    stack.widget().destroy();
    assert!(c.is_destroyed());
}

#[test]
fn stack_transitions_resolve_direction_and_advance_on_caller_frames() {
    let stack = Stack::new();
    shown(&stack.widget());
    let first = stack.add(owned(&leaf("first", 10, 10))).unwrap();
    let second = stack.add(owned(&leaf("second", 10, 10))).unwrap();
    stack.set_mapped(true).unwrap();
    stack
        .set_transition_type(StackTransitionType::SlideLeftRight)
        .unwrap();
    assert_eq!(stack.transition_duration(), 200, "GTK default duration");
    stack.set_visible_child(second).unwrap();
    let animation = stack.snapshot().animation.unwrap();
    assert_eq!(
        animation.transition,
        StackTransitionType::SlideLeft,
        "a later page slides left"
    );
    assert!(stack.transition_running());
    stack.advance_frame(1_000 * MS).unwrap();
    assert!(stack.snapshot().animation.unwrap().first_frame_skipped);
    assert_eq!(stack.snapshot().animation.unwrap().iteration, 0.0);
    stack.advance_frame(1_010 * MS).unwrap();
    stack.advance_frame(1_110 * MS).unwrap();
    assert_eq!(stack.snapshot().animation.unwrap().iteration, 0.5);
    assert_eq!(
        stack.advance_frame(1_100 * MS),
        Err(StackError::TimeWentBackwards)
    );
    stack.advance_frame(1_211 * MS).unwrap();
    assert!(!stack.transition_running(), "iteration past one finishes");
    assert_eq!(stack.snapshot().outgoing_child, None);
    stack
        .widget()
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    stack
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    stack.set_visible_child(first).unwrap();
    assert_eq!(
        stack.snapshot().animation.unwrap().transition,
        StackTransitionType::SlideLeft,
        "an earlier page slides right, mirrored to left in RTL"
    );
    stack.set_mapped(false).unwrap();
    stack.advance_frame(1_300 * MS).unwrap();
    assert!(
        !stack.transition_running(),
        "unmapping finishes the transition"
    );
    stack.widget().hide().unwrap();
    assert_eq!(stack.set_mapped(true), Err(StackError::CannotMapHidden));
    stack.widget().destroy();
}

#[test]
fn frames_own_content_and_title_slots_and_clamp_their_policies() {
    let frame = Frame::new(Some("Title")).unwrap();
    shown(&frame.widget());
    assert_eq!(frame.label().as_deref(), Some("Title"));
    let first_title = frame.get_label_widget().unwrap().widget_state();
    first_title.set_name(Some("first title")).unwrap();
    frame.set_label(Some("Other")).unwrap();
    // Holding the concrete body keeps the built-in title alive after replacement.
    let second_body = frame.get_label_widget().unwrap();
    let second_title = second_body.widget_state();
    assert_ne!(
        &*second_title.get_name(),
        "first title",
        "each literal title builds a fresh label"
    );
    assert!(second_title.is_visible());
    assert!(first_title.container_parent().is_none());
    assert_admission_refusals(&OwnedWidget::new(frame.clone()), |child| {
        frame
            .set_content(Some(child.clone()))
            .map_err(|e| format!("{e:?}"))
    });
    let content = leaf("content", 30, 20);
    frame.set_content(Some(owned(&content))).unwrap();
    let id = frame.child(FrameSlot::Content).unwrap().id;
    let custom = leaf("custom title", 12, 8);
    frame.set_label_widget(Some(owned(&custom))).unwrap();
    assert_eq!(
        frame.label(),
        None,
        "a custom title body has no literal text"
    );
    assert!(
        second_title.container_parent().is_none(),
        "the old title is detached"
    );
    assert!(
        !second_title.is_destroyed(),
        "the old title is not destroyed"
    );
    let alignment = FrameLabelAlignment::new(-1.0, 2.0).unwrap();
    assert_eq!(
        (alignment.x(), alignment.y()),
        (0.0, 1.0),
        "finite values clamp"
    );
    assert!(matches!(
        FrameLabelAlignment::new(f32::NAN, 0.0),
        Err(FrameError::NonfinitePolicy)
    ));
    frame.set_label_alignment(0.25, 0.5).unwrap();
    assert!(frame.set_label_alignment(f32::INFINITY, 0.5).is_err());
    assert_eq!(
        frame.label_alignment().x(),
        0.25,
        "a refused write keeps the old value"
    );
    assert_eq!(
        frame.shadow_type(),
        FrameShadowType::EtchedIn,
        "GTK default"
    );
    let log = Log::default();
    let sink = log.clone();
    frame.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    frame.set_shadow_type(FrameShadowType::In).unwrap();
    frame.set_shadow_type(FrameShadowType::In).unwrap();
    assert_eq!(log.take(), ["Shadow"]);
    let policy = AspectFramePolicy::new(0.5, 0.5, 1e9, false).unwrap();
    assert_eq!(
        policy.ratio(),
        10_000.0,
        "ratios clamp to GTK's stored domain"
    );
    frame.remove(id).unwrap();
    assert!(content.container_parent().is_none() && !content.is_destroyed());
    assert!(matches!(frame.remove(id), Err(FrameError::MissingChild)));
    frame.set_content(Some(owned(&content))).unwrap();
    frame.widget().destroy();
    assert!(content.is_destroyed() && custom.is_destroyed());
}

#[test]
fn revealers_ease_on_caller_frames_and_report_child_revealed_by_side() {
    let revealer = Revealer::new();
    shown(&revealer.widget());
    assert_admission_refusals(&OwnedWidget::new(revealer.clone()), |child| {
        revealer
            .set_child(Some(child.clone()))
            .map_err(|e| format!("{e:?}"))
    });
    let child = leaf("child", 40, 20);
    revealer.set_child(Some(owned(&child))).unwrap();
    assert_eq!(
        revealer.transition_type(),
        RevealerTransitionType::SlideDown
    );
    assert_eq!(revealer.transition_duration(), 250);
    assert!(
        !revealer.reveal_child() && !revealer.child_revealed(),
        "a finished conceal reports not revealed"
    );
    assert!(
        !child.is_child_visible(),
        "a concealed child is not child-visible"
    );
    revealer.set_reveal_child(true).unwrap();
    assert!(
        revealer.child_revealed() && child.is_child_visible(),
        "unmapped revealers jump to the target"
    );
    revealer.set_reveal_child(false).unwrap();
    revealer.set_mapped(true).unwrap();
    revealer.set_reveal_child(true).unwrap();
    assert!(revealer.snapshot().animation.is_some());
    assert!(
        !child.is_child_visible(),
        "a started animation changes no position until its first frame"
    );
    revealer.advance_frame(0).unwrap();
    assert_eq!(revealer.snapshot().position, 0.0, "the first frame anchors");
    assert!(child.is_child_visible(), "a nonzero target shows the child");
    revealer.advance_frame(125 * MS).unwrap();
    assert_eq!(
        revealer.snapshot().position,
        0.875,
        "cubic ease-out at half time"
    );
    assert!(!revealer.child_revealed());
    assert_eq!(
        revealer.advance_frame(100 * MS),
        Err(RevealerError::TimeWentBackwards)
    );
    revealer.set_transition_duration(1_000).unwrap();
    revealer.advance_frame(250 * MS).unwrap();
    let snapshot = revealer.snapshot();
    assert_eq!(snapshot.position, 1.0, "the captured duration is kept");
    assert!(
        snapshot.animation.is_some(),
        "an exact end keeps one more tick before completion"
    );
    assert!(revealer.child_revealed());
    revealer.advance_frame(260 * MS).unwrap();
    assert!(revealer.snapshot().animation.is_none());
    revealer.set_reveal_child(false).unwrap();
    revealer.advance_frame(300 * MS).unwrap();
    revealer.advance_frame(800 * MS).unwrap();
    assert!(
        revealer.snapshot().position > 0.0 && revealer.child_revealed(),
        "an unfinished conceal still reports revealed"
    );
    revealer.set_mapped(false).unwrap();
    assert_eq!(
        revealer.snapshot().position,
        0.0,
        "unmapping finishes at the target"
    );
    assert!(!child.is_child_visible());
    revealer
        .set_transition_type(RevealerTransitionType::None)
        .unwrap();
    revealer.set_mapped(true).unwrap();
    revealer.set_reveal_child(true).unwrap();
    assert!(
        revealer.snapshot().animation.is_none(),
        "None transitions jump"
    );
    revealer.widget().hide().unwrap();
    assert_eq!(
        revealer.set_mapped(true),
        Err(RevealerError::CannotMapHidden)
    );
    let id = revealer.child().unwrap().id;
    revealer.remove(id).unwrap();
    assert!(
        child.is_child_visible(),
        "a detached child gets child-visible back"
    );
    revealer.widget().destroy();
}

#[test]
fn expanders_gate_content_visibility_and_keep_deprecated_properties_stored() {
    let expander = Expander::new(Some("More")).unwrap();
    shown(&expander.widget());
    assert_eq!(expander.label().as_deref(), Some("More"));
    assert_admission_refusals(&OwnedWidget::new(expander.clone()), |child| {
        expander
            .set_child(ExpanderSlot::Content, Some(child.clone()))
            .map_err(|e| format!("{e:?}"))
    });
    let content = leaf("content", 30, 20);
    expander
        .set_child(ExpanderSlot::Content, Some(owned(&content)))
        .unwrap();
    assert!(!expander.expanded());
    assert!(!content.is_child_visible(), "collapsed content is gated");
    let log = Log::default();
    let (sink, watched) = (log.clone(), content.clone());
    expander.connect_changed(move |change| {
        sink.push(format!(
            "{:?} child-visible {}",
            change.kind,
            watched.is_child_visible()
        ))
    });
    let sink = log.clone();
    expander.connect_activate(move |_| sink.push("activate"));
    expander.activate().unwrap();
    assert!(expander.expanded());
    assert_eq!(
        log.take(),
        ["activate", "Expanded child-visible true"],
        "observers see the committed gate"
    );
    expander.set_spacing(12).unwrap();
    expander.set_label_fill(true).unwrap();
    let width = width_of(&expander.widget());
    expander.set_spacing(40).unwrap();
    assert_eq!(
        width_of(&expander.widget()),
        width,
        "spacing is stored without effect"
    );
    assert_eq!((expander.spacing(), expander.label_fill()), (40, true));
    expander.widget().set_sensitive(false).unwrap();
    assert!(
        expander.activate().is_err(),
        "insensitive expanders refuse activation"
    );
    assert!(expander.expanded());
    expander.widget().set_sensitive(true).unwrap();
    expander.set_expanded(false).unwrap();
    expander.set_child(ExpanderSlot::Content, None).unwrap();
    assert!(
        content.is_child_visible(),
        "detached content gets child-visible back"
    );
    assert!(content.container_parent().is_none() && !content.is_destroyed());
    let title = leaf("title", 10, 10);
    expander.set_label_widget(Some(owned(&title))).unwrap();
    assert_eq!(expander.label(), None);
    expander.widget().destroy();
    assert!(title.is_destroyed());
}
