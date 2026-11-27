//! Module: hex_toolkit.tests.graphics
//! Purpose: Group essential external graphics acceptance fixtures.
//! Created: 2026-10-06
//! Architecture: Test scenarios and helpers remain outside implementation modules.

use hex_toolkit::{geometry, surface};

#[path = "graphics/rendering.rs"]
mod rendering;

#[path = "graphics/renderer.rs"]
mod renderer;

#[path = "graphics/color_scaling.rs"]
mod color_scaling;

#[path = "graphics/vulkan.rs"]
mod vulkan;

#[path = "graphics/vulkan_compute.rs"]
mod vulkan_compute;

#[path = "graphics/vulkan_tiles.rs"]
mod vulkan_tiles;
