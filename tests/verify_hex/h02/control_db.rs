//! Module: hex_toolkit.tests.verify_hex.h02.control_db
//! Purpose: Prove ALSA dB metadata parsing (DB_SCALE, DB_MINMAX, DB_MINMAX_MUTE), the widened
//! raw-to-hundredth-dB conversion and the step-aware inverse with explicit rounding.
//! Created: 2026-11-18
//! Architecture: Pure conversions over caller-built integer ranges and TLV word vectors; no
//! control node is opened. Word layouts follow Linux include/uapi/sound/tlv.h.

use hex_toolkit::{
    AUDIO_CONTROL_DB_GAIN_MUTE, AudioControlDbFiniteRange, AudioControlDbFormat,
    AudioControlDbGain, AudioControlDbMetadata, AudioControlDbRounding, AudioControlIntegerRange,
    AudioDeviceError, MAX_AUDIO_CONTROL_TLV_BYTES,
};

const DB_SCALE: u32 = 1;
const DB_RANGE: u32 = 3;
const DB_MINMAX: u32 = 4;
const DB_MINMAX_MUTE: u32 = 5;
const DB_LINEAR: u32 = 2;
const DB_PAYLOAD_BYTES: u32 = 8;
const SCALE_MUTE_FLAG: u32 = 0x1_0000;
const UNKNOWN_SCALE_FLAG: u32 = 0x2_0000;
const HDA_MAXIMUM: i64 = 87;
const HDA_MINIMUM_DB: i32 = -6_525;
const HDA_STEP_DB: u32 = 75;
const WIDE_MAXIMUM: i64 = 100;
const WIDE_MINIMUM_DB: i32 = -10_000;
const GRID_STEP: i64 = 10;
const TLV_WORD_BYTES: usize = 4;

fn range(minimum: i64, maximum: i64, step: i64) -> AudioControlIntegerRange {
    AudioControlIntegerRange {
        minimum,
        maximum,
        step,
    }
}

fn words(kind: u32, first: i32, second: u32) -> Vec<u32> {
    vec![kind, DB_PAYLOAD_BYTES, first as u32, second]
}

fn hda(mute: bool) -> AudioControlDbMetadata {
    let flags = if mute { SCALE_MUTE_FLAG } else { 0 };
    AudioControlDbMetadata::from_tlv(
        range(0, HDA_MAXIMUM, 0),
        &words(DB_SCALE, HDA_MINIMUM_DB, HDA_STEP_DB | flags),
    )
    .unwrap()
}

fn db(value: i64) -> AudioControlDbGain {
    AudioControlDbGain::HundredthsDb(value)
}

fn pick(metadata: &AudioControlDbMetadata, target: i64) -> [i64; 3] {
    [
        AudioControlDbRounding::Down,
        AudioControlDbRounding::Up,
        AudioControlDbRounding::Nearest,
    ]
    .map(|rounding| metadata.raw_for_gain(db(target), rounding).unwrap())
}

#[test]
fn db_scale_metadata_maps_raw_steps_to_hundredths_and_reserves_the_mute_minimum() {
    let metadata = hda(true);
    assert_eq!(metadata.format(), AudioControlDbFormat::Scale);
    assert!(metadata.has_mute());
    assert_eq!(metadata.raw_range(), range(0, HDA_MAXIMUM, 0));
    assert_eq!(metadata.gain_at(0).unwrap(), AudioControlDbGain::Mute);
    assert_eq!(
        metadata.gain_at(1).unwrap(),
        db(i64::from(HDA_MINIMUM_DB) + i64::from(HDA_STEP_DB))
    );
    assert_eq!(metadata.gain_at(HDA_MAXIMUM).unwrap(), db(0));
    assert_eq!(
        metadata.finite_range().unwrap(),
        Some(AudioControlDbFiniteRange {
            minimum_hundredths_db: -6_450,
            maximum_hundredths_db: 0
        })
    );
    assert_eq!(
        metadata
            .raw_for_gain(AudioControlDbGain::Mute, AudioControlDbRounding::Nearest)
            .unwrap(),
        0
    );
    // An exact level, and levels between two steps under each explicit rounding rule.
    assert_eq!(pick(&metadata, -3_000), [47, 47, 47]);
    assert_eq!(pick(&metadata, -3_010), [46, 47, 47]);
    assert_eq!(pick(&metadata, -3_040), [46, 47, 46]);
    assert_eq!(
        pick(&metadata, -6_450),
        [1, 1, 1],
        "finite requests never select mute"
    );
    for raw in [-1, HDA_MAXIMUM + 1] {
        assert!(matches!(
            metadata.gain_at(raw),
            Err(AudioDeviceError::InvalidValues)
        ));
    }
    for target in [1, -6_451] {
        assert!(matches!(
            metadata.raw_for_gain(db(target), AudioControlDbRounding::Nearest),
            Err(AudioDeviceError::InvalidDbGain)
        ));
    }
    // Without the mute flag the minimum is an ordinary finite level.
    let plain = hda(false);
    assert!(!plain.has_mute());
    assert_eq!(plain.gain_at(0).unwrap(), db(i64::from(HDA_MINIMUM_DB)));
    assert!(matches!(
        plain.raw_for_gain(AudioControlDbGain::Mute, AudioControlDbRounding::Down),
        Err(AudioDeviceError::MuteUnsupported)
    ));
    assert_eq!(AUDIO_CONTROL_DB_GAIN_MUTE, -9_999_999);
}

