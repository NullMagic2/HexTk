//! Module: hex_toolkit.tests.verify_hex.b3.plan
//! Purpose: Prove AudioRoutePlan on fake sessions and controls: pure recipe validation, ordered
//! single-inflight stages whose owned actions feed the existing asynchronous APIs, completions
//! accepted only for the issued stage, and failed, mismatched or abandoned outcomes that stop
//! the plan while every earlier outcome stays owned.
//! Created: 2026-11-25
//! Architecture: A PCM-only source session on fake device 0 and a standalone control worker
//! supply plan inputs; the test plays the executor by hand, running each action against the
//! fake (route select, target open on device 1, map read, mixer attach and apply).

use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeCard, call_names};
use crate::hex_b3_support::{
    CARD, CHMAP_FL, CHMAP_FR, HEADPHONE_VOLUME, MASTER_SWITCH, MASTER_VOLUME, MONO_VOLUME,
    PLAN_LEVEL, SOURCE_DEVICE, SOURCE_MAP, SPEAKER_MODE, STEREO, TARGET_DEVICE, bare_specification,
    card, control_worker, endpoint, full_specification, pcm_session, proposal, request,
    session_failure, session_reply, switch_binding, volume_binding, worker_card, worker_ids,
    worker_info,
};
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlOpenMode, AudioPcmAccess, AudioPcmDirection,
    AudioPcmFormat, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioRouteChannelMapRequirement,
    AudioRouteMixerRecipe, AudioRoutePlan, AudioRoutePlanAbandonment, AudioRoutePlanAction,
    AudioRoutePlanError, AudioRoutePlanOutcome, AudioRoutePlanStage, AudioRoutePlanState,
    AudioRoutePlanStopReason, AudioRouteSourceRelease, AudioRouteTargetPreparation, AudioSession,
    AudioSessionProposal, ChannelPosition, NativeMixer, NativeMixerBinding, NativeMixerControlRole,
    NativeMixerGain, NativeMixerUpdate, NativeRouteBinding, NativeRouteChoice, NativeRoutes,
    SoundMode,
};

const OTHER_CARD: u32 = CARD + 1;
const RELEASED: AudioRouteSourceRelease = AudioRouteSourceRelease {
    known_owners_released: true,
    local_worker_finished: Some(true),
};

fn refused(
    source: &AudioSession,
    specification: hex_toolkit::AudioRoutePlanSpecification,
) -> AudioRoutePlanError {
    match AudioRoutePlan::new(source.clone(), specification) {
        Ok(_) => panic!("the recipe must be refused"),
        Err(error) => error,
    }
}

fn positions(raw: &[i64]) -> Vec<AudioChannelMapPosition> {
    raw.iter()
        .map(|value| AudioChannelMapPosition::from_raw(*value as u32))
        .collect()
}

fn source(card: &FakeCard) -> AudioSession {
    pcm_session(card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback))
}

/// Complete StopSource and CallerReleaseSource by hand, joining the released worker.
fn retire_source(plan: &mut AudioRoutePlan) {
    let AudioRoutePlanAction::StopSource { session, request } = plan.begin().unwrap() else {
        panic!("stop source first");
    };
    let stopped = block_on(session.pcm_operation(request));
    drop(session);
    assert_eq!(
        plan.complete(AudioRoutePlanOutcome::SourceStopped(stopped))
            .unwrap(),
        AudioRoutePlanState::Ready
    );
    let AudioRoutePlanAction::CallerReleaseSource { session } = plan.begin().unwrap() else {
        panic!("release second");
    };
    assert!(
        plan.source_session().is_none(),
        "the plan handed its source over"
    );
    session.request_shutdown();
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    plan.complete(AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap();
}

/// Run the issued ConfigureTarget action against the fake target endpoint.
fn configure(plan: &mut AudioRoutePlan, card: &FakeCard) -> AudioRoutePlanState {
    let AudioRoutePlanAction::ConfigureTarget { proposal } = plan.begin().unwrap() else {
        panic!("configure");
    };
    assert_eq!(
        proposal.endpoint(),
        endpoint(TARGET_DEVICE, AudioPcmDirection::Playback)
    );
    let target = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);
    plan.complete(AudioRoutePlanOutcome::TargetConfigured(block_on(
        proposal.open(target.factory()),
    )))
    .unwrap()
}

