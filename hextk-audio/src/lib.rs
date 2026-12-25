//! Module: hextk_audio
//! Purpose: Optional native Linux audio subsystem for HexTk.

#![deny(unsafe_code)]

pub use hex_toolkit::audio;
pub use hex_toolkit::pulse_native;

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
pub use native_routes::{
    NativeRouteBinding, NativeRouteChoice, NativeRouteError, NativeRouteFailure, NativeRouteFuture,
    NativeRouteObservation, NativeRouteSelection, NativeRoutes,
};
