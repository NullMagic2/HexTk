//! Module: hex_toolkit.tests.verify_hex.fl.widgets
//! Purpose: Prove the Button relief revision and its exhaustion, the checked widget parent epoch
//! with callback-free parent captures, CSS prepared stop provenance, and tree-filter guards that
//! reject predicate work made obsolete by source mutation, recursion or unwinding.
//! Created: 2026-12-02
//! Architecture: Real Buttons, WidgetBoxes, Windows, computed CSS gradients and typed tree models
//! only; revision and epoch sequences are continued near their end through their forward-only
//! continuation methods. Predicates reach the filter through a weak handle set after creation.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::css::{CssImage, CssNode, CssState, CssStylesheet, resolve_css};
use hex_toolkit::css_image::{CssLinearGradient, CssStopOrigin};
use hex_toolkit::tree_model::{TreeModel, TreeRowSnapshot};
use hex_toolkit::tree_model_filter::{TreeFilterError, TreeModelFilter, WeakTreeModelFilter};
use hex_toolkit::widget::{
    Button, ButtonRelief, WidgetError, WidgetParentCapture, WidgetParentEpochError,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

const APPLICATION: u32 = 600;
const LINE: f64 = 100.0;
const MICRO: f64 = 1e6;

#[test]
fn relief_revisions_advance_before_callbacks_and_refuse_at_exhaustion() {
    let button = Button::new("b");
    assert_eq!(button.relief_revision(), 0);
    let log = Rc::new(RefCell::new(Vec::new()));
    let (sink, reader) = (log.clone(), button.clone());
    button
        .connect_relief_changed(move |change| {
            sink.borrow_mut().push((
                change.requested,
                change.previous_revision,
                change.revision,
                reader.relief_revision(),
            ))
        })
        .unwrap();
    let notifies = Rc::new(Cell::new(0));
    let counter = notifies.clone();
    button
        .widget()
        .connect_notify(Some("relief"), move |_| counter.set(counter.get() + 1));
    button.set_relief(ButtonRelief::None).unwrap();
    button.set_relief(ButtonRelief::Half).unwrap();
    button.set_relief(ButtonRelief::Half).unwrap();
    button.set_relief(ButtonRelief::Normal).unwrap();
    assert_eq!(
        log.borrow_mut().drain(..).collect::<Vec<_>>(),
        [
            (ButtonRelief::None, 0, 1, 1),
            (ButtonRelief::Half, 1, 2, 2),
            (ButtonRelief::Half, 2, 2, 2),
        ],
        "effective changes advance before callbacks; Half while Normal notifies without advancing"
    );
    assert_eq!(notifies.get(), 3);

    assert!(
        !button.continue_relief_revisions(1),
        "revisions never move back"
    );
    assert!(button.continue_relief_revisions(u64::MAX));
    assert_eq!(
        button.set_relief(ButtonRelief::None),
        Err(WidgetError::RevisionExhausted)
    );
    assert_eq!(
        button.relief(),
        ButtonRelief::Normal,
        "refused before any mutation"
    );
    assert_eq!(button.relief_revision(), u64::MAX);
    assert!(log.borrow().is_empty() && notifies.get() == 3);
    button.set_relief(ButtonRelief::Half).unwrap();
    assert_eq!(
        log.borrow_mut().drain(..).collect::<Vec<_>>(),
        [(ButtonRelief::Half, u64::MAX, u64::MAX, u64::MAX)],
        "an equal effective write still needs no revision"
    );
    button.widget().destroy();
    assert!(button.set_relief(ButtonRelief::None).is_err());
    assert_eq!(button.relief_revision(), u64::MAX);
}

#[test]
fn parent_epochs_detect_transient_reparenting_without_callbacks() {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column.widget().set_name(Some("column")).unwrap();
    let is_column = |parent: Option<hex_toolkit::widget::WidgetState>| {
        parent.and_then(|parent| parent.name()).as_deref() == Some("column")
    };
    let child = Button::new("child");
    let state = child.widget().clone();
    assert_eq!(state.parent_epoch(), 0);
    let orphan = WidgetParentCapture::capture(&state);
    assert!(orphan.parent().is_none() && orphan.check(&state).is_ok());
    let id = column
        .pack_start(OwnedWidget::new(child.clone()), false, false, 0)
        .unwrap();
    assert_eq!(state.parent_epoch(), 1);
    assert_eq!(
        orphan.check(&state),
        Err(WidgetParentEpochError::Reparented)
    );
    let packed = WidgetParentCapture::capture(&state);
    assert!(is_column(packed.parent()));
    column.remove(id).unwrap();
    column
        .pack_start(OwnedWidget::new(child.clone()), false, false, 0)
        .unwrap();
    assert!(is_column(state.container_parent()));
    assert_eq!(state.parent_epoch(), 3);
    assert_eq!(
        packed.check(&state),
        Err(WidgetParentEpochError::Reparented),
        "remove and re-add to the same parent is detected"
    );
    assert_eq!(packed.epoch(), 1);
    let current = WidgetParentCapture::capture(&state);
    assert!(current.check(&state).is_ok());

    let window = Window::new();
    let body = Button::new("body");
    let captured = WidgetParentCapture::capture(body.widget());
    window
        .set_child(Some(&OwnedWidget::new(body.clone())))
        .unwrap();
    window.set_child(None).unwrap();
    assert_eq!(body.widget().parent_epoch(), 2);
    assert!(body.widget().container_parent().is_none());
    assert_eq!(
        captured.check(body.widget()),
        Err(WidgetParentEpochError::Reparented),
        "back without a parent, still detected"
    );
    assert_eq!(
        current.check(body.widget()),
        Err(WidgetParentEpochError::Foreign)
    );
}

#[test]
fn parent_epochs_refuse_claims_without_headroom_and_captures_expire_with_their_widget() {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let child = Button::new("edge");
    let state = child.widget().clone();
    assert!(state.continue_parent_epochs(u64::MAX - 1));
    assert!(!state.continue_parent_epochs(5));
    assert!(
        column
            .pack_start(OwnedWidget::new(child.clone()), false, false, 0)
            .is_err()
    );
    assert!(state.container_parent().is_none());
    assert_eq!(
        state.parent_epoch(),
        u64::MAX - 1,
        "the refused claim changed nothing"
    );

    let fresh = Button::new("near");
    let near = fresh.widget().clone();
    assert!(near.continue_parent_epochs(u64::MAX - 2));
    let id = column
        .pack_start(OwnedWidget::new(fresh.clone()), false, false, 0)
        .unwrap();
    column.remove(id).unwrap();
    assert_eq!(
        near.parent_epoch(),
        u64::MAX,
        "a claim keeps headroom for its release"
    );
    assert!(
        column
            .pack_start(OwnedWidget::new(fresh.clone()), false, false, 0)
            .is_err()
    );

    let living = Button::new("living");
    column
        .pack_start(OwnedWidget::new(living.clone()), false, false, 0)
        .unwrap();
    let capture = WidgetParentCapture::capture(living.widget());
    living.widget().destroy();
    assert_eq!(
        capture.check(living.widget()),
        Err(WidgetParentEpochError::Expired)
    );
    let dropped = {
        let temporary = Button::new("temporary");
        WidgetParentCapture::capture(temporary.widget())
    };
    assert_eq!(dropped.check(&near), Err(WidgetParentEpochError::Expired));
    assert!(dropped.parent().is_none());
}

fn linear(css: &str) -> CssLinearGradient {
    let sheet = CssStylesheet::parse(css, APPLICATION).expect("stylesheet parses");
    let node = CssNode::new("button", None, &[], CssState::default()).unwrap();
    let computed = resolve_css(&[&sheet], &[node]).unwrap();
    match computed
        .background_image
        .expect("image")
        .first_image()
        .unwrap()
        .clone()
    {
        CssImage::Linear(linear) => linear,
        other => panic!("linear gradient expected: {other:?}"),
    }
}

fn layout(gradient: &CssLinearGradient, length: f64) -> Vec<(f64, CssStopOrigin)> {
    gradient
        .prepare_stops(length)
        .unwrap()
        .stops
        .iter()
        .map(|stop| ((stop.offset * MICRO).round() / MICRO, stop.origin))
        .collect()
}

#[test]
fn prepared_stops_name_their_source_or_synthetic_origin_and_keep_the_source_intact() {
    use CssStopOrigin::{EndCut, EndPadding, Source, StartPadding};
    let padded =
        linear("button { background-image: linear-gradient(to right, red 20%, blue 80%); }");
    let source = padded.stops().to_vec();
    let prepared = padded.prepare_stops(LINE).unwrap();
    assert_eq!(
        (prepared.start, prepared.end, prepared.repeating),
        (0.0, 1.0, false)
    );
    assert_eq!(
        layout(&padded, LINE),
        [
            (0.0, StartPadding),
            (0.2, Source(0)),
            (0.8, Source(1)),
            (1.0, EndPadding)
        ]
    );
    assert_eq!(
        prepared.stops[0].color, prepared.stops[1].color,
        "padding repeats the edge color"
    );
    assert_eq!(
        padded.stops(),
        source.as_slice(),
        "preparation never rewrites the source stops"
    );

    let cut = linear("button { background-image: linear-gradient(to right, red 0%, blue 150%); }");
    let stops = cut.prepare_stops(LINE).unwrap().stops;
    assert_eq!(stops.len(), 2);
    assert_eq!(
        stops[1].origin,
        EndCut {
            before: 0,
            after: 1
        }
    );
    assert_eq!(stops[1].offset, 1.0);
    assert_ne!(
        stops[1].color,
        cut.stops()[1].color,
        "the cut color is interpolated"
    );

    let repeating = linear(
        "button { background-image: repeating-linear-gradient(to right, red 10%, blue 30%); }",
    );
    let prepared = repeating.prepare_stops(LINE).unwrap();
    assert!(prepared.repeating);
    assert_eq!(
        (
            (prepared.start * MICRO).round() / MICRO,
            (prepared.end * MICRO).round() / MICRO
        ),
        (0.1, 0.3),
        "the span metadata stays separate from the stop offsets"
    );
    assert_eq!(
        layout(&repeating, LINE),
        [(0.0, Source(0)), (1.0, Source(1))]
    );

    let equal =
        linear("button { background-image: linear-gradient(to right, red 50%, blue 50%); }");
    assert_eq!(
        layout(&equal, LINE),
        [
            (0.0, StartPadding),
            (0.5, Source(0)),
            (0.5, Source(1)),
            (1.0, EndPadding)
        ]
    );
    let implicit =
        linear("button { background-image: linear-gradient(to right, red, lime, blue); }");
    assert_eq!(
        layout(&implicit, 0.0),
        [(0.0, Source(0)), (0.5, Source(1)), (1.0, Source(2))],
        "a zero-length line still places every source stop"
    );
}

fn names(filter: &TreeModelFilter<&'static str>) -> Vec<&'static str> {
    filter
        .snapshot()
        .unwrap()
        .rows()
        .iter()
        .map(|row| *row.source.value)
        .collect()
}

type Slot = Rc<RefCell<Option<WeakTreeModelFilter<&'static str>>>>;

#[test]
fn source_mutation_in_a_predicate_rejects_the_pass_until_a_complete_refilter() {
    let source = TreeModel::new();
    source.append(None, "a").unwrap();
    let b = source.append(None, "b").unwrap();
    source.append(None, "c").unwrap();
    let mutate = Rc::new(Cell::new(false));
    let (trigger, writer) = (mutate.clone(), source.clone());
    let filter = TreeModelFilter::new(&source, None, move |row: &TreeRowSnapshot<&'static str>| {
        if *row.value == "b" && trigger.replace(false) {
            writer.set(row.handle, "xb").unwrap();
        }
        !row.value.starts_with('x')
    })
    .unwrap();
    assert_eq!(names(&filter), ["a", "b", "c"]);
    let before = filter.cached_snapshot();
    mutate.set(true);
    assert_eq!(filter.refilter(), Err(TreeFilterError::Interrupted));
    assert!(filter.is_interrupted() && !filter.is_current());
    assert_eq!(filter.snapshot().err(), Some(TreeFilterError::Interrupted));
    let proxy_b = before.source_to_handle(b).unwrap();
    assert_eq!(
        filter.get(proxy_b).err(),
        Some(TreeFilterError::Interrupted)
    );
    assert_eq!(before.len(), 3, "the earlier projection stays historical");
    source.append(None, "d").unwrap();
    assert!(
        filter.is_interrupted(),
        "later source changes do not clear the rejection"
    );
    filter.refilter().unwrap();
    assert!(!filter.is_interrupted() && filter.is_current());
    assert_eq!(names(&filter), ["a", "c", "d"]);
}

#[test]
fn recursive_projection_and_unwinding_predicates_never_publish_false_mappings() {
    let source = TreeModel::new();
    source.append(None, "a").unwrap();
    source.append(None, "b").unwrap();
    let slot: Slot = Rc::new(RefCell::new(None));
    let attempts = Rc::new(RefCell::new(Vec::new()));
    let unwind = Rc::new(Cell::new(false));
    let (reader, log, panicking) = (slot.clone(), attempts.clone(), unwind.clone());
    let filter = TreeModelFilter::new(&source, None, move |row: &TreeRowSnapshot<&'static str>| {
        if let Some(filter) = reader
            .borrow()
            .as_ref()
            .and_then(WeakTreeModelFilter::upgrade)
        {
            log.borrow_mut()
                .push((filter.refilter().err(), filter.snapshot().err()));
        }
        if panicking.get() && *row.value == "b" {
            panic!("fin-last: predicate unwinds");
        }
        true
    })
    .unwrap();
    assert_eq!(names(&filter), ["a", "b"]);
    slot.replace(Some(filter.downgrade()));
    filter.refilter().unwrap();
    let seen = attempts.borrow_mut().drain(..).collect::<Vec<_>>();
    assert!(!seen.is_empty(), "the refilter called the predicate");
    assert!(seen.iter().all(|attempt| *attempt
        == (
            Some(TreeFilterError::Reentrant),
            Some(TreeFilterError::Reentrant)
        )));
    assert!(filter.is_current(), "refused recursion changed nothing");
    assert_eq!(names(&filter), ["a", "b"]);

    unwind.set(true);
    let unwound = catch_unwind(AssertUnwindSafe(|| filter.refilter()));
    assert!(unwound.is_err());
    assert!(filter.is_interrupted() && !filter.is_current());
    assert_eq!(filter.snapshot().err(), Some(TreeFilterError::Interrupted));
    assert_eq!(filter.cached_snapshot().len(), 2);
    unwind.set(false);
    filter.refilter().unwrap();
    assert_eq!(names(&filter), ["a", "b"]);
    slot.replace(None);
    drop(filter);
    source.append(None, "c").unwrap();
}