#[test]
fn route_recipes_are_validated_without_any_native_activity() {
    let card = card();
    let source = source(&card);
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let other = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let source_pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let (pcm_calls, control_calls) = (source_pcm.calls().len(), card.calls().len());
    let other_card = worker_card(&control_worker(
        &FakeCard::new(OTHER_CARD).build(),
        AudioControlOpenMode::ReadOnly,
    ));
    let mut zero_rate = request(AudioPcmFormat::Signed16Le);
    zero_rate.rate = 0;
    let source_map = worker_ids(&worker)
        .into_iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    let source_map_info = match crate::hex_b3_support::device_reply(
        &worker,
        hex_toolkit::AudioDeviceRequest::ControlInfo(source_map),
    ) {
        hex_toolkit::AudioDeviceReply::ControlInfo(info) => info,
        other => panic!("{other:?}"),
    };
    let mono = worker_info(&worker, MONO_VOLUME);
    let mono_binding = |position| {
        NativeMixerBinding::new(mono.clone(), &[position], NativeMixerControlRole::Volume).unwrap()
    };
    let with_map = |control, control_subdevice, expected: Vec<AudioChannelMapPosition>| {
        hex_toolkit::AudioRoutePlanSpecification {
            channel_map: Some(AudioRouteChannelMapRequirement {
                control,
                control_subdevice,
                expected_native_positions: expected,
            }),
            ..bare_specification(&worker)
        }
    };
    let with_mixer = |bindings: Vec<NativeMixerBinding>, updates: Vec<NativeMixerUpdate>| {
        hex_toolkit::AudioRoutePlanSpecification {
            mixer: Some(AudioRouteMixerRecipe { bindings, updates }),
            ..bare_specification(&worker)
        }
    };
    let target_map = crate::hex_b3_support::target_map_info(&worker);
    let stereo_map = positions(&[CHMAP_FL, CHMAP_FR]);
    let left_gain = NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::RawStep(PLAN_LEVEL)),
        muted: None,
    };
    use AudioRoutePlanError as E;
    let cases: Vec<(hex_toolkit::AudioRoutePlanSpecification, E)> = vec![
        (
            hex_toolkit::AudioRoutePlanSpecification {
                target_card: other_card,
                ..bare_specification(&worker)
            },
            E::InvalidConfiguration,
        ),
        (
            hex_toolkit::AudioRoutePlanSpecification {
                mode: SoundMode::Surround51,
                ..bare_specification(&worker)
            },
            E::InvalidConfiguration,
        ),
        (
            hex_toolkit::AudioRoutePlanSpecification {
                pcm: zero_rate,
                ..bare_specification(&worker)
            },
            E::InvalidConfiguration,
        ),
        (
            hex_toolkit::AudioRoutePlanSpecification {
                route: Some(
                    NativeRouteBinding::new(
                        worker_info(&worker, SPEAKER_MODE),
                        0,
                        vec![NativeRouteChoice {
                            mode: SoundMode::Surround71,
                            item_index: 2,
                        }],
                    )
                    .unwrap(),
                ),
                ..bare_specification(&worker)
            },
            E::UnmappedMode,
        ),
        (
            with_map(worker_info(&worker, MASTER_VOLUME), 0, stereo_map.clone()),
            E::InvalidMapping,
        ),
        (
            with_map(source_map_info, 0, stereo_map.clone()),
            E::InvalidMapping,
        ),
        (
            with_map(target_map.clone(), 1, stereo_map.clone()),
            E::InvalidMapping,
        ),
        (
            with_map(target_map.clone(), 0, positions(&[CHMAP_FL])),
            E::InvalidMapping,
        ),
        (with_mixer(Vec::new(), Vec::new()), E::InvalidMapping),
        (
            with_mixer(vec![mono_binding(ChannelPosition::FrontCenter)], Vec::new()),
            E::InvalidMapping,
        ),
        (
            with_mixer(
                vec![switch_binding(worker_info(&worker, MASTER_SWITCH))],
                vec![left_gain],
            ),
            E::InvalidMapping,
        ),
        (
            with_mixer(
                vec![volume_binding(worker_info(&worker, MASTER_VOLUME))],
                vec![left_gain, left_gain],
            ),
            E::InvalidMapping,
        ),
        (
            with_mixer(
                vec![volume_binding(worker_info(&worker, MASTER_VOLUME))],
                vec![NativeMixerUpdate {
                    position: ChannelPosition::RearLeft,
                    ..left_gain
                }],
            ),
            E::InvalidMapping,
        ),
        (
            hex_toolkit::AudioRoutePlanSpecification {
                mixer: Some(AudioRouteMixerRecipe {
                    bindings: vec![volume_binding(worker_info(&other, MASTER_VOLUME))],
                    updates: Vec::new(),
                }),
                ..full_specification(&worker)
            },
            E::ForeignControls,
        ),
        (
            with_mixer(
                vec![
                    mono_binding(ChannelPosition::FrontLeft),
                    mono_binding(ChannelPosition::FrontRight),
                ],
                Vec::new(),
            ),
            E::DuplicateControl,
        ),
        (
            with_mixer(
                vec![
                    volume_binding(worker_info(&worker, MASTER_VOLUME)),
                    volume_binding(worker_info(&worker, HEADPHONE_VOLUME)),
                ],
                Vec::new(),
            ),
            E::DuplicateChannel,
        ),
    ];
    for (specification, expected) in cases {
        assert_eq!(refused(&source, specification), expected);
    }
    let full = AudioRoutePlan::new_with_target_preparation(
        source.clone(),
        full_specification(&worker),
        AudioRouteTargetPreparation::Prepare,
    )
    .unwrap();
    use AudioRoutePlanStage as S;
    assert_eq!(
        full.stages(),
        [
            S::StopSource,
            S::CallerReleaseSource,
            S::SelectRoute,
            S::ConfigureTarget,
            S::PrepareTarget,
            S::ObserveCurrentMap,
            S::BindMixer,
            S::ApplyMixer
        ]
    );
    assert_eq!(full.specification().mode, SoundMode::Stereo);
    let bare = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    assert_eq!(
        bare.stages(),
        [S::StopSource, S::CallerReleaseSource, S::ConfigureTarget]
    );
    assert_eq!(
        (bare.state(), bare.stage(), bare.stop_reason()),
        (AudioRoutePlanState::Ready, Some(S::StopSource), None)
    );
    assert!(bare.source_session().unwrap().is_same_session(&source));
    assert!(bare.target_session().is_none() && bare.outcomes().is_empty());
    let attach_only = AudioRoutePlan::new(
        source.clone(),
        with_mixer(
            vec![volume_binding(worker_info(&worker, MASTER_VOLUME))],
            Vec::new(),
        ),
    )
    .unwrap();
    assert_eq!(attach_only.stages().last(), Some(&S::BindMixer));
    assert_eq!(
        source_pcm.calls().len(),
        pcm_calls,
        "planning touches no PCM"
    );
    assert!(
        !call_names(&card.calls()[control_calls..]).contains(&"ELEM_WRITE"),
        "planning writes no control"
    );
    drop((full, bare, attach_only, worker, other));
    crate::hex_b3_support::finish(source);
    assert_clean_process();
}

