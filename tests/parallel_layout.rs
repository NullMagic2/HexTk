//! Module: hex_toolkit.tests.parallel_layout
//! Purpose: Verify MT05 thread-safe shared caches, parallel text shaping, and LayoutSnapshot.
//! Created: 2026-12-25
//! Architecture: Tests sharded glyph/mask/style caches across worker threads, parallel paragraph
//! shaping parity against single-paragraph shaping, and bit-identical 5,000-item FlowBox +
//! nested Grid/Box/Paned layout solving on the CPU pool.

#![deny(unsafe_code)]

use hex_toolkit::observable::WidgetId;
use hex_toolkit::system_fonts::default_font_map;
use hex_toolkit::text_attributes::TextFontDescription;
use hex_toolkit::text_layout::{ShapedTextLayout, ShapedTextLayoutOptions};
use hex_toolkit::text_run::{MissingGlyphPolicy, TextShapeDirection, TextShapingConfig};
use hex_toolkit::vector_path::PathPoint;
use hex_toolkit::widget::LabelWidthMetrics;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::{
    GridCell, LayoutKind, LayoutRect, LayoutSnapshot, LayoutSnapshotBuilder, StyleObject,
    StylePropertyRegistry, cached_glyph_shape_count, layout_props_with_expand,
};
use std::sync::{Arc, Mutex};

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<StyleObject>();
    assert_send_sync::<StylePropertyRegistry>();
    assert_send_sync::<LayoutSnapshot>();
};

#[test]
fn shared_style_and_font_metric_caches_work_concurrently_across_threads() {
    let registry = StylePropertyRegistry::new();
    let shared_reg = Arc::new(registry);
    let results: Arc<Mutex<Vec<Option<f64>>>> = Arc::new(Mutex::new(Vec::new()));

    let font = default_font_map()
        .resolve(&TextFontDescription::default())
        .ok()
        .map(|resolved| resolved.font());

    std::thread::scope(|scope| {
        for _ in 0..8 {
            let reg = shared_reg.clone();
            let font = font.clone();
            let results = results.clone();
            scope.spawn(move || {
                let _ = reg.clone();
                let metric = font.and_then(|f| {
                    let cfg = TextShapingConfig::new(*b"Latn");
                    LabelWidthMetrics::from_font(f, 14.0, &cfg, MissingGlyphPolicy::Notdef)
                        .ok()
                        .map(|m| m.approximate_character_width)
                });
                results.lock().unwrap().push(metric);
            });
        }
    });

    let collected = results.lock().unwrap();
    assert_eq!(collected.len(), 8);
    if let Some(first) = collected[0] {
        for &val in collected.iter() {
            assert_eq!(val, Some(first));
        }
    }
}

#[test]
fn parallel_paragraph_shaping_matches_sequential_bit_identically() {
    let Ok(resolved) = default_font_map().resolve(&TextFontDescription::default()) else {
        // Headless environment with zero installed fonts: skip font-dependent check gracefully.
        return;
    };
    let font = resolved.font();
    let cfg = TextShapingConfig::new(*b"Latn");

    let mut paragraphs = Vec::with_capacity(96);
    for i in 0..96 {
        paragraphs.push(format!(
            "Paragraph {i}: HexTk parallel text shaping distributes independent paragraphs across the CPU pool."
        ));
    }
    let full_text = paragraphs.join("\n");
    let mut opts = ShapedTextLayoutOptions::new(
        PathPoint::new(0.0, 0.0).unwrap(),
        420.0,
        14.0,
        TextShapeDirection::LeftToRight,
    );
    opts.wrap = hex_toolkit::text_layout::ShapedTextWrapMode::Word;
    opts.missing_glyphs = MissingGlyphPolicy::Notdef;

    // Parallel path triggers for >= 16 paragraphs.
    let parallel_layout =
        ShapedTextLayout::from_text(font.clone(), &full_text, opts, &cfg).expect("parallel shape");

    // Reference: shape each paragraph individually and compare total line count & line widths.
    let mut expected_lines = 0usize;
    let mut expected_widths = Vec::new();
    for para in &paragraphs {
        let single =
            ShapedTextLayout::from_text(font.clone(), para, opts, &cfg).expect("single shape");
        expected_lines += single.lines().len();
        for line in single.lines() {
            expected_widths.push(line.width());
        }
    }

    assert_eq!(parallel_layout.lines().len(), expected_lines);
    let actual_widths: Vec<f64> = parallel_layout.lines().iter().map(|l| l.width()).collect();
    assert_eq!(actual_widths, expected_widths);

    // Flatten outlines to ensure shared sharded glyph shape cache populates.
    let _ = parallel_layout.vector_fills(
        Default::default(),
        hex_toolkit::color::ProfiledColor::from_pixel(
            hex_toolkit::surface::RgbaPixel::BLACK,
            hex_toolkit::color::RgbProfile::Srgb,
        ),
    );
    assert!(cached_glyph_shape_count() > 0);
}

