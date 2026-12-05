//! Module: hex_toolkit.tests.verify_hex.fb.measure
//! Purpose: Verify the dirty guards of Paned, Grid and size-group measurement (transient and
//! reverted changes inside providers, explicit invalidation, weak owners) and the Paned
//! provider-call bound.
//! Created: 2026-12-02
//! Architecture: Support leaves sit in real containers; recording providers change and restore
//! container or child state mid-operation, then the guarded result is compared with the
//! unguarded one, which keeps its established behaviour.

use crate::hex_h07_support::{leaf, owned, pixels};
use hex_toolkit::grid::{Grid, GridAttachment, GridAxis, GridChildId};
use hex_toolkit::grid_layout::GridLayoutDirection;
use hex_toolkit::grid_measure::{
    GridChildMeasureSpec, GridChildMeasurement, GridMeasureContext, GridMeasureError,
    GridMeasureQuery, GridRequestMode,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::paned::{Paned, PanedChildId};
use hex_toolkit::paned_measure::{
    MAX_PANED_PROVIDER_CALLS, PanedChildMeasureSpec, PanedMeasureContext, PanedMeasureError,
    PanedMeasureQuery,
};
use hex_toolkit::size_group::{
    SizeGroupError, SizeGroupMeasureQuery, SizeGroupMode, SizeGroupRegistry, SizeGroupRequest,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use std::cell::Cell;

const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn paned_spec(id: PanedChildId, mode: WidgetRequestMode) -> PanedChildMeasureSpec {
    PanedChildMeasureSpec {
        id,
        mode,
        direction: LTR,
    }
}

fn grid_spec(id: GridChildId) -> GridChildMeasureSpec {
    GridChildMeasureSpec {
        id,
        mode: GridRequestMode::ConstantSize,
        horizontal_expand: false,
        vertical_expand: false,
        direction: LTR,
    }
}

fn two_panes() -> (Paned, PanedMeasureContext, hex_toolkit::widget::WidgetState) {
    let paned = Paned::new(H);
    paned.widget().show().unwrap();
    let a = leaf("a", 1, 1);
    let b = leaf("b", 1, 1);
    let first = paned.add_first(owned(&a)).unwrap();
    let second = paned.add_second(owned(&b)).unwrap();
    let context = PanedMeasureContext::new(
        &paned,
        &[
            paned_spec(first, WidgetRequestMode::HeightForWidth),
            paned_spec(second, WidgetRequestMode::HeightForWidth),
        ],
        LTR,
    )
    .unwrap();
    (paned, context, a)
}

fn fixed(_: &PanedMeasureQuery) -> Result<RequestedSize, PanedMeasureError> {
    Ok(sizes(10, 20))
}

#[test]
fn paned_operations_count_provider_calls_under_the_eighteen_call_bound() {
    let (paned, context, _) = two_panes();
    assert_eq!(context.provider_calls(), 0);
    context.measure(H, None, &mut fixed).unwrap();
    let main = context.provider_calls();
    assert!(main > 0 && main <= MAX_PANED_PROVIDER_CALLS, "{main}");
    context.measure(V, Some(300), &mut fixed).unwrap();
    let cross = context.provider_calls();
    assert!(cross > 0 && cross <= MAX_PANED_PROVIDER_CALLS, "{cross}");
    context.allocate(pixels(0, 0, 300, 40), &mut fixed).unwrap();
    assert!(context.provider_calls() <= MAX_PANED_PROVIDER_CALLS);
    let failing = |_: &PanedMeasureQuery| -> Result<RequestedSize, PanedMeasureError> {
        Err(PanedMeasureError::CallbackRejected("no".into()))
    };
    assert!(matches!(
        context.measure(H, None, &mut { failing }),
        Err(PanedMeasureError::CallbackRejected(_))
    ));
    assert_eq!(
        context.provider_calls(),
        1,
        "each operation counts from zero"
    );
    assert!(matches!(
        context.measure(H, Some(u32::MAX), &mut fixed),
        Err(PanedMeasureError::ArithmeticOverflow)
    ));
    drop(paned);
    assert!(matches!(
        context.measure(H, None, &mut fixed),
        Err(PanedMeasureError::Expired)
    ));
    assert_eq!(
        context.provider_calls(),
        0,
        "an expired paned makes no call"
    );
}

#[test]
fn guarded_paned_operations_reject_transient_and_reverted_changes_and_invalidation() {
    let (paned, context, a) = two_panes();
    let plain = context.measure_current(H, None, &mut fixed).unwrap();
    assert_eq!(plain, context.measure(H, None, &mut fixed).unwrap());
    let once = Cell::new(true);
    let mut reverting = |query: &PanedMeasureQuery| {
        if once.replace(false) {
            a.set_size_request(40, -1).unwrap();
            a.set_size_request(-1, -1).unwrap();
        }
        fixed(query)
    };
    assert!(matches!(
        context.measure_current(H, None, &mut reverting),
        Err(PanedMeasureError::Obsolete)
    ));
    let weak = paned.downgrade();
    let once = Cell::new(true);
    let mut moving = |query: &PanedMeasureQuery| {
        if let (true, Some(paned)) = (once.replace(false), weak.upgrade()) {
            paned.set_position(30).unwrap();
        }
        fixed(query)
    };
    assert!(matches!(
        context.allocate_current(pixels(0, 0, 300, 40), &mut moving),
        Err(PanedMeasureError::Obsolete)
    ));
    assert_eq!(paned.position(), 30, "the provider's own edit stays");
    let mut invalidating = |query: &PanedMeasureQuery| {
        context.invalidate();
        fixed(query)
    };
    assert!(matches!(
        context.measure_current(H, None, &mut invalidating),
        Err(PanedMeasureError::Obsolete)
    ));
    context.invalidate();
    assert!(
        context.measure_current(H, None, &mut fixed).is_ok(),
        "invalidation between operations does not poison the next one"
    );
    assert!(
        context
            .allocate_current(pixels(0, 0, 300, 40), &mut fixed)
            .is_ok()
    );
}

#[test]
fn grid_captures_latch_structural_and_property_changes_and_refuse_obsolete_results() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let a = leaf("a", 1, 1);
    let id_a = grid
        .attach(a.clone(), GridAttachment::new(0, 0, 1, 1).unwrap())
        .unwrap();
    let id_b = grid
        .attach(leaf("b", 1, 1), GridAttachment::new(1, 0, 1, 1).unwrap())
        .unwrap();
    let context = GridMeasureContext::new(
        &grid,
        &[grid_spec(id_a), grid_spec(id_b)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    let mut provider = |_: &GridMeasureQuery| -> Result<GridChildMeasurement, GridMeasureError> {
        Ok(GridChildMeasurement {
            size: sizes(10, 20),
            baselines: None,
        })
    };
    assert!(!context.is_obsolete());
    let width = context
        .measure_current(GridAxis::Columns, None, None, &mut provider)
        .unwrap();
    assert_eq!((width.size.minimum(), width.size.natural()), (20, 40));
    let mutating = grid.clone();
    let once = Cell::new(true);
    let mut reverting = |query: &GridMeasureQuery| {
        if once.replace(false) {
            mutating.set_column_spacing(5).unwrap();
            mutating.set_column_spacing(0).unwrap();
        }
        provider(query)
    };
    assert!(matches!(
        context.measure_current(GridAxis::Columns, None, None, &mut reverting),
        Err(GridMeasureError::Obsolete)
    ));
    assert!(context.is_obsolete(), "the latch stays set");
    assert!(
        context
            .measure(GridAxis::Columns, None, None, &mut provider)
            .is_ok(),
        "the unguarded operation keeps measuring its captured structure"
    );
    let fresh = GridMeasureContext::new(
        &grid,
        &[grid_spec(id_a), grid_spec(id_b)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    a.set_size_request(5, -1).unwrap();
    assert!(matches!(
        fresh.allocate_current(pixels(0, 0, 40, 10), None, &mut provider),
        Err(GridMeasureError::Obsolete)
    ));
    let last = GridMeasureContext::new(
        &grid,
        &[grid_spec(id_a), grid_spec(id_b)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    assert!(!last.is_obsolete());
    grid.widget().destroy();
    assert!(
        last.is_obsolete(),
        "a destroyed grid makes the capture obsolete"
    );
    drop(last);
}

#[test]
fn guarded_size_group_measurement_rejects_reverted_peer_or_registry_changes() {
    let registry = SizeGroupRegistry::new();
    let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
    let column = WidgetBox::new(hex_toolkit::box_layout::BoxOrientation::Vertical, 0);
    column.widget().show().unwrap();
    let a = leaf("a", 1, 1);
    let b = leaf("b", 1, 1);
    column.pack_start(owned(&a), false, false, 0).unwrap();
    column.pack_start(owned(&b), false, false, 0).unwrap();
    let id_a = group.add_widget(&a).unwrap();
    group.add_widget(&b).unwrap();
    let mut widths = |_: &SizeGroupMeasureQuery| -> Result<SizeGroupRequest, SizeGroupError> {
        Ok(SizeGroupRequest {
            size: sizes(10, 20),
            baselines: None,
        })
    };
    let measured = registry
        .measure_current(id_a, H, None, &mut widths)
        .unwrap();
    assert_eq!(measured.peers.len(), 2);
    let revision = registry.revision();
    let peer = b.clone();
    let once = Cell::new(true);
    let mut hiding = |query: &SizeGroupMeasureQuery| {
        if once.replace(false) {
            peer.hide().unwrap();
            peer.show().unwrap();
        }
        widths(query)
    };
    assert_eq!(
        registry.measure_current(id_a, H, None, &mut hiding),
        Err(SizeGroupError::Obsolete)
    );
    let ancestor = column.widget();
    let once = Cell::new(true);
    let mut ancestor_change = |query: &SizeGroupMeasureQuery| {
        if once.replace(false) {
            ancestor.hide().unwrap();
            ancestor.show().unwrap();
        }
        widths(query)
    };
    assert_eq!(
        registry.measure_current(id_a, H, None, &mut ancestor_change),
        Err(SizeGroupError::Obsolete),
        "a peer ancestor's visibility affects effective visibility"
    );
    let handle = group.clone();
    let once = Cell::new(true);
    let mut policy = |query: &SizeGroupMeasureQuery| {
        if once.replace(false) {
            handle.set_ignore_hidden(true).unwrap();
            handle.set_ignore_hidden(false).unwrap();
        }
        widths(query)
    };
    assert_eq!(
        registry.measure_current(id_a, H, None, &mut policy),
        Err(SizeGroupError::Obsolete)
    );
    assert!(
        registry.revision() > revision,
        "every registry change advanced it"
    );
    assert!(registry.measure(id_a, H, None, &mut widths).is_ok());
    assert!(registry.measure_current(id_a, V, None, &mut widths).is_ok());
    b.destroy();
    assert!(registry.measure_current(id_a, H, None, &mut widths).is_ok());
}
