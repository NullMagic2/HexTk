//! Module: hex_toolkit.tests.verify_hex.b4.paned
//! Purpose: Verify Paned divider history and pane geometry across allocation sequences against
//! GTK 3.24.52, PanedLayout measurement bounds and life states, and Paned commit observers.
//! Created: 2026-11-29
//! Architecture: The sequences replay V/probes/hex4-b/paned.out (a horizontal GtkPaned of fixed
//! 30/50 and 40/60 wide leaves with a one-pixel Adwaita handle, allocated directly) on a Paned
//! with caller-measured children; content offsets are compared relative to each pane viewport.

use crate::hex_h07_support::{Log, leaf, owned, pixels};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::paned::{
    Paned, PanedChangeKind, PanedChildId, PanedError, PanedMeasuredChild, PanedSlot,
};
use hex_toolkit::paned_layout::{
    PanedAllocation, PanedChildPolicy, PanedChildRequest, PanedLayout, PanedLayoutError,
    PanedPositionHistory, compute_paned_position,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection};

const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
/// Adwaita's non-wide GtkPaned handle is one logical pixel (probe: 200 = 30 + 1 + 169).
const HANDLE: u32 = 1;

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn measured(id: PanedChildId, width: (u32, u32), height: (u32, u32)) -> PanedMeasuredChild {
    PanedMeasuredChild {
        id,
        width: sizes(width.0, width.1),
        height: sizes(height.0, height.1),
    }
}

/// Probe-format line: "pos P set S range m..M A=x wW cvV B=x wW cvV", content x relative to
/// its viewport; a hidden pane prints "-".
fn line(paned: &Paned, allocation: &PanedAllocation) -> String {
    let snapshot = paned.snapshot();
    let pane = |child: Option<hex_toolkit::paned_layout::PanedChildAllocation>| match child {
        Some(child) => format!(
            "x{} w{} cv{}",
            child.content.x() - child.viewport.x(),
            child.content.width(),
            u8::from(child.child_visible)
        ),
        None => "-".to_owned(),
    };
    format!(
        "pos {} set {} range {}..{} A={} B={}",
        snapshot.history.position,
        u8::from(snapshot.history.explicitly_set),
        snapshot.minimum_position,
        snapshot.maximum_position,
        pane(allocation.first),
        pane(allocation.second)
    )
}

struct Pair {
    paned: Paned,
    a: WidgetState,
    b: WidgetState,
    requests: [PanedMeasuredChild; 2],
}

fn pair(first: PanedChildPolicy, second: PanedChildPolicy) -> Pair {
    let paned = Paned::horizontal();
    paned.widget().show().unwrap();
    let (a, b) = (leaf("a", 1, 1), leaf("b", 1, 1));
    let id_a = paned.pack(PanedSlot::First, owned(&a), first).unwrap();
    let id_b = paned.pack(PanedSlot::Second, owned(&b), second).unwrap();
    Pair {
        paned,
        a,
        b,
        requests: [
            measured(id_a, (30, 50), (10, 20)),
            measured(id_b, (40, 60), (15, 15)),
        ],
    }
}

impl Pair {
    fn step(&self, width: u32) -> String {
        let allocation = self
            .paned
            .allocate(&self.requests, HANDLE, pixels(0, 0, width, 30), LTR)
            .unwrap();
        line(&self.paned, &allocation)
    }

    fn width_request(&self) -> (u32, u32) {
        let measured = self.paned.measure(&self.requests, HANDLE).unwrap();
        (measured.width.minimum(), measured.width.natural())
    }
}

fn policy(resize: bool, shrink: bool) -> PanedChildPolicy {
    PanedChildPolicy { resize, shrink }
}

