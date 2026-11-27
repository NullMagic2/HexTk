//! Module: hex_toolkit.tests.graphics.vulkan_tiles
//! Purpose: Retain essential tile storage and reference-budget policy fixtures.
//! Created: 2026-10-06
//! Architecture: Imports the safe production tile source/shared packing width for host-policy
//! fixtures. No driver runs; relocated fixtures remain unexecuted during the test pause.

use hex_toolkit::vulkan::{MAX_PAINT_BIN_BYTES, MAX_PAINT_TILE_REFERENCES,
    MAX_VULKAN_PAINT_JOBS, PAINT_TILE_SIDE, VulkanPaintJob};
use hex_toolkit::{PixelDimensions, PixelRect, RgbaPixel, SurfaceError};

#[path = "../../src/vulkan/tiles.rs"]
mod tiles;

use tiles::{JOB_WORD_COUNT, TileBins, TileScratch};

// Independent packed-format fixture: one offset/count pair per tile header.
const TILE_HEADER_WORDS: usize = 2;
const FIXTURE_TILE_COUNT: usize = 4;
const WORD_BYTES: usize = std::mem::size_of::<u32>();

fn build(dimensions: PixelDimensions, rectangles: &[PixelRect], storage_limit: u64)
    -> Result<Option<(TileBins, TileScratch)>, SurfaceError>
{
    let mut scratch = TileScratch::default();
    let jobs: Vec<_> = rectangles.iter()
        .map(|&rectangle| VulkanPaintJob::replace(rectangle, RgbaPixel::BLACK)).collect();
    let result = scratch.prepare(dimensions, &jobs, storage_limit)?;
    Ok(result.map(|bins| (bins, scratch)))
}

#[test]
fn storage_limit_falls_back_before_reference_allocation() {
    let dimensions = PixelDimensions::new(64, 64).unwrap();
    let rectangle = PixelRect::new(0, 0, 1, 1).unwrap();
    let required = (MAX_VULKAN_PAINT_JOBS * JOB_WORD_COUNT
        + TILE_HEADER_WORDS * FIXTURE_TILE_COUNT + 1) * WORD_BYTES;
    assert!(build(dimensions, &[rectangle], 0).unwrap().is_none());
    assert!(build(dimensions, &[rectangle], (required - 1) as u64).unwrap().is_none());
    let (bins, scratch) = build(dimensions, &[rectangle], required as u64).unwrap().unwrap();
    assert_eq!(bins.columns, 64 / PAINT_TILE_SIDE);
    assert_eq!(scratch.words().len(), TILE_HEADER_WORDS * FIXTURE_TILE_COUNT + 1);
}

#[test]
fn exact_reference_cap_is_accepted_and_sparse_excess_selects_flat() {
    let dimensions = PixelDimensions::new(4096, 4096).unwrap();
    let at_cap = vec![PixelRect::new(0, 0, 1024, 2048).unwrap(); MAX_VULKAN_PAINT_JOBS];
    let (bins, scratch) = build(dimensions, &at_cap, u64::MAX).unwrap().unwrap();
    let header_words = TILE_HEADER_WORDS * (bins.columns as usize).pow(2);
    assert_eq!(bins.columns, 4096 / PAINT_TILE_SIDE);
    assert_eq!(scratch.words().len() - header_words, MAX_PAINT_TILE_REFERENCES);
    assert!((MAX_VULKAN_PAINT_JOBS * JOB_WORD_COUNT + scratch.words().len()) * WORD_BYTES <= MAX_PAINT_BIN_BYTES);
    let above_cap = vec![PixelRect::new(0, 0, 1536, 1536).unwrap(); MAX_VULKAN_PAINT_JOBS];
    assert!(build(dimensions, &above_cap, u64::MAX).unwrap().is_none());
}
