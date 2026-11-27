//! Module: hex_toolkit.tests.audio
//! Purpose: Group essential external audio acceptance fixtures.
//! Created: 2026-10-06
//! Architecture: Test scenarios and helpers remain outside implementation modules.

#[path = "audio/audio.rs"]
mod audio;

#[path = "audio/audio_stream.rs"]
mod audio_stream;

#[path = "audio/pulse_audio.rs"]
mod pulse_audio;