#[test]
fn every_issued_action_feeds_an_existing_api_and_only_its_matching_outcome_advances() {
    let card = card();
    let source = source(&card);
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mut plan = AudioRoutePlan::new_with_target_preparation(
        source.clone(),
        full_specification(&worker),
        AudioRouteTargetPreparation::Prepare,
    )
    .unwrap();
    drop(source);
    let AudioRoutePlanAction::StopSource { session, request } = plan.begin().unwrap() else {
        panic!("stop source");
    };
    assert!(matches!(request, AudioPcmWorkerRequest::DropStream));
    assert_eq!(plan.state(), AudioRoutePlanState::InFlight);
    assert!(matches!(
        plan.begin(),
        Err(AudioRoutePlanError::InvalidState)
    ));
    let wrong = plan
        .complete(AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap_err();
    assert_eq!(wrong.reason, AudioRoutePlanError::WrongStage);
    assert!(matches!(
        wrong.outcome,
        AudioRoutePlanOutcome::SourceReleased(release) if release == RELEASED
    ));
    let stopped = block_on(session.pcm_operation(request));
    drop(session);
    plan.complete(AudioRoutePlanOutcome::SourceStopped(stopped))
        .unwrap();
    let AudioRoutePlanAction::CallerReleaseSource { session } = plan.begin().unwrap() else {
        panic!("release");
    };
    session.request_shutdown();
    assert_eq!(
        block_on(session.into_pcm_worker().ok().unwrap().completion()),
        Ok(())
    );
    plan.complete(AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap();
    let AudioRoutePlanAction::SelectRoute {
        card: identity,
        binding,
        mode,
    } = plan.begin().unwrap()
    else {
        panic!("route");
    };
    assert_eq!(mode, SoundMode::Stereo);
    card.set_values(SPEAKER_MODE, &[1]);
    let selected = block_on(async {
        let routes = NativeRoutes::attach(worker.clone(), identity, binding).await?;
        routes.select(mode).await
    });
    plan.complete(AudioRoutePlanOutcome::RouteSelected(selected))
        .unwrap();
    assert_eq!(card.values(SPEAKER_MODE), [0]);
    assert_eq!(configure(&mut plan, &card), AudioRoutePlanState::Ready);
    let target = plan.target_session().expect("accepted target").clone();
    assert_eq!(target.declared_positions(), STEREO);
    let AudioRoutePlanAction::PrepareTarget { session, request } = plan.begin().unwrap() else {
        panic!("prepare");
    };
    assert!(session.is_same_session(&target));
    plan.complete(AudioRoutePlanOutcome::TargetPrepared(block_on(
        session.pcm_operation(request),
    )))
    .unwrap();
    drop(session);
    let AudioRoutePlanAction::ObserveCurrentMap {
        session,
        control,
        control_subdevice,
    } = plan.begin().unwrap()
    else {
        panic!("map");
    };
    plan.complete(AudioRoutePlanOutcome::ChannelMapObserved(block_on(
        session.observe_channel_map(worker.clone(), control, control_subdevice),
    )))
    .unwrap();
    drop(session);
    let AudioRoutePlanAction::BindMixer {
        session,
        card: identity,
        bindings,
    } = plan.begin().unwrap()
    else {
        panic!("bind");
    };
    let bound = block_on(NativeMixer::attach(worker.clone(), identity, bindings))
        .map_err(hex_toolkit::AudioSessionError::Mixer)
        .and_then(|mixer| session.bind_mixer(&mixer));
    plan.complete(AudioRoutePlanOutcome::MixerBound(bound))
        .unwrap();
    drop(session);
    assert!(target.mixer_bound());
    let AudioRoutePlanAction::ApplyMixer { session, updates } = plan.begin().unwrap() else {
        panic!("apply");
    };
    let applied = block_on(session.apply_mixer(updates));
    assert_eq!(
        plan.complete(AudioRoutePlanOutcome::MixerApplied(applied))
            .unwrap(),
        AudioRoutePlanState::AllStepsRecorded
    );
    assert_eq!(plan.stage(), None);
    assert!(matches!(
        plan.begin(),
        Err(AudioRoutePlanError::InvalidState)
    ));
    let stages: Vec<AudioRoutePlanStage> = plan.outcomes().iter().map(|o| o.stage()).collect();
    assert_eq!(stages, plan.stages());
    assert_eq!(card.values(MASTER_VOLUME)[0], PLAN_LEVEL);
    assert_eq!(card.values(MASTER_SWITCH), [1, 0]);
    let outcomes = plan.into_outcomes();
    assert_eq!(outcomes.len(), stages.len());
    drop((outcomes, session, worker));
    crate::hex_b3_support::finish(target);
    assert_clean_process();
}

#[test]
fn failed_mismatched_and_abandoned_outcomes_stop_the_plan_and_stay_owned() {
    let card = card();
    let source = source(&card);
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let plan_of = || AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();

    let mut plan = plan_of();
    let completed = plan.complete(AudioRoutePlanOutcome::SourceReleased(RELEASED));
    assert_eq!(
        completed.unwrap_err().reason,
        AudioRoutePlanError::InvalidState
    );
    let _ = plan.begin().unwrap();
    let prepared = session_reply(&source, AudioPcmWorkerRequest::Prepare);
    assert_eq!(
        plan.complete(AudioRoutePlanOutcome::SourceStopped(Ok(prepared)))
            .unwrap(),
        AudioRoutePlanState::Failed
    );
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::ConfirmationMismatch)
    );
    assert_eq!(plan.stage(), Some(AudioRoutePlanStage::StopSource));
    assert!(matches!(
        plan.begin(),
        Err(AudioRoutePlanError::InvalidState)
    ));
    assert!(
        plan.abandon(AudioRoutePlanAbandonment::OutcomeLost)
            .is_err()
    );
    assert!(matches!(
        plan.outcomes(),
        [AudioRoutePlanOutcome::SourceStopped(Ok(
            AudioPcmWorkerReply::Prepared
        ))]
    ));
    drop(plan);

    let mut plan = plan_of();
    let _ = plan.begin().unwrap();
    let failure = session_failure(&source, AudioPcmWorkerRequest::ListControls);
    plan.complete(AudioRoutePlanOutcome::SourceStopped(Err(failure)))
        .unwrap();
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::OperationFailed)
    );
    drop(plan);

    for (release, accepted) in [
        (
            AudioRouteSourceRelease {
                known_owners_released: false,
                local_worker_finished: None,
            },
            false,
        ),
        (
            AudioRouteSourceRelease {
                known_owners_released: true,
                local_worker_finished: Some(false),
            },
            false,
        ),
        (
            AudioRouteSourceRelease {
                known_owners_released: true,
                local_worker_finished: None,
            },
            true,
        ),
    ] {
        let mut plan = plan_of();
        let _ = plan.begin().unwrap();
        plan.complete(AudioRoutePlanOutcome::SourceStopped(Ok(
            AudioPcmWorkerReply::StreamDropped,
        )))
        .unwrap();
        let AudioRoutePlanAction::CallerReleaseSource { session } = plan.begin().unwrap() else {
            panic!("release");
        };
        drop(session);
        let state = plan
            .complete(AudioRoutePlanOutcome::SourceReleased(release))
            .unwrap();
        if accepted {
            assert_eq!(
                state,
                AudioRoutePlanState::Ready,
                "an unobserved join is a gap"
            );
            let _ = plan.begin().unwrap();
            assert_eq!(
                plan.abandon(AudioRoutePlanAbandonment::NotDispatched)
                    .unwrap(),
                AudioRoutePlanState::Failed
            );
            assert!(matches!(
                plan.outcomes().last(),
                Some(AudioRoutePlanOutcome::Abandoned {
                    stage: AudioRoutePlanStage::ConfigureTarget,
                    disposition: AudioRoutePlanAbandonment::NotDispatched
                })
            ));
            assert_eq!(
                plan.stop_reason(),
                Some(AudioRoutePlanStopReason::Abandoned)
            );
        } else {
            assert_eq!(
                plan.stop_reason(),
                Some(AudioRoutePlanStopReason::SourceReleaseIncomplete)
            );
        }
    }
    drop(worker);
    crate::hex_b3_support::finish(source);
    assert_clean_process();
}

