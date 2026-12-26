//! Module: hextk_audio
//! Purpose: Optional native Linux audio subsystem for HexTk.

#![deny(unsafe_code)]

pub use hex_toolkit::audio;
pub use hex_toolkit::pulse_native;

pub mod accel;
pub mod biquad;
pub mod compress_offload;
pub mod gpu_dsp;
pub mod hrtf;
pub mod openal_bridge;
pub mod simd;
pub mod spatial;
pub mod wasapi_offload;
pub mod audio_channel_map;
pub mod audio_device;
pub mod audio_device_worker;
pub mod audio_direct;
pub mod audio_inventory;
pub mod audio_pcm;
pub mod audio_pcm_worker;
pub mod audio_policy;
pub mod audio_process;
pub mod audio_realtime;
pub mod audio_receiver;
pub mod audio_resample;
pub mod audio_route_executor;
pub mod audio_route_plan;
pub mod audio_service;
pub mod audio_session;
pub mod audio_stream;
pub mod native_mixer;
pub mod native_routes;

pub use audio_channel_map::{
    AUDIO_CHANNEL_MAP_DRIVER_SPECIFIC, AUDIO_CHANNEL_MAP_PHASE_INVERSE,
    AUDIO_CHANNEL_MAP_POSITION_MASK, AudioChannelMap, AudioChannelMapCatalog, AudioChannelMapError,
    AudioChannelMapKind, AudioChannelMapPosition, AudioChannelMapStandardPosition,
    MAX_AUDIO_CHANNEL_MAP_CHANNELS, MAX_AUDIO_CHANNEL_MAP_TLV_BYTES, MAX_AUDIO_CHANNEL_MAPS,
};
pub use audio_process::{
    MAX_PCM_MIX_STREAMS, MAX_PCM_RAMP_FRAMES, MAX_PCM_ROUTING_GAIN, PcmMixInput,
    PcmMixOutputPolicy, PcmMixPlanReplacementError, PcmMixSourcePlan, PcmMixer, PcmMixingError,
    PcmMixingPlan, PcmProcessingError, PcmProcessingPlan, PcmRampProcessor, PcmRampRetargetError,
    PcmRampSnapshot, PcmRampTransactionError, PcmRingMixError, PcmRingMixProgress,
    PcmRingMixSourceProgress, PcmRingMixStep, PcmRingMixUnderrun, PcmRingMixer,
    PcmRingMixerCreateError, PcmRingMixerParts, PcmRoutingMatrix,
};
pub use audio_stream::{
    MAX_PCM_FRAME_POOL_BLOCKS, MAX_PCM_STREAM_CHANNELS, PcmConsumer, PcmConsumerReadiness,
    PcmConsumerStats, PcmFrameLease, PcmFramePool, PcmFramePoolError, PcmProducer,
    PcmProducerStats, PcmRead, PcmStreamError, PcmUnderflow, pcm_stream,
};
pub use audio_resample::{
    MAX_PCM_RESAMPLE_PHASES, MAX_PCM_RESAMPLE_RATIO, PCM_RESAMPLE_FILTER_TAPS, PcmResampleBlocked,
    PcmResampleConfig, PcmResampleError, PcmResampleFilterInfo, PcmResampleOutput,
    PcmResamplePhase, PcmResampleProgress, PcmResampleRateChange, PcmResampleState, PcmResampler,
};
pub use audio_device::{
    AUDIO_CONTROL_CARD_ID_BYTES, AUDIO_CONTROL_ENUMERATED_NAME_BYTES,
    AUDIO_CONTROL_EVENT_PAYLOAD_BYTES, AUDIO_CONTROL_EVENT_RECORD_BYTES,
    AUDIO_CONTROL_ID_NAME_BYTES, AudioControlChannelMap, AudioControlCharacterNode,
    AudioControlCurrentChannelMap, AudioControlDevice, AudioControlEldObservation,
    AudioControlEnumeratedItem, AudioControlEvent, AudioControlEventChanges, AudioControlEventRead,
    AudioControlEventSource, AudioControlId, AudioControlInfo, AudioControlIntegerRange,
    AudioControlInterface, AudioControlJackObservation, AudioControlLockAction, AudioControlNode,
    AudioControlOpenMode, AudioControlPcmAssociation, AudioControlPcmEndpointId,
    AudioControlPcmEndpointInfo, AudioControlPcmProbe, AudioControlProtocol, AudioControlType,
    AudioControlValues, AudioDeviceCard, AudioDeviceError, MAX_AUDIO_CONTROL_CARD_INDEX,
    MAX_AUDIO_CONTROL_EVENTS, MAX_AUDIO_CONTROL_VALUES, MAX_AUDIO_ELD_BYTES,
};
pub use audio_device::{
    AUDIO_CONTROL_DB_GAIN_MUTE, AudioControlDbFiniteRange, AudioControlDbFormat,
    AudioControlDbGain, AudioControlDbMetadata, AudioControlDbRounding, AudioControlTlv,
    MAX_AUDIO_CONTROL_TLV_BYTES,
};
pub use audio_device_worker::{
    AudioDeviceFuture, AudioDeviceRejection, AudioDeviceReply, AudioDeviceRequest,
    AudioDeviceSubmissionError, AudioDeviceWorker, AudioDeviceWorkerError,
    MAX_AUDIO_DEVICE_REQUESTS, WeakAudioDeviceWorker,
};
pub use audio_direct::{
    AudioBackendCommitError, AudioBackendDirectPreparationError, AudioBackendFault,
    AudioBackendGainPolicy, AudioBackendHealth, AudioBackendKind, AudioBackendMigrationEndpoint,
    AudioBackendMigrationError, AudioBackendMigrationFailure, AudioBackendMigrationFuture,
    AudioBackendMigrationMapping, AudioBackendMigrationOptions, AudioBackendResource,
    AudioBackendRevision, AudioBackendRouteConsent, AudioBackendSwitchboard,
    DEFAULT_DIRECT_AUDIO_ACTIVITY_MAX_AGE, DirectAudioControlSelector, DirectAudioControls,
    DirectAudioError, DirectAudioFuture, DirectAudioMapPolicy, DirectAudioModeAvailability,
    DirectAudioModeCandidate, DirectAudioModeCatalog, DirectAudioModeObservation,
    DirectAudioModeSelection, DirectAudioOpenRequest, DirectAudioOwnership, DirectAudioPcmResult,
    DirectAudioPumpReplacementControls, DirectAudioPumpReplacementError, DirectAudioPumpStep,
    DirectAudioRecovery, DirectAudioRegistry, DirectAudioRouteBinding,
    DirectAudioRouteConfiguration, DirectAudioRouteEvidence, DirectAudioRouteRequirement,
    DirectAudioSamplePolicy, DirectAudioServicePump, DirectAudioServicePumpParts,
    DirectAudioSession, DirectAudioSnapshot, DirectAudioWrite, PreparedAudioBackend,
    dispatch_audio_on_context,
};
pub use audio_inventory::{
    AudioActivityConflict, AudioActivityPolicy, AudioActivityScope, AudioCardActivity,
    AudioCardActivityFuture, AudioCardActivityProbe, AudioEndpointActivity,
    AudioIdentityPersistence, AudioInventory, AudioInventoryAdmission, AudioInventoryCard,
    AudioInventoryCardToken, AudioInventoryChange, AudioInventoryEndpoint,
    AudioInventoryEndpointToken, AudioInventoryError, AudioInventoryEvent,
    AudioInventoryKernelAction, AudioInventoryKernelEvent, AudioInventoryMonitor,
    AudioInventoryScanIssue, AudioInventorySnapshot, AudioNodeMetadata, AudioOwnedSubstream,
    AudioPhysicalIdentity, AudioSubstreamActivity, AudioSubstreamActivityState,
    MAX_AUDIO_ACTIVITY_BYTES, MAX_AUDIO_ACTIVITY_SUBSTREAMS,
};
pub use audio_pcm::{
    AUDIO_PCM_ACCESS_RW_INTERLEAVED, AUDIO_PCM_ACCESS_RW_NONINTERLEAVED, AUDIO_PCM_INTERVAL_EMPTY,
    AUDIO_PCM_INTERVAL_INTEGER, AUDIO_PCM_INTERVAL_OPEN_MAXIMUM, AUDIO_PCM_INTERVAL_OPEN_MINIMUM,
    AUDIO_PCM_NATIVE_MASK_BITS, AUDIO_PCM_NATIVE_MASK_WORDS, AUDIO_PCM_PACKED24_SAMPLE_BYTES,
    AUDIO_PCM_POINTER_UNION_WORDS, AUDIO_PCM_SOFTWARE_RESERVED_BYTES, AUDIO_PCM_SUBFORMAT_STANDARD,
    AudioPcmAcceptedConfig, AudioPcmAccess, AudioPcmAudioTimestamp, AudioPcmAudioTimestampType,
    AudioPcmCapabilities, AudioPcmChannelLayoutRecord, AudioPcmChannelMapWriteError,
    AudioPcmCharacterNode, AudioPcmDelayOutcome, AudioPcmDelayUnavailable, AudioPcmDevice,
    AudioPcmDirection, AudioPcmDrainOutcome, AudioPcmEndpoint, AudioPcmError, AudioPcmFormat,
    AudioPcmHardwareParameters, AudioPcmInfo, AudioPcmIntervalParameter, AudioPcmMaskParameter,
    AudioPcmNativeInterval, AudioPcmNativeMask, AudioPcmPauseOutcome, AudioPcmPointerMoveKind,
    AudioPcmPointerQuery, AudioPcmPointerSnapshot, AudioPcmProtocol, AudioPcmRateRatio,
    AudioPcmRawTimestamp, AudioPcmRealtimeTimestamp, AudioPcmRefineRequest, AudioPcmRequest,
    AudioPcmResumeOutcome, AudioPcmSoftwareParameters, AudioPcmSoftwareThresholds, AudioPcmState,
    AudioPcmStatus, AudioPcmStream, AudioPcmSystemTimestamp, AudioPcmThreshold,
    AudioPcmTimestampClock, AudioPcmTimestampOutcome, AudioPcmTimestampRequest,
    AudioPcmTimestampSnapshot, AudioPcmTimestampUnavailable, AudioPcmTransfer,
    MAX_AUDIO_PCM_CARD_INDEX, MAX_AUDIO_PCM_DEVICE_INDEX, MAX_AUDIO_PCM_RATE,
    MIN_AUDIO_PCM_PERIODS,
};
pub use audio_pcm::AUDIO_PCM_ACCESS_MMAP_INTERLEAVED;
pub use audio_pcm_worker::{
    AudioPcmFuture, AudioPcmRejection, AudioPcmStreamingCancellation, AudioPcmStreamingCompletion,
    AudioPcmStreamingFailure, AudioPcmStreamingFuture, AudioPcmStreamingProgress,
    AudioPcmStreamingTermination, AudioPcmSubmissionError, AudioPcmWorker,
    AudioPcmWorkerCompletionError, AudioPcmWorkerCompletionFuture, AudioPcmWorkerCreateError,
    AudioPcmWorkerDeviceFactoryError, AudioPcmWorkerDevices, AudioPcmWorkerError,
    AudioPcmWorkerJoinError, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioPcmWorkerState,
    AudioPcmWorkerStatus, MAX_AUDIO_PCM_REQUESTS, WeakAudioPcmWorker,
};
pub use audio_pcm_worker::{
    AudioPcmBridgeCancellation, AudioPcmBridgeCaptureEnd, AudioPcmBridgeCompletion,
    AudioPcmBridgeCreateError, AudioPcmBridgeCreateReason, AudioPcmBridgeEndpoint,
    AudioPcmBridgeFailure, AudioPcmBridgeFailureCause, AudioPcmBridgeFuture,
    AudioPcmBridgeProcessingPlanError, AudioPcmBridgeProcessingPlanReason, AudioPcmBridgeProgress,
    AudioPcmBridgeRampEnableError, AudioPcmBridgeRecovery, AudioPcmBridgeResampleEnableError,
    AudioPcmBridgeResampleEnableReason, AudioPcmBridgeResampleRecovery, AudioPcmBridgeStop,
    AudioPcmBridgeStorage, AudioPcmWorkerClosedError, AudioPcmWorkerClosedFuture,
    PcmNotifiedConsumer, PcmNotifiedProducer, pcm_notified_stream,
};
pub use audio_pcm_worker::{
    AudioPcmMixAlignment, AudioPcmMixOwnedInput, AudioPcmMixPlaybackCancellation,
    AudioPcmMixPlaybackCreateError, AudioPcmMixPlaybackCreateReason, AudioPcmMixPlaybackError,
    AudioPcmMixPlaybackFault, AudioPcmMixPlaybackFuture, AudioPcmMixPlaybackNative,
    AudioPcmMixPlaybackOutcome, AudioPcmMixResampleReason, AudioPcmMixResampleTail,
    AudioPcmMixResampledCreateError, AudioPcmMixResampledSource, AudioPcmMixResamplingRecovery,
    AudioPcmRingPlayback, AudioPcmRingPlaybackBlock, AudioPcmRingPlaybackCause,
    AudioPcmRingPlaybackContinueError, AudioPcmRingPlaybackControl,
    AudioPcmRingPlaybackCreateError, AudioPcmRingPlaybackCreateReason, AudioPcmRingPlaybackError,
    AudioPcmRingPlaybackEvent, AudioPcmRingPlaybackNext, AudioPcmRingPlaybackNotifiedCreateError,
    AudioPcmRingPlaybackNotifiedCreateReason, AudioPcmRingPlaybackPlanError,
    AudioPcmRingPlaybackRecovery,
};
pub use audio_pcm_worker::{
    AudioPcmMixerBridge, AudioPcmMixerBridgeBindError, AudioPcmMixerBridgeBinding,
    AudioPcmMixerBridgeError, AudioPcmMixerBridgeFault, AudioPcmMixerBridgeOutcome,
};
pub use audio_policy::{
    AudioPolicyChannel, AudioPolicyDocument, AudioPolicyError, AudioPolicyIdentityConsent,
    AudioPolicyRecord,
};
pub use audio_realtime::{
    AudioRealtimeConfiguration, AudioRealtimeControlError, AudioRealtimeCounters,
    AudioRealtimeCreateError, AudioRealtimeCreateReason, AudioRealtimeFault, AudioRealtimeParts,
    AudioRealtimePhase, AudioRealtimeStep, AudioRealtimeStepKind, AudioRealtimeStream,
    AudioRealtimeTransport,
};
pub use audio_receiver::{
    AudioEld, AudioEldDescriptor, AudioReceiverConnection, AudioReceiverError, AudioReceiverFormat,
    AudioReceiverObservation, MAX_AUDIO_ELD_MONITOR_NAME, MAX_AUDIO_RECEIVER_CHANNELS,
};
pub use audio_route_executor::{
    AudioRouteExecutor, AudioRouteExecutorAdmissionError, AudioRouteExecutorError,
    AudioRouteExecutorInputs, AudioRouteExecutorProgress, AudioRouteExecutorRecovery,
    AudioRouteExecutorResources, AudioRoutePcmFactory,
};
pub use audio_route_plan::{
    AudioRouteChannelMapRequirement, AudioRouteMixerRecipe, AudioRoutePlan,
    AudioRoutePlanAbandonment, AudioRoutePlanAction, AudioRoutePlanCompletionRejection,
    AudioRoutePlanError, AudioRoutePlanOutcome, AudioRoutePlanSpecification, AudioRoutePlanStage,
    AudioRoutePlanState, AudioRoutePlanStopReason, AudioRouteSourceRelease,
    AudioRouteTargetPreparation,
};
pub use audio_service::{
    AudioService, AudioServiceBackend, AudioServiceClient, AudioServiceConfig, AudioServiceError,
    AudioServiceFormat, AudioServiceFuture, AudioServiceMixReport, AudioServiceMixer,
    AudioServiceReply, AudioServiceRequest, AudioServiceStatus, AudioServiceStreamHandle,
};
pub use audio_session::{
    AudioSession, AudioSessionConfiguration, AudioSessionError, AudioSessionFuture,
    AudioSessionPcmFailure, AudioSessionPcmFuture, AudioSessionProposal,
    AudioSessionRecoveryFuture, AudioSessionRecoveryOutcome, AudioSessionRecoveryPolicy,
    AudioSessionRecoveryStage, AudioSessionRecoveryWouldBlock,
};
pub use native_mixer::{
    NativeMixer, NativeMixerApplyReport, NativeMixerBinding, NativeMixerChannelState,
    NativeMixerControlCommit, NativeMixerControlRole, NativeMixerError, NativeMixerFailure,
    NativeMixerFuture, NativeMixerGain, NativeMixerMuteCapability, NativeMixerMuteObservation,
    NativeMixerMuteScope, NativeMixerSnapshot, NativeMixerUpdate, NativeMixerVolumeObservation,
};
pub use accel::{
    ACCEL_LATENCY_WINDOW, AlsaCompressCaps, AudioAccelCapabilities, AudioAccelConfig,
    AudioAccelController, AudioAccelFeatures, AudioAccelPlan, AudioAccelPolicy, AudioAccelStats,
    AudioAccelStatus, AudioAccelTelemetry, AudioDspBackend, AudioFallbackReason, AudioOutputMode,
    AudioParityError, AudioParityReport, AudioSpatialBackend, AudioWorkloadHint,
    DEFAULT_GPU_COMPUTE_VOICE_THRESHOLD, DEFAULT_GPU_MAX_RMS_DRIFT, DEFAULT_SIMD_MAX_RMS_DRIFT,
    SimdIsa, SpatialAudioCaps, VulkanAudioComputeCaps, WasapiAccelCaps, gpu_audio_acceleration,
    hardware_dsp_offload, reset_sound_acceleration, resolve_accel_plan, resolve_global_accel_plan,
    set_gpu_audio_acceleration, set_hardware_dsp_offload, set_simd_acceleration,
    set_sound_acceleration, set_sound_acceleration_config, set_sound_acceleration_policy,
    set_spatial_hardware_acceleration, simd_acceleration, sound_acceleration,
    sound_acceleration_config, sound_acceleration_observable, spatial_hardware_acceleration,
    toggle_sound_acceleration, verify_rms_drift,
};
pub use biquad::{
    BiquadBank, BiquadCascade, BiquadCoefficients, BiquadFilterType, MAX_BIQUAD_LANES,
};
pub use compress_offload::{
    CompressAvail, CompressBackend, CompressCaps, CompressCodec, CompressCodecCaps,
    CompressDirection, CompressError, CompressGaplessMetadata, CompressOffloadSession,
    CompressParams, CompressStreamState, CompressTimestamp, CompressUapiLayout,
    CompressWriteReport, DEFAULT_COMPRESS_FRAGMENT_SIZE, DEFAULT_COMPRESS_FRAGMENTS,
    MAX_NUM_BITRATES, MAX_NUM_CODEC_DESCRIPTORS, MAX_NUM_CODECS, MAX_NUM_SAMPLE_RATES,
    MockCompressBackend, MockCompressOp, NativeLinuxCompressBackend, NativePollOutcome,
    SND_AUDIOCODEC_AAC, SND_AUDIOCODEC_ALAC, SND_AUDIOCODEC_FLAC, SND_AUDIOCODEC_MP3,
    SND_AUDIOCODEC_OPUS_RAW, SND_AUDIOCODEC_PCM, SND_AUDIOCODEC_VORBIS, SND_COMPRESS_ACCEL,
    SND_COMPRESS_CAPTURE, SND_COMPRESS_PLAYBACK, SNDRV_COMPRESS_AVAIL, SNDRV_COMPRESS_AVAIL64,
    SNDRV_COMPRESS_DRAIN, SNDRV_COMPRESS_ENCODER_DELAY, SNDRV_COMPRESS_ENCODER_PADDING,
    SNDRV_COMPRESS_GET_CAPS, SNDRV_COMPRESS_GET_CODEC_CAPS, SNDRV_COMPRESS_GET_METADATA,
    SNDRV_COMPRESS_GET_PARAMS, SNDRV_COMPRESS_IOCTL_VERSION, SNDRV_COMPRESS_NEXT_TRACK,
    SNDRV_COMPRESS_PARTIAL_DRAIN, SNDRV_COMPRESS_PAUSE, SNDRV_COMPRESS_RESUME,
    SNDRV_COMPRESS_SET_METADATA, SNDRV_COMPRESS_SET_PARAMS, SNDRV_COMPRESS_START,
    SNDRV_COMPRESS_STOP, SNDRV_COMPRESS_TSTAMP, SNDRV_COMPRESS_TSTAMP64, SNDRV_COMPRESS_VERSION,
    SofCompressNode, SofControlKind, SofDspCardInfo, SofDspTopology, SofDspVendor,
    SofHardwareControlHint, classify_sof_kcontrols, discover_sof_dsp_topology,
    discover_sof_dsp_topology_in, parse_compress_node_name, uapi_layout,
};
pub use gpu_dsp::{
    DEFAULT_CONVOLVE_PARTITION_SIZE, GPU_DEADLINE_BUDGET_RATIO, GPU_FALLBACK_CROSSFADE_FRAMES,
    GpuAudioBackend, GpuAudioBackendError, GpuAudioEngine, GpuDispatchReport, GpuHrtfSourceInput,
    GpuMixVoiceInput, MAX_GPU_CONVOLVE_FFT_SIZE, MAX_GPU_CONVOLVE_IR_SECONDS, MAX_GPU_MIX_BUSES,
    MockGpuAudioBackend, SimulatedVulkanGpuBackend, UniformPartitionedConvolver,
    VulkanGpuAudioBackend, apply_cosine_crossfade_interleaved, apply_cosine_crossfade_planar,
    compute_gpu_block_budget_us, direct_time_domain_convolve, hrtf_convolve_batch_cpu_simd,
    hrtf_convolve_batch_scalar, mix_voices_cpu_simd, mix_voices_scalar_reference,
    radix2_fft_in_place,
};
pub use hrtf::{
    HRTF_AZIMUTH_COUNT, HRTF_ELEVATION_COUNT, HRTF_ELEVATIONS_DEG, HRTF_TAP_COUNT, HrtfDataset,
    HrtfSample, KEMAR_HEAD_RADIUS_METERS, SPEED_OF_SOUND_MPS, woodworth_itd_samples,
};
pub use openal_bridge::{
    AL_AIR_ABSORPTION_FACTOR, AL_AUXILIARY_SEND_FILTER, AL_CONE_INNER_ANGLE, AL_CONE_OUTER_ANGLE,
    AL_CONE_OUTER_GAIN, AL_DIRECTION, AL_DOPPLER_FACTOR, AL_EFFECT_REVERB, AL_EXPONENT_DISTANCE,
    AL_EXPONENT_DISTANCE_CLAMPED, AL_GAIN, AL_INVERSE_DISTANCE, AL_INVERSE_DISTANCE_CLAMPED,
    AL_LINEAR_DISTANCE, AL_LINEAR_DISTANCE_CLAMPED, AL_MAX_DISTANCE, AL_ORIENTATION, AL_POSITION,
    AL_REFERENCE_DISTANCE, AL_ROLLOFF_FACTOR, AL_SPEED_OF_SOUND, AL_VELOCITY,
    ALC_HRTF_DENIED_SOFT, ALC_HRTF_DISABLED_SOFT, ALC_HRTF_ENABLED_SOFT, ALC_HRTF_SOFT,
    ALC_HRTF_STATUS_SOFT, ALC_MONO_SOURCES, ALC_STEREO_SOURCES, MockOpenAlBridge,
    NativeOpenAlBridge, OpenAlBridgeBackend, OpenAlBridgeError, OpenAlCaps, OpenAlListenerState,
    OpenAlSourceState, probe_openal_caps,
};
pub use simd::{SimdDsp, SimdDspVtable};
pub use spatial::{
    AudioListener, AudioScene, AudioSource3D, DistanceModel, MAX_SPATIAL_ITD_FRAMES,
    MockWindowsSpatialBackend, NativeWindowsSpatialBackend, SoundCone, SpatialBackendMode,
    SpatialRenderReport, SpatialSourceEval, Vec3, WindowsSpatialBackend, evaluate_source_3d,
};
pub use wasapi_offload::{
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
    AUDCLNT_E_OUT_OF_OFFLOAD_RESOURCES, AUDCLNT_E_RAW_MODE_UNSUPPORTED,
    AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_UNSUPPORTED_FORMAT, AUDCLNT_SHAREMODE_EXCLUSIVE,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDCLNT_STREAMOPTIONS_AMBISONICS, AUDCLNT_STREAMOPTIONS_MATCH_FORMAT,
    AUDCLNT_STREAMOPTIONS_NONE, AUDCLNT_STREAMOPTIONS_RAW, AVRT_PRIORITY_CRITICAL,
    AudioClientProperties, AudioStreamCategory, CLSID_MMDEVICE_ENUMERATOR,
    DEFAULT_BUFFER_DURATION_HNS, Guid, HNS_PER_MILLISECOND, HNS_PER_SECOND, IID_IAUDIO_CLIENT,
    IID_IAUDIO_CLIENT2, IID_IAUDIO_CLIENT3, IID_IAUDIO_RENDER_CLIENT, IID_IMMDEVICE_ENUMERATOR,
    IID_ISIMPLE_AUDIO_VOLUME, MockWasapiBackend, WASAPI_DEFAULT_OFFLOAD_BUFFER_HNS,
    WASAPI_DEFAULT_SHARED_BUFFER_HNS, WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS,
    WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS, WASAPI_MAX_VOLUME, WASAPI_MIN_VOLUME, WAVE_FORMAT_PCM,
    WasapiBackendError, WasapiEndpointCaps, WasapiOffloadSession, WasapiOpenAttempt,
    WasapiOpenOutcome, WasapiOpenedStream, WasapiProbeResult, WasapiPumpReport,
    WasapiStreamBackend, WasapiStreamConfig, WasapiStreamMode, WaveFormatEx,
    align_exclusive_period_hns, build_pcm_wave_format, clamp_offload_duration_hns, frames_to_hns,
    hns_to_frames,
};
pub use native_routes::{
    NativeRouteBinding, NativeRouteChoice, NativeRouteError, NativeRouteFailure, NativeRouteFuture,
    NativeRouteObservation, NativeRouteSelection, NativeRoutes,
};
