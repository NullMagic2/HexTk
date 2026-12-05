//! Module: hex_toolkit.tests.verify_hex.b4.boxes
//! Purpose: Verify WidgetBox allocation with packing edges, padding, fill, expansion, RTL,
//! homogeneous shares and a center child against GTK 3.24.52, plus capture and context life.
//! Created: 2026-11-29
//! Architecture: The table is V/probes/hex4-b/box.out (a horizontal GtkBox with spacing 3 of
//! A start fill pad 2, B start expand nonfill, C end expand fill pad 1, D end, optional center Z,
//! allocated directly); the same box is allocated through a layout capture with explicit
//! requests and each child content start and width is compared.

use crate::hex_h07_support::{Log, leaf, owned, pixels};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::widget_box::{
    WidgetBox, WidgetBoxChangeKind, WidgetBoxChildId, WidgetBoxChildRequest, WidgetBoxError,
};
use hex_toolkit::widget_box_measure::{
    WidgetBoxChildMeasureSpec, WidgetBoxChildMeasurement, WidgetBoxMeasureContext,
    WidgetBoxMeasureError,
};
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

struct Packed {
    row: WidgetBox,
    requests: Vec<(&'static str, WidgetBoxChildRequest)>,
}

fn child(id: WidgetBoxChildId, width: (u32, u32), expand: bool) -> WidgetBoxChildRequest {
    WidgetBoxChildRequest {
        id,
        horizontal: sizes(width.0, width.1),
        vertical: sizes(10, 10),
        computed_expand: expand,
        baselines: None,
    }
}

/// The probe's box: (center minimum, center hexpand) when a center is present.
fn packed(homogeneous: bool, rtl: bool, center: Option<(u32, bool)>) -> Packed {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 3);
    row.widget().show().unwrap();
    row.set_homogeneous(homogeneous).unwrap();
    if rtl {
        row.set_direction(WidgetLayoutDirection::RightToLeft)
            .unwrap();
    }
    let a = row
        .pack_start(owned(&leaf("A", 1, 1)), false, true, 2)
        .unwrap();
    let b = row
        .pack_start(owned(&leaf("B", 1, 1)), true, false, 0)
        .unwrap();
    let c = row
        .pack_end(owned(&leaf("C", 1, 1)), true, true, 1)
        .unwrap();
    let d = row
        .pack_end(owned(&leaf("D", 1, 1)), false, false, 0)
        .unwrap();
    let mut requests = vec![
        ("A", child(a, (10, 20), false)),
        ("B", child(b, (15, 25), false)),
        ("C", child(c, (5, 30), false)),
        ("D", child(d, (7, 7), false)),
    ];
    if let Some((minimum, expand)) = center {
        let z = row
            .set_center_widget(Some(&owned(&leaf("Z", 1, 1))))
            .unwrap()
            .unwrap();
        requests.push(("Z", child(z, (minimum, 12), expand)));
    }
    Packed { row, requests }
}

impl Packed {
    fn plain(&self) -> Vec<WidgetBoxChildRequest> {
        self.requests.iter().map(|(_, request)| *request).collect()
    }

    fn width_request(&self) -> (u32, u32) {
        let measured = self
            .row
            .capture_layout()
            .unwrap()
            .measure(&self.plain(), 0)
            .unwrap();
        (measured.horizontal.minimum(), measured.horizontal.natural())
    }

    fn allocate(&self, width: u32) -> Result<String, WidgetBoxError> {
        let allocation =
            self.row
                .capture_layout()?
                .allocate(&self.plain(), pixels(0, 0, width, 10), 0, None)?;
        let mut parts: Vec<_> = allocation
            .children
            .iter()
            .map(|placed| {
                let name = self
                    .requests
                    .iter()
                    .find(|(_, request)| request.id == placed.id)
                    .unwrap()
                    .0;
                format!("{name}={}+{}", placed.content.x(), placed.content.width())
            })
            .collect();
        parts.sort();
        Ok(parts.join(" "))
    }
}

type BoxCase = (&'static str, (u32, u32), [(u32, &'static str); 5]);

