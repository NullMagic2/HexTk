//! Module: hex_toolkit.tests.core
//! Purpose: Group essential external core acceptance fixtures.
//! Created: 2026-10-06
//! Architecture: Test scenarios and helpers remain outside implementation modules.

#[path = "core/behavior.rs"]
mod behavior;

#[path = "core/adjustment.rs"]
mod adjustment;

#[path = "core/frame_queue.rs"]
mod frame_queue;

#[path = "core/frame_pacing.rs"]
mod frame_pacing;