#[test]
fn db_minmax_metadata_interpolates_between_driver_endpoints_on_the_native_step_grid() {
    let linear = AudioControlDbMetadata::from_tlv(
        range(0, WIDE_MAXIMUM, 0),
        &words(DB_MINMAX, WIDE_MINIMUM_DB, 0),
    )
    .unwrap();
    assert_eq!(linear.format(), AudioControlDbFormat::MinMax);
    assert!(!linear.has_mute());
    assert_eq!(linear.gain_at(0).unwrap(), db(i64::from(WIDE_MINIMUM_DB)));
    assert_eq!(linear.gain_at(WIDE_MAXIMUM / 2).unwrap(), db(-5_000));
    assert_eq!(linear.gain_at(WIDE_MAXIMUM).unwrap(), db(0));
    let muted = AudioControlDbMetadata::from_tlv(
        range(0, WIDE_MAXIMUM, 0),
        &words(DB_MINMAX_MUTE, WIDE_MINIMUM_DB, 0),
    )
    .unwrap();
    assert_eq!(muted.format(), AudioControlDbFormat::MinMaxMute);
    assert_eq!(muted.gain_at(0).unwrap(), AudioControlDbGain::Mute);
    assert_eq!(
        muted.finite_range().unwrap().unwrap().minimum_hundredths_db,
        -9_900
    );
    // A stepped native grid rejects off-grid raw values and rounds onto the grid.
    let grid = AudioControlDbMetadata::from_tlv(
        range(0, WIDE_MAXIMUM, GRID_STEP),
        &words(DB_MINMAX, WIDE_MINIMUM_DB, 0),
    )
    .unwrap();
    assert!(matches!(
        grid.gain_at(5),
        Err(AudioDeviceError::InvalidValues)
    ));
    assert_eq!(grid.gain_at(40).unwrap(), db(-6_000));
    assert_eq!(pick(&grid, -5_050), [40, 50, 50]);
    assert_eq!(
        pick(&grid, -5_500),
        [40, 50, 40],
        "ties choose the lower raw level"
    );
    // Equal raw bounds give the minimum gain; a single muted level has no finite range.
    let flat =
        AudioControlDbMetadata::from_tlv(range(3, 3, 0), &words(DB_MINMAX, -100, 0)).unwrap();
    assert_eq!(flat.gain_at(3).unwrap(), db(-100));
    let only_mute =
        AudioControlDbMetadata::from_tlv(range(0, 0, 0), &words(DB_MINMAX_MUTE, -100, 0)).unwrap();
    assert_eq!(only_mute.finite_range().unwrap(), None);
    assert!(matches!(
        only_mute.raw_for_gain(db(-100), AudioControlDbRounding::Up),
        Err(AudioDeviceError::InvalidDbGain)
    ));
    assert_eq!(
        only_mute
            .raw_for_gain(AudioControlDbGain::Mute, AudioControlDbRounding::Up)
            .unwrap(),
        0
    );
    // Conversions never mutate the immutable snapshot.
    let copy = grid.clone();
    let _ = pick(&grid, -5_500);
    assert_eq!(copy, grid);
}

#[test]
fn db_metadata_rejects_malformed_unsupported_and_unrepresentable_tlv() {
    let hda_range = range(0, HDA_MAXIMUM, 0);
    let too_long = vec![0; MAX_AUDIO_CONTROL_TLV_BYTES / TLV_WORD_BYTES + 1];
    let cases: Vec<(AudioControlIntegerRange, Vec<u32>, &str)> = vec![
        (hda_range, vec![DB_SCALE], "InvalidTlv"),
        (hda_range, vec![DB_SCALE, 12, 0, 0], "InvalidTlv"),
        (hda_range, vec![DB_SCALE, 4, 0], "InvalidTlv"),
        (
            hda_range,
            words(DB_RANGE, 0, 0),
            "UnsupportedTlv { kind: 3 }",
        ),
        (
            hda_range,
            words(DB_LINEAR, 0, 0),
            "UnsupportedTlv { kind: 2 }",
        ),
        (
            hda_range,
            words(DB_SCALE, HDA_MINIMUM_DB, HDA_STEP_DB | UNKNOWN_SCALE_FLAG),
            "UnsupportedTlv { kind: 1 }",
        ),
        (
            hda_range,
            words(DB_SCALE, AUDIO_CONTROL_DB_GAIN_MUTE as i32, HDA_STEP_DB),
            "InvalidTlv",
        ),
        (
            hda_range,
            words(DB_MINMAX, 0, -100_i32 as u32),
            "InvalidTlv",
        ),
        (range(5, 4, 0), words(DB_SCALE, 0, 1), "InvalidTlv"),
        (range(0, 4, -1), words(DB_SCALE, 0, 1), "InvalidTlv"),
        (hda_range, too_long, "TlvTooLarge"),
        (
            range(i64::MIN / 2, i64::MAX / 2, 0),
            words(DB_SCALE, 0, 0xffff),
            "InvalidTlv",
        ),
    ];
    for (raw_range, tlv, expected) in cases {
        let error = AudioControlDbMetadata::from_tlv(raw_range, &tlv).unwrap_err();
        assert_eq!(format!("{error:?}"), expected, "{tlv:?}");
    }
}