fn cases() -> Vec<BoxCase> {
    vec![
        (
            "plain",
            (52, 97),
            [
                (60, "A=2+13 B=20+18 C=52+7 D=41+7"),
                (90, "A=2+20 B=27+25 C=66+23 D=55+7"),
                (100, "A=2+20 B=28+25 C=68+31 D=57+7"),
                (120, "A=2+20 B=33+25 C=78+41 D=67+7"),
                (200, "A=2+20 B=53+25 C=118+81 D=107+7"),
            ],
        ),
        (
            "rtl",
            (52, 97),
            [
                (60, "A=45+13 B=22+18 C=1+7 D=12+7"),
                (90, "A=68+20 B=38+25 C=1+23 D=28+7"),
                (100, "A=78+20 B=47+25 C=1+31 D=36+7"),
                (120, "A=98+20 B=62+25 C=1+41 D=46+7"),
                (200, "A=178+20 B=122+25 C=1+81 D=86+7"),
            ],
        ),
        (
            "homog",
            (69, 137),
            [
                (60, "undersized"),
                (90, "A=2+17 B=26+15 C=71+18 D=53+7"),
                (100, "A=2+19 B=30+15 C=78+21 D=59+7"),
                (120, "A=2+24 B=37+15 C=93+26 D=72+7"),
                (200, "A=2+44 B=67+15 C=153+46 D=122+7"),
            ],
        ),
        (
            "center",
            (64, 112),
            [
                (60, "undersized"),
                (90, "A=2+12 B=19+17 C=65+24 D=54+7 Z=39+12"),
                (100, "A=2+15 B=22+19 C=70+29 D=59+7 Z=44+12"),
                (120, "A=2+20 B=27+24 C=80+39 D=69+7 Z=54+12"),
                (200, "A=2+20 B=46+25 C=120+79 D=109+7 Z=94+12"),
            ],
        ),
        (
            "center-exp",
            (64, 112),
            [
                (60, "undersized"),
                (90, "A=2+12 B=19+17 C=65+24 D=54+7 Z=39+12"),
                (100, "A=2+15 B=22+19 C=70+29 D=59+7 Z=44+12"),
                (120, "A=2+20 B=27+24 C=80+39 D=69+7 Z=54+12"),
                (200, "A=2+20 B=46+25 C=120+79 D=109+7 Z=94+12"),
            ],
        ),
        (
            "center-rtl",
            (64, 112),
            [
                (60, "undersized"),
                (90, "A=76+12 B=54+17 C=1+24 D=29+7 Z=39+12"),
                (100, "A=83+15 B=59+19 C=1+29 D=34+7 Z=44+12"),
                (120, "A=98+20 B=69+24 C=1+39 D=44+7 Z=54+12"),
                (200, "A=178+20 B=128+25 C=1+79 D=84+7 Z=94+12"),
            ],
        ),
        (
            "center-homog",
            (81, 152),
            [
                (60, "undersized"),
                (90, "A=2+12 B=19+15 C=75+14 D=59+7 Z=39+12"),
                (100, "A=2+15 B=24+15 C=82+17 D=65+7 Z=44+12"),
                (120, "A=2+20 B=31+15 C=97+22 D=77+7 Z=54+12"),
                (200, "A=2+40 B=61+15 C=157+42 D=127+7 Z=94+12"),
            ],
        ),
        (
            "center0-homog",
            (87, 172),
            [
                (60, "undersized"),
                (90, "A=2+12 B=19+15 C=75+14 D=59+7 Z=39+12"),
                (100, "A=2+15 B=24+15 C=82+17 D=65+7 Z=44+12"),
                (120, "A=2+20 B=31+15 C=97+22 D=77+7 Z=54+12"),
                (200, "A=2+40 B=61+15 C=157+42 D=127+7 Z=94+12"),
            ],
        ),
    ]
}

fn build(tag: &str) -> Packed {
    match tag {
        "plain" => packed(false, false, None),
        "rtl" => packed(false, true, None),
        "homog" => packed(true, false, None),
        "center" => packed(false, false, Some((9, false))),
        "center-exp" => packed(false, false, Some((9, true))),
        "center-rtl" => packed(false, true, Some((9, false))),
        "center-homog" => packed(true, false, Some((9, false))),
        "center0-homog" => packed(true, false, Some((0, false))),
        other => panic!("unknown case {other}"),
    }
}