#[test]
fn target_confirmations_check_access_map_prefix_mixer_readback_and_route_mode() {
    let card = card();
    let source = source(&card);
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let target = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);

    let mut plan = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    retire_source_shared(&mut plan);
    let _ = plan.begin().unwrap();
    let planar = block_on(
        AudioSessionProposal::new_with_access(
            endpoint(TARGET_DEVICE, AudioPcmDirection::Playback),
            request(AudioPcmFormat::Signed16Le),
            AudioPcmAccess::RwNonInterleaved,
        )
        .unwrap()
        .open(target.factory()),
    );
    plan.complete(AudioRoutePlanOutcome::TargetConfigured(planar))
        .unwrap();
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::ConfirmationMismatch),
        "an otherwise identical planar target is refused"
    );
    assert!(plan.target_session().is_none());
    drop(plan);
    assert!(
        eventually(|| !target.is_open()),
        "the refused target lived in the retained outcome until the plan dropped"
    );

    let swapped = hex_toolkit::AudioRoutePlanSpecification {
        channel_map: Some(AudioRouteChannelMapRequirement {
            control: crate::hex_b3_support::target_map_info(&worker),
            control_subdevice: 0,
            expected_native_positions: positions(&[CHMAP_FR, CHMAP_FL]),
        }),
        ..bare_specification(&worker)
    };
    let mut plan = AudioRoutePlan::new(source.clone(), swapped).unwrap();
    retire_source_shared(&mut plan);
    assert_eq!(configure(&mut plan, &card), AudioRoutePlanState::Ready);
    let AudioRoutePlanAction::ObserveCurrentMap {
        session,
        control,
        control_subdevice,
    } = plan.begin().unwrap()
    else {
        panic!("map");
    };
    let observed =
        block_on(session.observe_channel_map(worker.clone(), control, control_subdevice));
    assert_eq!(
        observed.as_ref().unwrap().positions(),
        positions(&[CHMAP_FL, CHMAP_FR])
    );
    plan.complete(AudioRoutePlanOutcome::ChannelMapObserved(observed))
        .unwrap();
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::ConfirmationMismatch)
    );
    drop(session);
    let configured = plan.target_session().unwrap().clone();
    drop(plan);
    crate::hex_b3_support::finish(configured);

    let mixer_only = hex_toolkit::AudioRoutePlanSpecification {
        mixer: full_specification(&worker).mixer,
        ..bare_specification(&worker)
    };
    let mut plan = AudioRoutePlan::new(source.clone(), mixer_only).unwrap();
    retire_source_shared(&mut plan);
    configure(&mut plan, &card);
    let AudioRoutePlanAction::BindMixer {
        session,
        card: identity,
        bindings,
    } = plan.begin().unwrap()
    else {
        panic!("bind");
    };
    let mixer = block_on(NativeMixer::attach(worker.clone(), identity, bindings)).unwrap();
    plan.complete(AudioRoutePlanOutcome::MixerBound(
        session.bind_mixer(&mixer),
    ))
    .unwrap();
    drop(session);
    let AudioRoutePlanAction::ApplyMixer {
        session,
        mut updates,
    } = plan.begin().unwrap()
    else {
        panic!("apply");
    };
    updates[0].gain = Some(NativeMixerGain::RawStep(PLAN_LEVEL + 1));
    let applied = block_on(session.apply_mixer(updates));
    assert!(
        applied
            .as_ref()
            .unwrap()
            .confirmed
            .iter()
            .all(|c| c.matches_requested)
    );
    plan.complete(AudioRoutePlanOutcome::MixerApplied(applied))
        .unwrap();
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::ConfirmationMismatch),
        "a readback that differs from the recipe's raw step is a mismatch"
    );
    let configured = plan.target_session().unwrap().clone();
    drop((plan, session, mixer));
    crate::hex_b3_support::finish(configured);

    let route_only = hex_toolkit::AudioRoutePlanSpecification {
        route: full_specification(&worker).route,
        ..bare_specification(&worker)
    };
    let mut plan = AudioRoutePlan::new(source.clone(), route_only).unwrap();
    retire_source_shared(&mut plan);
    let AudioRoutePlanAction::SelectRoute {
        card: identity,
        binding,
        ..
    } = plan.begin().unwrap()
    else {
        panic!("route");
    };
    let other_mode = block_on(async {
        NativeRoutes::attach(worker.clone(), identity, binding)
            .await?
            .select(SoundMode::Surround51)
            .await
    });
    plan.complete(AudioRoutePlanOutcome::RouteSelected(other_mode))
        .unwrap();
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::ConfirmationMismatch)
    );
    assert!(!target.is_open(), "no target opened after the mismatch");
    drop(plan);
    drop(worker);
    crate::hex_b3_support::finish(source);
    assert_clean_process();
}

