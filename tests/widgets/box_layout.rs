//! Module: hex_toolkit.tests.box_layout
//! Purpose: Verify independent box measurement and geometry acceptance contracts.
//! Created: 2026-10-05
//! Architecture: Public API fixtures check pixel sums, coordinate mapping, exact
//! failure boundaries and immutable snapshots without a native widget backend.

use hex_toolkit::box_layout::{
    BoxChild, BoxLayout, BoxLayoutError, BoxOrientation,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::layout::{MAX_PIXEL_COUNT, RequestedSize};

fn request(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn child(width: (u32, u32), height: (u32, u32), padding: u32,
    visible: bool, expand: bool, fill: bool) -> BoxChild
{
    BoxChild::new(request(width.0, width.1), request(height.0, height.1),
        padding, visible, expand, fill).unwrap()
}

fn rect(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x, y, width, height).unwrap()
}

fn layout(orientation: BoxOrientation, spacing: u32, padding: u32, homogeneous: bool) -> BoxLayout {
    BoxLayout::new(orientation, spacing, padding, homogeneous).unwrap()
}

#[test]
fn horizontal_measurement_includes_visible_padding_gaps_and_cross_maximum() {
    let box_layout = layout(BoxOrientation::Horizontal, 3, 2, false);
    let children = [
        child((2, 5), (3, 4), 1, true, false, true),
        child((4, 7), (2, 6), 2, true, true, false),
        child((100, 100), (100, 100), 100, false, true, true),
    ];
    let measured = box_layout.measure(&children).unwrap();
    assert_eq!(measured.horizontal, request(19, 25));
    assert_eq!(measured.vertical, request(7, 10));
}

#[test]
fn vertical_measurement_and_allocation_swap_physical_axes() {
    let box_layout = layout(BoxOrientation::Vertical, 1, 1, false);
    let children = [child((3, 4), (2, 3), 1, true, false, true),
        child((2, 5), (1, 2), 0, true, true, true)];
    let measured = box_layout.measure(&children).unwrap();
    assert_eq!(measured.horizontal, request(5, 7));
    assert_eq!(measured.vertical, request(8, 10));
    let result = box_layout.allocate(&children, rect(-10, 20, 7, 12)).unwrap();
    assert_eq!(result.children[0].unwrap().slot, rect(-9, 21, 5, 5));
    assert_eq!(result.children[0].unwrap().content, rect(-9, 22, 5, 3));
    assert_eq!(result.children[1].unwrap().slot, rect(-9, 27, 5, 4));
    assert_eq!(result.unused_main, 0);
}

#[test]
fn empty_and_hidden_boxes_consume_only_outer_padding() {
    let box_layout = layout(BoxOrientation::Horizontal, MAX_PIXEL_COUNT, 2, true);
    let hidden = child((MAX_PIXEL_COUNT, MAX_PIXEL_COUNT), (0, 0),
        MAX_PIXEL_COUNT, false, true, true);
    let measured = box_layout.measure(&[hidden]).unwrap();
    assert_eq!(measured.horizontal, request(4, 4));
    assert_eq!(measured.vertical, request(4, 4));
    let result = box_layout.allocate(&[hidden], rect(0, 0, 10, 4)).unwrap();
    assert_eq!(result.children, vec![None]);
    assert_eq!(result.unused_main, 6);
    assert_eq!(box_layout.measure(&[]).unwrap(), measured);
    assert!(box_layout.allocate(&[], rect(0, 0, 4, 4)).unwrap().children.is_empty());
}

#[test]
fn natural_growth_prioritizes_smaller_gaps_before_expansion() {
    let box_layout = layout(BoxOrientation::Horizontal, 0, 0, false);
    let children = [child((2, 6), (1, 1), 0, true, true, true),
        child((2, 3), (1, 1), 0, true, false, true),
        child((2, 6), (1, 1), 0, true, true, true)];
    let result = box_layout.allocate(&children, rect(0, 0, 11, 1)).unwrap();
    let widths: Vec<_> = result.children.iter().map(|item| item.unwrap().slot.width()).collect();
    assert_eq!(widths, vec![4, 3, 4]);
    assert_eq!(result.unused_main, 0);
}

#[test]
fn expansion_remainders_favor_earlier_expanding_children() {
    let box_layout = layout(BoxOrientation::Horizontal, 0, 0, false);
    let children = [child((2, 2), (1, 1), 0, true, true, true),
        child((2, 2), (1, 1), 0, true, false, true),
        child((2, 2), (1, 1), 0, true, true, true)];
    let result = box_layout.allocate(&children, rect(0, 0, 11, 1)).unwrap();
    assert_eq!(result.children[0].unwrap().slot, rect(0, 0, 5, 1));
    assert_eq!(result.children[1].unwrap().slot, rect(5, 0, 2, 1));
    assert_eq!(result.children[2].unwrap().slot, rect(7, 0, 4, 1));
    assert_eq!(result.unused_main, 0);
}

#[test]
fn nonexpanding_boxes_report_trailing_unused_pixels() {
    let box_layout = layout(BoxOrientation::Horizontal, 2, 1, false);
    let children = [child((1, 3), (1, 1), 0, true, false, true),
        child((1, 2), (1, 1), 0, true, false, true)];
    let result = box_layout.allocate(&children, rect(10, 20, 15, 5)).unwrap();
    assert_eq!(result.children[0].unwrap().slot, rect(11, 21, 3, 3));
    assert_eq!(result.children[1].unwrap().slot, rect(16, 21, 2, 3));
    assert_eq!(result.unused_main, 6);
}

#[test]
fn homogeneous_slots_share_all_space_and_exclude_hidden_children() {
    let box_layout = layout(BoxOrientation::Horizontal, 1, 1, true);
    let children = [child((1, 2), (1, 2), 1, true, false, true),
        child((100, 100), (100, 100), 0, false, true, true),
        child((2, 5), (1, 3), 0, true, false, true)];
    let measured = box_layout.measure(&children).unwrap();
    assert_eq!(measured.horizontal, request(9, 13));
    assert_eq!(measured.vertical, request(3, 5));
    let result = box_layout.allocate(&children, rect(0, 0, 12, 3)).unwrap();
    assert_eq!(result.children[0].unwrap().slot, rect(1, 1, 5, 1));
    assert_eq!(result.children[0].unwrap().content, rect(2, 1, 3, 1));
    assert_eq!(result.children[1], None);
    assert_eq!(result.children[2].unwrap().slot, rect(7, 1, 4, 1));
    assert_eq!(result.unused_main, 0);
}

#[test]
fn nonfill_content_centers_with_odd_spare_pixel_on_trailing_side() {
    let box_layout = layout(BoxOrientation::Horizontal, 0, 0, false);
    let children = [child((2, 3), (2, 2), 1, true, true, false)];
    let result = box_layout.allocate(&children, rect(-4, 9, 10, 4)).unwrap();
    assert_eq!(result.children[0].unwrap().slot, rect(-4, 9, 10, 4));
    assert_eq!(result.children[0].unwrap().content, rect(-1, 9, 3, 4));
    let minimum = box_layout.allocate(&children, rect(0, 0, 4, 2)).unwrap();
    assert_eq!(minimum.children[0].unwrap().content, rect(1, 0, 2, 2));
}

#[test]
fn undersized_allocation_rejects_each_axis_without_mutating_inputs() {
    let box_layout = layout(BoxOrientation::Horizontal, 1, 1, false);
    let children = [child((3, 5), (4, 6), 0, true, true, false)];
    let saved = children;
    assert_eq!(box_layout.allocate(&children, rect(0, 0, 4, 6)), Err(BoxLayoutError::BelowMinimum));
    assert_eq!(box_layout.allocate(&children, rect(0, 0, 5, 5)), Err(BoxLayoutError::BelowMinimum));
    assert_eq!(children, saved);
    assert!(box_layout.allocate(&children, rect(0, 0, 5, 6)).is_ok());
}

#[test]
fn invalid_configuration_and_measurement_overflows_are_explicit() {
    {
        let small = child((1, 1), (1, 1), 0, true, false, true);
        assert_eq!(layout(BoxOrientation::Horizontal, MAX_PIXEL_COUNT, 0, false).measure(&[small, small]),
            Err(BoxLayoutError::SizeOverflow));
        let large = child((MAX_PIXEL_COUNT, MAX_PIXEL_COUNT), (0, 0), 0, true, false, true);
        assert_eq!(layout(BoxOrientation::Horizontal, 0, 0, true).measure(&[large, small]),
            Err(BoxLayoutError::SizeOverflow));
    }

    assert_eq!(BoxLayout::new(BoxOrientation::Horizontal, u32::MAX, 0, false),
        Err(BoxLayoutError::SizeOutOfRange));
    assert_eq!(BoxLayout::new(BoxOrientation::Vertical, 0, u32::MAX, false),
        Err(BoxLayoutError::SizeOutOfRange));
    assert_eq!(BoxChild::new(request(0, 0), request(0, 0), u32::MAX, true, false, true),
        Err(BoxLayoutError::SizeOutOfRange));
    let excessive_padding = layout(BoxOrientation::Horizontal, 0, MAX_PIXEL_COUNT, false);
    assert_eq!(excessive_padding.measure(&[]), Err(BoxLayoutError::SizeOverflow));
    let box_layout = layout(BoxOrientation::Horizontal, 0, 0, false);
    let large = child((MAX_PIXEL_COUNT, MAX_PIXEL_COUNT), (0, 0), 0, true, false, true);
    assert_eq!(box_layout.measure(&[large, large]), Err(BoxLayoutError::SizeOverflow));
    let padded = child((1, 1), (1, 1), MAX_PIXEL_COUNT, true, false, true);
    assert_eq!(box_layout.measure(&[padded]), Err(BoxLayoutError::SizeOverflow));
    assert_eq!(box_layout.allocate(&[], rect(0, 0, u32::MAX, 0)), Err(BoxLayoutError::SizeOutOfRange));
}

#[test]
fn extreme_representable_parent_coordinates_and_zero_content_are_supported() {
    let box_layout = layout(BoxOrientation::Horizontal, 0, 0, false);
    let children = [child((0, 0), (0, 0), 0, true, false, false)];
    let result = box_layout.allocate(&children, rect(i64::MAX, i64::MIN, 0, 0)).unwrap();
    assert_eq!(result.children[0].unwrap().content, rect(i64::MAX, i64::MIN, 0, 0));
    let large = child((MAX_PIXEL_COUNT, MAX_PIXEL_COUNT), (1, 1), 0, true, true, true);
    let parent = rect(i64::MAX - i64::from(MAX_PIXEL_COUNT), i64::MIN, MAX_PIXEL_COUNT, 1);
    assert_eq!(box_layout.allocate(&[large], parent).unwrap().children[0].unwrap().content, parent);
}

#[test]
fn repeated_allocation_is_deterministic_and_retained_snapshots_are_independent() {
    let box_layout = layout(BoxOrientation::Horizontal, 1, 1, false);
    let children = [child((1, 3), (1, 2), 1, true, true, false)];
    let saved = children;
    let first = box_layout.allocate(&children, rect(0, 0, 10, 4)).unwrap();
    let repeated = box_layout.allocate(&children, rect(0, 0, 10, 4)).unwrap();
    assert_eq!(first, repeated);
    let bigger = box_layout.allocate(&children, rect(0, 0, 20, 4)).unwrap();
    assert_ne!(first, bigger);
    assert_eq!(first, repeated);
    assert_eq!(children, saved);
}

#[test]
fn pixel_conservation_and_containment_hold_across_size_and_flag_combinations() {
    for orientation in [BoxOrientation::Horizontal, BoxOrientation::Vertical] {
        for homogeneous in [false, true] {
            for expanding in [false, true] {
                let box_layout = layout(orientation, 2, 1, homogeneous);
                let children = [child((2, 4), (2, 4), 1, true, expanding, false),
                    child((1, 3), (1, 3), 0, true, expanding, true)];
                let measured = box_layout.measure(&children).unwrap();
                for extra in 0..32 {
                    let main_minimum = match orientation {
                        BoxOrientation::Horizontal => measured.horizontal.minimum(),
                        BoxOrientation::Vertical => measured.vertical.minimum(),
                    };
                    let extent = main_minimum + extra;
                    let parent = match orientation {
                        BoxOrientation::Horizontal => rect(-10, 10, extent, 8),
                        BoxOrientation::Vertical => rect(-10, 10, 8, extent),
                    };
                    let result = box_layout.allocate(&children, parent).unwrap();
                    let mut sum = 0;
                    for child in result.children.iter().flatten() {
                        assert!(child.slot.x() >= parent.x() && child.slot.right() <= parent.right());
                        assert!(child.slot.y() >= parent.y() && child.slot.bottom() <= parent.bottom());
                        assert!(child.content.x() >= child.slot.x() && child.content.right() <= child.slot.right());
                        assert!(child.content.y() >= child.slot.y() && child.content.bottom() <= child.slot.bottom());
                        sum += match orientation {
                            BoxOrientation::Horizontal => child.slot.width(),
                            BoxOrientation::Vertical => child.slot.height(),
                        };
                    }
                    // Two outer padding pixels plus one two-pixel gap.
                    assert_eq!(sum + result.unused_main + 4, extent);
                }
            }
        }
    }
}