#[test]
fn box_packing_rtl_homogeneous_and_center_allocation_match_gtk_box() {
    for (tag, request, widths) in cases() {
        let scene = build(tag);
        assert_eq!(scene.width_request(), request, "{tag} request");
        for (width, expected) in widths {
            let seen = scene.allocate(width);
            if expected == "undersized" {
                assert!(
                    seen.is_err(),
                    "{tag} w{width}: GTK overlaps an undersized box; HexTk refuses it ({seen:?})"
                );
            } else {
                assert_eq!(seen.as_deref(), Ok(expected), "{tag} w{width}");
            }
        }
        scene.row.widget().destroy();
    }
    for (rtl, expected) in [(false, "B=37+25"), (true, "B=38+25")] {
        let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
        row.widget().show().unwrap();
        if rtl {
            row.set_direction(WidgetLayoutDirection::RightToLeft)
                .unwrap();
        }
        let b = row
            .pack_start(owned(&leaf("B", 1, 1)), true, false, 0)
            .unwrap();
        let scene = Packed {
            row,
            requests: vec![("B", child(b, (25, 25), false))],
        };
        assert_eq!(
            scene.allocate(100).as_deref(),
            Ok(expected),
            "without a center GTK mirrors the centered content (odd pixel moves)"
        );
        scene.row.widget().destroy();
    }
}

#[test]
fn box_allocation_refuses_bad_geometry_and_keeps_the_committed_allocation() {
    let scene = packed(false, false, Some((9, false)));
    let committed = scene.allocate(100).unwrap();
    let before = scene.row.snapshot().allocation.clone();
    assert!(before.is_some());
    let capture = scene.row.capture_layout().unwrap();
    for (rectangle, padding) in [
        (pixels(0, 0, 63, 10), 0),
        (pixels(0, 0, 100, 10), 30),
        (pixels(0, 0, 100, 10), u32::MAX),
    ] {
        assert!(
            capture
                .allocate(&scene.plain(), rectangle, padding, None)
                .is_err(),
            "{rectangle:?} padding {padding}"
        );
        assert_eq!(
            scene.row.snapshot().allocation,
            before,
            "a refusal commits nothing"
        );
    }
    scene.row.set_spacing_raw(-1).unwrap();
    let negative = scene.row.capture_layout().unwrap();
    assert!(
        negative.measure(&scene.plain(), 0).is_err()
            && negative
                .allocate(&scene.plain(), pixels(0, 0, 100, 10), 0, None)
                .is_err(),
        "a raw negative spacing is stored but measurement and allocation reject it"
    );
    assert_eq!(
        scene.row.snapshot().allocation,
        None,
        "the spacing edit cleared it"
    );
    scene.row.set_spacing_raw(3).unwrap();
    let mut repeated = scene.plain();
    repeated.push(repeated[0]);
    let capture = scene.row.capture_layout().unwrap();
    assert_eq!(
        capture.allocate(&repeated, pixels(0, 0, 100, 10), 0, None),
        Err(WidgetBoxError::DuplicateRequest)
    );
    assert_eq!(
        scene.allocate(100).unwrap(),
        committed,
        "reallocation is deterministic"
    );
    scene.row.widget().destroy();
}