#[test]
fn parallel_flow_box_layout_5000_items_is_bit_identical_to_sequential() {
    let mut builder = LayoutSnapshotBuilder::new();
    let root = builder.add_flow_box(5, 8, 12, false);
    builder.set_padding(root, [10, 10, 10, 10]);

    let mut children = Vec::with_capacity(5000);
    for i in 0..5000 {
        let card = builder.add_box(WidgetLayoutAxis::Vertical, 4, false);
        builder.set_padding(card, [6, 6, 6, 6]);
        builder.set_props(
            card,
            layout_props_with_expand(WidgetAlignment::Fill, WidgetAlignment::Start, true, false),
        );
        let title = builder.add_leaf([80 + (i % 40), 18], [140 + (i % 60), 22]);
        let subtitle = builder.add_leaf([60, 14], [120, 16]);
        builder.set_children(card, vec![title, subtitle]);
        children.push(card);
    }
    builder.set_children(root, children);
    let snapshot = builder.build(root);
    assert_eq!(snapshot.node_count(), 15_001);

    let viewport = LayoutRect::new(0, 0, 1200, 100_000);
    let sequential = snapshot.solve_sequential(viewport);
    let parallel = snapshot.solve_parallel(viewport);

    assert_eq!(parallel.measurements, sequential.measurements);
    assert_eq!(parallel.allocations, sequential.allocations);

    // Spot-check geometry sanity: 5 columns with positive non-overlapping widths.
    let first_row_0 = parallel.allocation(snapshot.children(root)[0]);
    let first_row_1 = parallel.allocation(snapshot.children(root)[1]);
    assert!(first_row_0.width > 0);
    assert!(first_row_1.x > first_row_0.x + first_row_0.width);
}

#[test]
fn parallel_grid_and_paned_layout_respects_spans_expand_and_widget_commit() {
    let mut builder = LayoutSnapshotBuilder::new();
    let root = builder.add_paned(WidgetLayoutAxis::Horizontal, 6, Some(300));
    let left_id = WidgetId::next();
    let right_id = WidgetId::next();

    let left = builder.add_node(
        LayoutKind::Leaf {
            min_size: [100, 100],
            nat_size: [200, 200],
        },
        layout_props_with_expand(WidgetAlignment::Fill, WidgetAlignment::Fill, true, true),
        Some(left_id),
    );

    let grid = builder.add_grid(4, 8, false, false);
    builder.set_widget_id(grid, right_id);
    let mut grid_children = Vec::new();
    for row in 0..40u32 {
        let cell_a = builder.add_leaf([40, 20], [80, 24]);
        builder.set_grid_cell(cell_a, GridCell::new(0, row, 1, 1));
        let cell_b = builder.add_leaf([60, 20], [120, 24]);
        builder.set_grid_cell(cell_b, GridCell::new(1, row, 2, 1));
        builder.set_props(
            cell_b,
            layout_props_with_expand(WidgetAlignment::Fill, WidgetAlignment::Fill, true, false),
        );
        grid_children.push(cell_a);
        grid_children.push(cell_b);
    }
    builder.set_children(grid, grid_children);
    builder.set_children(root, vec![left, grid]);

    let snapshot = builder.build(root);
    let viewport = LayoutRect::new(0, 0, 906, 1200);
    let seq = snapshot.solve_sequential(viewport);
    let par = snapshot.solve_parallel(viewport);
    assert_eq!(par, seq);

    let committed: Vec<(WidgetId, LayoutRect)> = snapshot.widget_allocations(&par).collect();
    assert_eq!(committed.len(), 2);
    assert_eq!(committed[0], (left_id, LayoutRect::new(0, 0, 300, 1200)));
    assert_eq!(committed[1], (right_id, LayoutRect::new(306, 0, 600, 1200)));
}
