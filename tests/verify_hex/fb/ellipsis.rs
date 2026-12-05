//! Module: hex_toolkit.tests.verify_hex.fb.ellipsis
//! Purpose: Verify ellipsis work counters and the bounded, search-limited retention refinement.
//! Created: 2026-12-02
//! Architecture: DejaVu at the exact test size gives known advances, so the measured candidates
//! of each collapsed line can be compared with the marker-first bracketing search.

use crate::hex_h05_support::{ADVANCE_A, ADVANCE_ELLIPSIS, EXACT_SIZE, dejavu, exact, point};
use hex_toolkit::text_layout::{
    MAX_ELLIPSIS_REFINEMENTS, TextEllipsisOptions, TextEllipsizeMode, TextLayout,
    TextLayoutOptions, TextWrapMode,
};

fn options(width: f64) -> TextLayoutOptions {
    TextLayoutOptions {
        wrap: TextWrapMode::None,
        ..TextLayoutOptions::new(point(0.0, 0.0), width, EXACT_SIZE)
    }
}

fn ellipsis(mode: TextEllipsizeMode) -> TextEllipsisOptions {
    TextEllipsisOptions {
        mode,
        maximum_lines_per_paragraph: None,
    }
}

#[test]
fn collapsed_lines_report_measured_candidates_and_a_verified_fit() {
    let a = exact(ADVANCE_A);
    let marker = exact(ADVANCE_ELLIPSIS);
    for mode in [
        TextEllipsizeMode::Start,
        TextEllipsizeMode::Middle,
        TextEllipsizeMode::End,
    ] {
        let layout = TextLayout::from_text_ellipsized(
            dejavu(),
            "AAAAAAAA",
            options(3.0 * a + marker + 1.0),
            ellipsis(mode),
        )
        .unwrap();
        let provenance = layout.lines()[0].ellipsis().cloned().unwrap();
        assert!(
            provenance.measured_candidates >= 2,
            "marker first, then at least one refinement: {provenance:?}"
        );
        assert!(provenance.measured_candidates <= MAX_ELLIPSIS_REFINEMENTS + 1);
        assert!(
            !provenance.search_limited,
            "eight scalars close the bracket quickly"
        );
        assert_eq!(provenance.omitted.len(), 5, "{mode:?} keeps three of eight");
        assert!(layout.lines()[0].run().advance() <= 3.0 * a + marker + 1.0);
    }
    let fitting = TextLayout::from_text_ellipsized(
        dejavu(),
        "AA",
        options(10.0 * a),
        ellipsis(TextEllipsizeMode::End),
    )
    .unwrap();
    assert!(
        fitting.lines()[0].ellipsis().is_none(),
        "no collapse, no counters"
    );
}

#[test]
fn long_collapses_stop_at_the_refinement_bound_without_claiming_a_maximum() {
    let a = exact(ADVANCE_A);
    let marker = exact(ADVANCE_ELLIPSIS);
    let text = "A".repeat(4000);
    let width = 1500.0 * a + marker + a / 2.0;
    let layout = TextLayout::from_text_ellipsized(
        dejavu(),
        &text,
        options(width),
        ellipsis(TextEllipsizeMode::Middle),
    )
    .unwrap();
    let provenance = layout.lines()[0].ellipsis().cloned().unwrap();
    assert!(provenance.measured_candidates <= MAX_ELLIPSIS_REFINEMENTS + 1);
    assert!(
        layout.lines()[0].run().advance() <= width,
        "the kept fit is verified"
    );
    let kept = text.len() - provenance.omitted.len();
    assert!(kept > 0 && kept <= 1500);
    assert_eq!(
        provenance.search_limited,
        provenance.measured_candidates == MAX_ELLIPSIS_REFINEMENTS + 1,
        "limited exactly when the bound, not the bracket, ended the search"
    );
    let clipped = TextLayout::from_text_ellipsized_clipped(
        dejavu(),
        "AAAA",
        options(0.0),
        ellipsis(TextEllipsizeMode::End),
    )
    .unwrap();
    let marker_only = clipped.lines()[0].ellipsis().cloned().unwrap();
    assert!(marker_only.marker_overflow);
    assert_eq!(
        marker_only.measured_candidates, 1,
        "only the marker was measured"
    );
    let moved = layout.positioned(point(5.0, 5.0)).unwrap();
    assert_eq!(
        moved.lines()[0].ellipsis(),
        Some(&provenance),
        "counters stay with the provenance through repositioning"
    );
}