#[test]
fn box_captures_and_center_changes_go_obsolete_through_edits_and_destruction() {
    let scene = packed(true, false, Some((9, false)));
    let capture = scene.row.capture_layout().unwrap();
    let measured = capture.measure(&scene.plain(), 0).unwrap();
    assert_eq!(
        (measured.horizontal.minimum(), measured.horizontal.natural()),
        (81, 152)
    );
    let old_center = scene.row.center_child_id().unwrap();
    let replacement = scene
        .row
        .set_center_widget(Some(&owned(&leaf("Y", 1, 1))))
        .unwrap()
        .unwrap();
    assert_ne!(replacement, old_center, "identities are not reused");
    assert_eq!(
        capture.measure(&scene.plain(), 0),
        Err(WidgetBoxError::ObsoleteSnapshot),
        "a center replacement retires older captures"
    );
    let fresh = scene.row.capture_layout().unwrap();
    let mut requests: Vec<_> = scene
        .plain()
        .into_iter()
        .filter(|request| request.id != old_center)
        .collect();
    assert!(
        fresh.measure(&requests, 0).is_err(),
        "the new center needs its own request"
    );
    requests.push(child(replacement, (0, 12), false));
    let measured = fresh.measure(&requests, 0).unwrap();
    assert_eq!(
        (measured.horizontal.minimum(), measured.horizontal.natural()),
        (87, 172),
        "a zero-minimum replacement center counts as one more homogeneous slot (GTK)"
    );
    scene.row.set_center_widget(None).unwrap();
    let plain = scene.row.capture_layout().unwrap();
    requests.pop();
    assert_eq!(
        plain.measure(&requests, 0).map(|m| m.horizontal.minimum()),
        Ok(69),
        "without a center the homogeneous request is GTK's plain one"
    );
    scene.row.widget().destroy();
    assert_eq!(plain.check_current(), Err(WidgetBoxError::ObsoleteSnapshot));
    assert_eq!(
        plain.measure(&requests, 0),
        Err(WidgetBoxError::ObsoleteSnapshot)
    );
    let snapshot_children = plain.snapshot().children.len();
    let Packed { row, .. } = scene;
    drop(row);
    assert_eq!(
        plain.snapshot().children.len(),
        snapshot_children,
        "the capture still owns its snapshot after the box is gone"
    );
    assert_eq!(plain.check_current(), Err(WidgetBoxError::ObsoleteSnapshot));
}

#[test]
fn box_measure_contexts_reuse_caches_per_operation_and_retire_after_changes() {
    let scene = packed(false, false, None);
    let specs: Vec<_> = scene
        .requests
        .iter()
        .map(|(_, request)| WidgetBoxChildMeasureSpec {
            id: request.id,
            mode: WidgetRequestMode::ConstantSize,
            direction: WidgetLayoutDirection::LeftToRight,
            horizontal_expand: false,
            vertical_expand: false,
        })
        .collect();
    let context = WidgetBoxMeasureContext::new(&scene.row, &specs).unwrap();
    let log = Log::default();
    let sink = log.clone();
    let requests = scene.plain();
    let mut provider = move |query: &hex_toolkit::widget_box_measure::WidgetBoxMeasureQuery| {
        sink.push(format!("{:?}", query.axis));
        let request = requests
            .iter()
            .find(|request| request.id == query.id)
            .unwrap();
        Ok(WidgetBoxChildMeasurement {
            size: match query.axis {
                WidgetLayoutAxis::Horizontal => request.horizontal,
                WidgetLayoutAxis::Vertical => request.vertical,
            },
            baselines: None,
        })
    };
    for _ in 0..2 {
        let measured = context
            .measure_axis(WidgetLayoutAxis::Horizontal, None, 0, &mut provider)
            .unwrap();
        assert_eq!((measured.size.minimum, measured.size.natural), (52, 97));
        assert_eq!(log.take().len(), 4, "one query per child per operation");
    }
    let weak = scene.row.downgrade();
    scene.row.connect_changed(move |change| {
        if change.kind == WidgetBoxChangeKind::Policy {
            if let Some(row) = weak.upgrade() {
                let _ = row.invalidate_layout();
            }
        }
    });
    scene.row.set_homogeneous(true).unwrap();
    assert!(matches!(
        context.check_current(),
        Err(WidgetBoxMeasureError::Box(WidgetBoxError::ObsoleteSnapshot))
    ));
    assert!(
        context
            .measure_axis(WidgetLayoutAxis::Horizontal, None, 0, &mut provider)
            .is_err(),
        "an obsolete context refuses to measure"
    );
    scene.row.widget().destroy();
    assert!(WidgetBoxMeasureContext::new(&scene.row, &specs).is_err());
}