type Sequence = (
    PanedChildPolicy,
    PanedChildPolicy,
    (u32, u32),
    [&'static str; 10],
    (u32, u32),
);

/// Per policy pair: width request, lines for 200, set 50, 200, 300, 100, 25, 1, 200, B hidden
/// 250, B shown 250, unset 260 (GTK skips unchanged allocations), request with A hidden.
fn sequences() -> Vec<Sequence> {
    vec![
        (
            policy(false, true),
            policy(true, true),
            (1, 111),
            [
                "pos 30 set 0 range 0..199 A=x0 w30 cv1 B=x0 w169 cv1",
                "pos 50 set 1 range 0..199 A=x0 w50 cv1 B=x0 w149 cv1",
                "pos 50 set 1 range 0..299 A=x0 w50 cv1 B=x0 w249 cv1",
                "pos 50 set 1 range 0..99 A=x0 w50 cv1 B=x0 w49 cv1",
                "pos 24 set 1 range 0..24 A=x-6 w30 cv1 B=x0 w40 cv0",
                "pos 1 set 1 range 0..1 A=x-29 w30 cv1 B=x0 w40 cv0",
                "pos 1 set 1 range 0..199 A=x-29 w30 cv1 B=x0 w198 cv1",
                "pos 1 set 1 range 0..199 A=x0 w250 cv1 B=-",
                "pos 1 set 1 range 0..249 A=x-29 w30 cv1 B=x0 w248 cv1",
                "pos 30 set 0 range 0..259 A=x0 w30 cv1 B=x0 w229 cv1",
            ],
            (0, 60),
        ),
        (
            policy(true, true),
            policy(false, true),
            (1, 111),
            [
                "pos 159 set 0 range 0..199 A=x0 w159 cv1 B=x0 w40 cv1",
                "pos 50 set 1 range 0..199 A=x0 w50 cv1 B=x0 w149 cv1",
                "pos 150 set 1 range 0..299 A=x0 w150 cv1 B=x0 w149 cv1",
                "pos 0 set 1 range 0..99 A=x-29 w30 cv0 B=x0 w99 cv1",
                "pos 0 set 1 range 0..24 A=x-29 w30 cv0 B=x0 w40 cv1",
                "pos 0 set 1 range 0..1 A=x-29 w30 cv0 B=x0 w40 cv1",
                "pos 198 set 1 range 0..199 A=x0 w198 cv1 B=x0 w40 cv1",
                "pos 198 set 1 range 0..199 A=x0 w250 cv1 B=-",
                "pos 248 set 1 range 0..249 A=x0 w248 cv1 B=x0 w40 cv1",
                "pos 219 set 0 range 0..259 A=x0 w219 cv1 B=x0 w40 cv1",
            ],
            (0, 60),
        ),
        (
            policy(true, true),
            policy(true, true),
            (1, 111),
            [
                "pos 85 set 0 range 0..199 A=x0 w85 cv1 B=x0 w114 cv1",
                "pos 50 set 1 range 0..199 A=x0 w50 cv1 B=x0 w149 cv1",
                "pos 75 set 1 range 0..299 A=x0 w75 cv1 B=x0 w224 cv1",
                "pos 25 set 1 range 0..99 A=x-5 w30 cv1 B=x0 w74 cv1",
                "pos 6 set 1 range 0..24 A=x-24 w30 cv1 B=x0 w40 cv1",
                "pos 0 set 1 range 0..1 A=x-29 w30 cv0 B=x0 w40 cv1",
                "pos 0 set 1 range 0..199 A=x-29 w30 cv0 B=x0 w199 cv1",
                "pos 0 set 1 range 0..199 A=x0 w250 cv1 B=-",
                "pos 0 set 1 range 0..249 A=x-29 w30 cv0 B=x0 w249 cv1",
                "pos 111 set 0 range 0..259 A=x0 w111 cv1 B=x0 w148 cv1",
            ],
            (0, 60),
        ),
        (
            policy(false, true),
            policy(false, true),
            (1, 111),
            [
                "pos 85 set 0 range 0..199 A=x0 w85 cv1 B=x0 w114 cv1",
                "pos 50 set 1 range 0..199 A=x0 w50 cv1 B=x0 w149 cv1",
                "pos 75 set 1 range 0..299 A=x0 w75 cv1 B=x0 w224 cv1",
                "pos 25 set 1 range 0..99 A=x-5 w30 cv1 B=x0 w74 cv1",
                "pos 6 set 1 range 0..24 A=x-24 w30 cv1 B=x0 w40 cv1",
                "pos 0 set 1 range 0..1 A=x-29 w30 cv0 B=x0 w40 cv1",
                "pos 0 set 1 range 0..199 A=x-29 w30 cv0 B=x0 w199 cv1",
                "pos 0 set 1 range 0..199 A=x0 w250 cv1 B=-",
                "pos 0 set 1 range 0..249 A=x-29 w30 cv0 B=x0 w249 cv1",
                "pos 111 set 0 range 0..259 A=x0 w111 cv1 B=x0 w148 cv1",
            ],
            (0, 60),
        ),
        (
            policy(true, false),
            policy(true, false),
            (71, 111),
            [
                "pos 85 set 0 range 30..159 A=x0 w85 cv1 B=x0 w114 cv1",
                "pos 50 set 1 range 30..159 A=x0 w50 cv1 B=x0 w149 cv1",
                "pos 75 set 1 range 30..259 A=x0 w75 cv1 B=x0 w224 cv1",
                "pos 30 set 1 range 30..59 A=x0 w30 cv1 B=x0 w69 cv1",
                "pos 30 set 1 range 30..30 A=x0 w30 cv1 B=x0 w40 cv1",
                "pos 30 set 1 range 30..30 A=x0 w30 cv1 B=x0 w40 cv1",
                "pos 159 set 1 range 30..159 A=x0 w159 cv1 B=x0 w40 cv1",
                "pos 159 set 1 range 30..159 A=x0 w250 cv1 B=-",
                "pos 199 set 1 range 30..209 A=x0 w199 cv1 B=x0 w50 cv1",
                "pos 111 set 0 range 30..219 A=x0 w111 cv1 B=x0 w148 cv1",
            ],
            (40, 60),
        ),
        (
            policy(false, false),
            policy(true, true),
            (31, 111),
            [
                "pos 30 set 0 range 30..199 A=x0 w30 cv1 B=x0 w169 cv1",
                "pos 50 set 1 range 30..199 A=x0 w50 cv1 B=x0 w149 cv1",
                "pos 50 set 1 range 30..299 A=x0 w50 cv1 B=x0 w249 cv1",
                "pos 50 set 1 range 30..99 A=x0 w50 cv1 B=x0 w49 cv1",
                "pos 30 set 1 range 30..30 A=x0 w30 cv1 B=x0 w40 cv1",
                "pos 30 set 1 range 30..30 A=x0 w30 cv1 B=x0 w40 cv1",
                "pos 30 set 1 range 30..199 A=x0 w30 cv1 B=x0 w169 cv1",
                "pos 30 set 1 range 30..199 A=x0 w250 cv1 B=-",
                "pos 30 set 1 range 30..249 A=x0 w30 cv1 B=x0 w219 cv1",
                "pos 30 set 0 range 30..259 A=x0 w30 cv1 B=x0 w229 cv1",
            ],
            (0, 60),
        ),
    ]
}

#[test]
fn divider_histories_and_pane_geometry_follow_gtk_paned_across_allocation_sequences() {
    for (first, second, request, expected, hidden_a) in sequences() {
        let scene = pair(first, second);
        let tag = format!("{first:?}/{second:?}");
        assert_eq!(scene.width_request(), request, "{tag}");
        let mut seen = vec![scene.step(200)];
        scene.paned.set_position(50).unwrap();
        for width in [200, 300, 100, 25, 1, 200] {
            seen.push(scene.step(width));
        }
        scene.b.hide().unwrap();
        seen.push(scene.step(250));
        scene.b.show().unwrap();
        seen.push(scene.step(250));
        scene.paned.set_position(-1).unwrap();
        seen.push(scene.step(260));
        assert_eq!(seen, expected, "{tag}");
        scene.a.hide().unwrap();
        assert_eq!(scene.width_request(), hidden_a, "{tag} with A hidden");
        scene.paned.widget().destroy();
    }
}

fn child_request(visible: bool, width: (u32, u32), shrink: bool) -> Option<PanedChildRequest> {
    Some(PanedChildRequest {
        visible,
        width: sizes(width.0, width.1),
        height: sizes(width.0 / 2, width.1 / 2),
        policy: policy(true, shrink),
    })
}

fn main_axis(layout: PanedLayout) -> Result<(u32, u32, u32, u32), PanedLayoutError> {
    let measured = layout.measurement()?;
    Ok((
        measured.width.minimum(),
        measured.width.natural(),
        measured.height.minimum(),
        measured.height.natural(),
    ))
}

#[test]
fn paned_layout_measurement_sums_visible_children_and_refuses_unrepresentable_sizes() {
    let horizontal = WidgetLayoutAxis::Horizontal;
    let both = PanedLayout::new(
        horizontal,
        [
            child_request(true, (30, 50), false),
            child_request(true, (40, 60), true),
        ],
        HANDLE,
    )
    .unwrap();
    assert_eq!(
        main_axis(both),
        Ok((31, 111, 20, 30)),
        "a nonshrinkable minimum counts; shrinkable is zero; the handle joins both sums"
    );
    let cases: [([Option<PanedChildRequest>; 2], (u32, u32, u32, u32)); 4] = [
        ([None, None], (0, 0, 0, 0)),
        (
            [
                child_request(false, (30, 50), false),
                child_request(true, (40, 60), false),
            ],
            (40, 60, 20, 30),
        ),
        ([child_request(true, (30, 50), true), None], (0, 50, 15, 25)),
        (
            [
                child_request(false, (30, 50), true),
                child_request(false, (40, 60), true),
            ],
            (0, 0, 0, 0),
        ),
    ];
    for (children, expected) in cases {
        let layout = PanedLayout::new(horizontal, children, 7).unwrap();
        assert_eq!(
            main_axis(layout),
            Ok(expected),
            "one visible child or none adds no handle: {children:?}"
        );
    }
    let vertical = PanedLayout::new(
        WidgetLayoutAxis::Vertical,
        [
            child_request(true, (30, 50), false),
            child_request(true, (40, 60), false),
        ],
        HANDLE,
    )
    .unwrap();
    assert_eq!(
        main_axis(vertical),
        Ok((40, 60, 36, 56)),
        "the vertical main axis sums heights; widths take maxima"
    );
    assert_eq!(
        PanedLayout::new(horizontal, [None, None], u32::MAX).err(),
        Some(PanedLayoutError::InvalidSize),
        "a handle beyond the signed pixel range is refused at capture"
    );
    let huge = PanedLayout::new(
        horizontal,
        [
            child_request(true, (30, 50), false),
            child_request(true, (40, 60), false),
        ],
        i32::MAX as u32,
    )
    .unwrap();
    assert_eq!(main_axis(huge), Err(PanedLayoutError::ArithmeticOverflow));
    assert_eq!(
        both.allocate(
            pixels(0, 0, i32::MAX as u32 + 1, 10),
            LTR,
            PanedPositionHistory::default()
        )
        .err(),
        Some(PanedLayoutError::InvalidSize)
    );
    let history = PanedPositionHistory {
        position: -5,
        explicitly_set: true,
        last_allocation: None,
    };
    assert_eq!(
        compute_paned_position(100, 10, 10, policy(true, true), policy(true, true), history).err(),
        Some(PanedLayoutError::InvalidSize),
        "an explicit negative position is refused"
    );
    assert_eq!(
        compute_paned_position(
            100,
            -1,
            10,
            policy(true, true),
            policy(true, true),
            PanedPositionHistory::default()
        )
        .err(),
        Some(PanedLayoutError::InvalidSize)
    );
    let zero = compute_paned_position(
        99,
        0,
        0,
        policy(true, true),
        policy(true, true),
        PanedPositionHistory::default(),
    )
    .unwrap();
    assert_eq!(
        zero.position, 50,
        "two empty requests split the allocation in halves"
    );
}

#[test]
fn paned_layouts_are_owned_values_that_reallocate_after_their_widgets_are_gone() {
    let scene = pair(policy(true, true), policy(true, false));
    let snapshot_children = scene.paned.snapshot().children;
    let weak = [scene.a.downgrade(), scene.b.downgrade()];
    let layout = PanedLayout::new(
        WidgetLayoutAxis::Horizontal,
        [
            child_request(true, (30, 50), true),
            child_request(true, (40, 60), false),
        ],
        HANDLE,
    )
    .unwrap();
    let history = PanedPositionHistory {
        position: 120,
        explicitly_set: true,
        last_allocation: Some(199),
    };
    let first = layout
        .allocate(pixels(5, 7, 300, 30), LTR, history)
        .unwrap();
    let copy = layout;
    drop(snapshot_children);
    scene.paned.widget().destroy();
    let Pair { paned, a, b, .. } = scene;
    drop((paned, a, b));
    assert!(
        weak.iter().all(|widget| widget.upgrade().is_none()),
        "neither the layout nor its allocation keeps a child body"
    );
    assert_eq!(
        copy.allocate(pixels(5, 7, 300, 30), LTR, history),
        Ok(first)
    );
    let position = first.position.unwrap();
    assert_eq!(
        (position.position, position.minimum, position.maximum),
        (180, 0, 259),
        "120 scaled by 299/199 and rounded; the nonshrinkable second caps at 299 - 40"
    );
    let rtl = copy
        .allocate(
            pixels(5, 7, 300, 30),
            WidgetLayoutDirection::RightToLeft,
            history,
        )
        .unwrap();
    assert_eq!(
        (
            rtl.first.unwrap().viewport.x(),
            rtl.handle.unwrap().x(),
            rtl.second.unwrap().viewport.x()
        ),
        (125, 124, 5),
        "horizontal RTL mirrors the panes and the handle inside the bounds"
    );
    let vertical = PanedLayout::new(
        WidgetLayoutAxis::Vertical,
        [
            child_request(true, (30, 50), true),
            child_request(true, (40, 60), true),
        ],
        HANDLE,
    )
    .unwrap();
    let down = vertical
        .allocate(
            pixels(0, 0, 20, 2),
            WidgetLayoutDirection::RightToLeft,
            PanedPositionHistory::default(),
        )
        .unwrap();
    let (top, bottom) = (down.first.unwrap(), down.second.unwrap());
    assert_eq!(
        (
            top.viewport.x(),
            top.viewport.height(),
            bottom.viewport.y(),
            bottom.viewport.height()
        ),
        (0, 1, 1, 1),
        "vertical panes ignore RTL; both keep a one-pixel floor, overlapping the handle row"
    );
    assert!(
        top.content.height() > top.viewport.height(),
        "content overflows its viewport"
    );
}

#[test]
fn paned_commits_history_before_observers_and_refuses_after_destruction() {
    let scene = pair(policy(false, true), policy(true, true));
    let log = Log::default();
    let weak = scene.paned.downgrade();
    let (sink, requests) = (log.clone(), scene.requests);
    scene.paned.connect_changed(move |change| {
        let paned = weak.upgrade().unwrap();
        sink.push(format!(
            "{:?} {}->{} live {}",
            change.kind,
            change.before.history.position,
            change.after.history.position,
            paned.snapshot().history.position
        ));
        if change.kind == PanedChangeKind::Allocated && change.after.history.position == 30 {
            paned.set_position(70).unwrap();
            let nested = paned
                .allocate(&requests, HANDLE, pixels(0, 0, 200, 30), LTR)
                .unwrap();
            sink.push(format!("nested {}", nested.position.unwrap().position));
        }
    });
    let outer = scene.step(200);
    assert_eq!(
        log.take(),
        [
            "Allocated 0->30 live 30",
            "PositionChanged 30->70 live 70",
            "Allocated 70->70 live 70",
            "nested 70"
        ]
        .map(String::from)
        .to_vec()
        .into_iter()
        .filter(|entry| entry != "Allocated 70->70 live 70")
        .collect::<Vec<_>>(),
        "the observer sees the committed history and its reentrant writes commit in order"
    );
    assert!(
        outer.starts_with("pos 70 set 1"),
        "the outer caller reads the reentrant state, not a rollback: {outer}"
    );
    assert!(matches!(
        scene
            .paned
            .allocate(&scene.requests[..1], HANDLE, pixels(0, 0, 200, 30), LTR),
        Err(PanedError::MissingMeasurement)
    ));
    assert_eq!(log.len(), 0, "a refused allocation commits nothing");
    let before = scene.paned.snapshot();
    scene.paned.widget().destroy();
    let destroyed = log.take();
    assert!(
        destroyed
            .iter()
            .all(|entry| !entry.starts_with("Allocated") && !entry.starts_with("PositionChanged")),
        "destruction records detach and destroy, never a divider commit: {destroyed:?}"
    );
    assert!(
        scene
            .paned
            .allocate(&scene.requests, HANDLE, pixels(0, 0, 90, 30), LTR)
            .is_err()
    );
    assert!(scene.paned.set_position(5).is_err());
    assert!(scene.paned.measure(&scene.requests, HANDLE).is_err());
    assert_eq!(
        scene.paned.snapshot().history,
        before.history,
        "refusals after destruction leave the last committed history"
    );
    assert_eq!(log.len(), 0);
}
