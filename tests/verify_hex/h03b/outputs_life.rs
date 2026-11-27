//! Module: hex_toolkit.tests.verify_hex.h03b.outputs_life
//! Purpose: Prove output binding rendering and output worker lifecycles: bindings render at
//! their scale and profile after their snapshot and connection are gone, ICC qualification
//! gates bindings, and worker discovery, watch and scale jobs refuse stale or foreign input.
//! Created: 2026-11-25
//! Architecture: Xvfb exposes one RandR output covering the root; root ICC data written by a
//! test is removed by the round-one guard. Rendering uses the CPU software renderer only.

use crate::hex_h03_native::{IccGuard, icc_profile, write_root_icc};
use crate::hex_h03b_support::{connect, wait};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::managed_renderer::{ManagedVectorFinalCache, ManagedVectorFinalPolicy};
use hex_toolkit::renderer::{FillMode, RenderFill, Renderer};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_render::VectorCoverage;
use hex_toolkit::x11::X11Error;
use hex_toolkit::x11::outputs::{
    X11OutputFrame, X11OutputIccState, X11OutputOptions, X11OutputRule, X11OutputTracker,
    X11OutputVectorError, X11OutputVectorFrame,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker, X11WorkerError};

const PREDEFINED_CARDINAL: u32 = 6;

fn scaled(name: &str, numerator: u32, denominator: u32) -> X11OutputOptions {
    X11OutputOptions {
        rules: vec![X11OutputRule {
            name: name.to_owned(),
            scale: Some(ScaleFactor::new(numerator, denominator).unwrap()),
            profile: None,
            root_icc_property: None,
        }],
        ..X11OutputOptions::default()
    }
}

fn white() -> ProfiledColor {
    ProfiledColor::from_pixel(RgbaPixel::new(255, 255, 255, 255), RgbProfile::Srgb)
}

fn fill() -> RenderFill {
    RenderFill {
        rectangle: PixelRect::new(0, 0, 2, 2).unwrap(),
        color: ProfiledColor::from_pixel(RgbaPixel::new(255, 0, 0, 255), RgbProfile::Srgb),
        mode: FillMode::Replace,
    }
}