/// Like retire_source, for plans whose source session other plans still share.
fn retire_source_shared(plan: &mut AudioRoutePlan) {
    let _ = plan.begin().unwrap();
    plan.complete(AudioRoutePlanOutcome::SourceStopped(Ok(
        AudioPcmWorkerReply::StreamDropped,
    )))
    .unwrap();
    let AudioRoutePlanAction::CallerReleaseSource { session } = plan.begin().unwrap() else {
        panic!("release");
    };
    drop(session);
    plan.complete(AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap();
}

#[test]
fn a_hand_run_bare_plan_retires_the_source_before_the_target_opens() {
    let card = card();
    let source_pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let worker = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let mut plan = AudioRoutePlan::new(source(&card), bare_specification(&worker)).unwrap();
    retire_source(&mut plan);
    assert!(
        !source_pcm.is_open(),
        "the joined source worker closed its node"
    );
    assert!(call_names(&source_pcm.calls()).contains(&"DROP"));
    assert_eq!(
        configure(&mut plan, &card),
        AudioRoutePlanState::AllStepsRecorded
    );
    let target = plan.target_session().unwrap().clone();
    assert_eq!(
        target.configuration().info().endpoint,
        endpoint(TARGET_DEVICE, AudioPcmDirection::Playback)
    );
    drop((plan, worker));
    crate::hex_b3_support::finish(target);
    assert_clean_process();
}
