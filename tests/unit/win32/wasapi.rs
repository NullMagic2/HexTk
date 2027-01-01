use super::*;

#[test]
fn wave_format_ex_layout_and_math() {
    assert_eq!(size_of::<WaveFormatEx>(), 18);

    let stereo_48k = AudioFormat::new(48_000, 2).unwrap();
    let wf = build_pcm_wave_format(stereo_48k);
    assert_eq!({ wf.w_format_tag }, WAVE_FORMAT_PCM);
    assert_eq!({ wf.n_channels }, 2);
    assert_eq!({ wf.n_samples_per_sec }, 48_000);
    assert_eq!({ wf.w_bits_per_sample }, 16);
    assert_eq!({ wf.n_block_align }, 4);
    assert_eq!({ wf.n_avg_bytes_per_sec }, 192_000);
    assert_eq!({ wf.cb_size }, 0);

    let surround_44k = AudioFormat::new(44_100, 6).unwrap();
    let wf6 = build_pcm_wave_format(surround_44k);
    assert_eq!({ wf6.n_channels }, 6);
    assert_eq!({ wf6.n_block_align }, 12);
    assert_eq!({ wf6.n_avg_bytes_per_sec }, 529_200);
}

#[test]
fn pcm_s16le_to_f32_and_channel_remix_roundtrips() {
    let samples = [i16::MIN, -16_384i16, 0i16, 16_384i16, i16::MAX];
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let floats = pcm_s16le_to_f32_interleaved(&bytes);
    assert_eq!(floats.len(), 5);
    assert!((floats[0] + 1.0).abs() < 1e-6);
    assert!((floats[1] + 0.5).abs() < 1e-6);
    assert_eq!(floats[2], 0.0);
    assert!((floats[3] - 0.5).abs() < 1e-6);
    assert!(floats[4] > 0.999 && floats[4] <= 1.0);

    let mono = [1_000i16, -2_000, 12_345, -30_000];
    let stereo = remix_channels_s16le(&mono, 1, 2);
    assert_eq!(stereo, vec![1_000, 1_000, -2_000, -2_000, 12_345, 12_345, -30_000, -30_000]);
    let back_to_mono = remix_channels_s16le(&stereo, 2, 1);
    assert_eq!(back_to_mono, mono.to_vec());

    let quad = remix_channels_s16le(&[1_000, -1_000], 2, 4);
    assert_eq!(quad, vec![1_000, -1_000, 0, 0]);
    let down = remix_channels_s16le(&[1_000, 2_000, 3_000, 4_000], 4, 2);
    assert_eq!(down, vec![2_000, 3_000]);
    assert!(remix_channels_s16le(&mono, 0, 2).is_empty());
    assert!(remix_channels_s16le(&mono, 1, 0).is_empty());
}

#[test]
fn play_raw_pcm_wasapi_validates_empty_alignment_and_bounds() {
    let fmt = AudioFormat::new(44_100, 2).unwrap();
    assert_eq!(play_raw_pcm_wasapi(fmt, &[]), Ok(()));

    let unaligned = play_raw_pcm_wasapi(fmt, &[0u8; 3]).unwrap_err();
    assert_eq!(unaligned.kind(), ErrorKind::InvalidArgument);

    let bad_fmt = AudioFormat { sample_rate: 44_100, channels: 0 };
    let bad_err = play_raw_pcm_wasapi(bad_fmt, &[0u8; 4]).unwrap_err();
    assert_eq!(bad_err.kind(), ErrorKind::InvalidArgument);

    #[cfg(not(target_os = "windows"))]
    {
        assert!(!probe_wasapi_available());
        let err = play_raw_pcm_wasapi(fmt, &[0u8; 4]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unavailable);
    }
}