#[test]
fn output_bindings_render_at_their_scale_after_snapshots_and_connections_end() {
    let _guard = IccGuard;
    let mut writer = connect();
    let root = writer.peer_window(writer.screen().root).unwrap();
    let icc = crate::hex_h03b_support::atom(&mut writer, "_ICC_PROFILE");
    writer.delete_property(root, icc).unwrap();
    writer.synchronize().unwrap();
    let mut connection = connect();
    let name = connection
        .discover_outputs(&X11OutputOptions::default())
        .unwrap()
        .outputs[0]
        .name
        .clone();
    let mut tracker = X11OutputTracker::default();
    tracker
        .commit(connection.discover_outputs(&scaled(&name, 2, 1)).unwrap())
        .unwrap();
    let screen = PixelRect::new(0, 0, 10, 10).unwrap();
    let binding = tracker
        .binding_for_rect(screen, RgbProfile::Srgb)
        .unwrap()
        .unwrap();
    assert!(
        binding.profile.is_none(),
        "an absent profile uses the working profile"
    );

    let renderer = Renderer::software();
    let logical = PixelDimensions::new(3, 2).unwrap();
    match binding
        .render(&renderer, logical, white(), &[fill()])
        .unwrap()
    {
        X11OutputFrame::Builtin(frame) => {
            assert_eq!(
                frame.surface.pixels().len(),
                6 * 4,
                "2x scale doubles each side"
            );
            assert_eq!(frame.settings, binding.settings);
            assert_eq!(
                frame.surface.pixel(0, 0),
                Some(RgbaPixel::new(255, 0, 0, 255))
            );
            assert_eq!(
                frame.surface.pixel(5, 3),
                Some(RgbaPixel::new(255, 255, 255, 255))
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    let scene = binding
        .prepare_vector(logical, white(), VectorCoverage::Center, &[])
        .unwrap();
    let mut cache = ManagedVectorFinalCache::new();
    match binding
        .render_vector(
            &renderer,
            &scene,
            ManagedVectorFinalPolicy::CpuFinal,
            &mut cache,
        )
        .unwrap()
    {
        X11OutputVectorFrame::Builtin(frame) => {
            assert_eq!(frame.surface().pixels().len(), 6 * 4);
            assert_eq!(frame.output_profile, RgbProfile::Srgb);
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        binding.render_vector(
            &renderer,
            &scene,
            ManagedVectorFinalPolicy::RequireGpuFinal,
            &mut cache
        ),
        Err(X11OutputVectorError::IccProfileRequired)
    ));
    let unit = hex_toolkit::vector_transform::LogicalVectorScene::prepare(
        logical,
        white(),
        ScaleFactor::default(),
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[],
    )
    .unwrap();
    assert!(matches!(
        binding.render_vector(
            &renderer,
            &unit,
            ManagedVectorFinalPolicy::CpuFinal,
            &mut cache
        ),
        Err(X11OutputVectorError::SettingsMismatch)
    ));

    write_root_icc(&mut writer, PREDEFINED_CARDINAL, icc_profile());
    tracker
        .commit(connection.discover_outputs(&scaled(&name, 2, 1)).unwrap())
        .unwrap();
    assert!(
        !tracker.binding_is_current(&binding),
        "a profile change retires older bindings"
    );
    let profiled = tracker
        .binding_for_rect(screen, RgbProfile::Srgb)
        .unwrap()
        .unwrap();
    assert!(profiled.profile.is_some());
    match profiled
        .render(&renderer, logical, white(), &[fill()])
        .unwrap()
    {
        X11OutputFrame::Icc(surface) => assert_eq!(surface.pixels().len(), 6 * 4),
        other => panic!("unexpected {other:?}"),
    }
    match profiled
        .render_vector(
            &renderer,
            &scene,
            ManagedVectorFinalPolicy::CpuFinal,
            &mut cache,
        )
        .unwrap()
    {
        X11OutputVectorFrame::Icc(_) => {}
        other => panic!("unexpected {other:?}"),
    }
    let mut stranger = connect();
    assert!(matches!(
        tracker.commit(
            stranger
                .discover_outputs(&X11OutputOptions::default())
                .unwrap()
        ),
        Err(X11Error::Invalid(_))
    ));
    assert!(
        tracker.binding_is_current(&profiled),
        "a refused foreign commit changes nothing"
    );
    drop(connection);
    assert!(
        binding
            .render(&renderer, logical, white(), &[fill()])
            .is_ok(),
        "a stale binding stays a usable historical render description after its connection"
    );
    let mut connection = connect();
    write_root_icc(
        &mut writer,
        PREDEFINED_CARDINAL,
        b"not an ICC profile".to_vec(),
    );
    let rejected = connection
        .discover_outputs(&X11OutputOptions::default())
        .unwrap();
    assert!(matches!(
        rejected.outputs[0].icc.state,
        X11OutputIccState::Rejected(_)
    ));
    assert!(matches!(
        rejected.outputs[0].binding(RgbProfile::Srgb),
        Err(X11Error::Unsupported(_))
    ));
    let mut uninherited = X11OutputOptions::default();
    uninherited.single_output_root_icc = false;
    let plain = connection.discover_outputs(&uninherited).unwrap();
    assert!(matches!(
        plain.outputs[0].icc.state,
        X11OutputIccState::Absent
    ));
    assert!(
        plain.outputs[0]
            .binding(RgbProfile::DisplayP3)
            .unwrap()
            .profile
            .is_none()
    );
}

#[test]
fn worker_output_jobs_refuse_stale_watches_foreign_outputs_and_missing_screens() {
    let worker = X11Worker::with_factory(|| Ok(connect())).unwrap();
    let run = |operation| wait(&mut worker.submit(operation).unwrap());
    let failure = |result: Result<X11OperationResult, X11WorkerError>| match result {
        Err(X11WorkerError::Connection(error)) => error,
        other => panic!("expected a connection error: {other:?}"),
    };
    let missing = failure(run(X11Operation::DiscoverOutputsOnScreen {
        screen: 1,
        options: X11OutputOptions::default(),
    }));
    assert!(matches!(*missing, X11Error::Invalid(_)));
    let snapshot = match run(X11Operation::DiscoverOutputsOnScreen {
        screen: 0,
        options: X11OutputOptions::default(),
    }) {
        Ok(X11OperationResult::OutputsDiscovered(snapshot)) => snapshot,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(snapshot.outputs.len(), 1);
    let watch = match run(X11Operation::WatchOutputs) {
        Ok(X11OperationResult::OutputWatchInstalled(watch)) => watch,
        other => panic!("unexpected {other:?}"),
    };
    assert!(matches!(
        *failure(run(X11Operation::WatchOutputs)),
        X11Error::Invalid(_)
    ));
    assert!(matches!(
        run(X11Operation::CurrentOutputWatch),
        Ok(X11OperationResult::OutputWatchCurrent(Some(current))) if current == watch
    ));
    assert!(matches!(
        run(X11Operation::UnwatchOutputs(watch)),
        Ok(X11OperationResult::OutputWatchRemoved)
    ));
    assert!(matches!(
        *failure(run(X11Operation::UnwatchOutputs(watch))),
        X11Error::Invalid(_)
    ));
    assert!(matches!(
        run(X11Operation::CurrentOutputWatch),
        Ok(X11OperationResult::OutputWatchCurrent(None))
    ));
    let event = hex_toolkit::x11::X11Event {
        sequence: Some(1),
        synthetic: false,
        kind: hex_toolkit::x11::X11EventKind::PropertyChanged {
            window: snapshot.root.id(),
            atom: 1,
            time_ms: 0,
            state: hex_toolkit::x11::X11PropertyState::NewValue,
        },
    };
    assert!(matches!(
        run(X11Operation::ObserveOutputEvent { watch, event }),
        Ok(X11OperationResult::OutputEventObserved { current: false, .. })
    ));
    let foreign = connect()
        .discover_outputs(&X11OutputOptions::default())
        .unwrap();
    let error = failure(run(X11Operation::SetOutputScale {
        output: foreign.outputs[0].id,
        scale: ScaleFactor::new(3, 2).unwrap(),
    }));
    assert!(
        !matches!(*error, X11Error::Io(_) | X11Error::Closed),
        "a local refusal: {error:?}"
    );
    let reinstalled = match run(X11Operation::WatchOutputs) {
        Ok(X11OperationResult::OutputWatchInstalled(watch)) => watch,
        other => panic!("unexpected {other:?}"),
    };
    assert!(matches!(
        run(X11Operation::CurrentOutputWatch),
        Ok(X11OperationResult::OutputWatchCurrent(Some(current))) if current == reinstalled
    ));
    worker.request_shutdown();
    let refused = worker
        .submit(X11Operation::CurrentOutputWatch)
        .err()
        .expect("closed");
    assert!(matches!(refused.error, X11WorkerError::Closed));
    assert!(matches!(
        refused.operation,
        X11Operation::CurrentOutputWatch
    ));
}
