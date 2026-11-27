//! Module: hex_toolkit.tests.verify_gdk.g04.gl
//! Purpose: Prove GL contexts on software Mesa: defaults and setters before realization, the
//! GTK version rules, realization and the current context, sharing, window contexts, the
//! construct-only display/window/shared-context properties, lifetimes, refusals without GLX or
//! with GL disabled, and drawing a GL framebuffer into a cairo context.
//! Created: 2026-11-21
//! Architecture: Every test runs its GL work through in_gl_sandbox (bubblewrap without GPU
//! nodes, llvmpipe through surfaceless EGL, tiny pbuffers). GTK rules from gdkglcontext.c 3.24:
//! minimum 3.2 desktop / 2.0 ES, a zero minor reads as the default minor, setters only before
//! realization, use_es FALSE until realized.

use crate::fakes::{FakeSession, FakeXOptions};
use crate::gdk_g04_support::in_gl_sandbox;
use hex_toolkit::color::{GdkRgba, RgbProfile};
use hex_toolkit::gdk_cairo::{
    GdkRasterContent, GdkRasterContext, GdkRasterError, GdkRasterSurface, cairo_draw_from_gl,
    pixbuf_get_from_surface,
};
use hex_toolkit::gdk_gl::{
    GdkGlApi, GdkGlBufferOptions, GdkGlContext, GdkGlContextProperty, GdkGlContextValue,
    GdkGlError, GdkGlFramebuffer, GdkGlSession, GdkWindowGlError,
};
use hex_toolkit::gdk_program::{GdkProgram, GdkStartupEnvironment};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;

const DESKTOP_MINIMUM: (i32, i32) = (3, 2);
const ES_MINIMUM: (i32, i32) = (2, 0);
const SOFTWARE_RENDERER: &str = "llvmpipe";

fn session_for(fake: &FakeSession) -> GdkGlSession {
    GdkGlSession::new(&fake.display.identity()).expect("a GL session on an open display")
}

fn same(left: &Option<GdkGlContext>, right: &GdkGlContext) -> bool {
    left.as_ref().is_some_and(|left| left.same_context(right))
}

fn assert_construct_values(
    context: &GdkGlContext,
    display: &hex_toolkit::gdk_desktop::GdkDisplay,
    window: Option<&hex_toolkit::GdkWindow>,
    shared: Option<&GdkGlContext>,
) {
    assert!(matches!(
        context.property(GdkGlContextProperty::Display),
        GdkGlContextValue::Display(got) if &got == display
    ));
    match context.property(GdkGlContextProperty::Window) {
        GdkGlContextValue::Window(got) => assert_eq!(
            got.map(|got| got.native_window()),
            window.map(|window| window.native_window())
        ),
        _ => panic!("the window property"),
    }
    match context.property(GdkGlContextProperty::SharedContext) {
        GdkGlContextValue::SharedContext(got) => match shared {
            Some(shared) => assert!(same(&got, shared)),
            None => assert!(got.is_none()),
        },
        _ => panic!("the shared-context property"),
    }
}

#[test]
fn a_context_realizes_on_software_gl_and_becomes_current() {
    in_gl_sandbox(
        "gdk_g04_gl::a_context_realizes_on_software_gl_and_becomes_current",
        FakeXOptions::default(),
        |fake| {
            let display = fake.display.identity();
            let session = session_for(fake);
            assert!(session.get_current().is_none());
            session.clear_current().unwrap();
            let context = session.create_context(None, None).unwrap();
            assert!(!context.get_debug_enabled() && !context.get_forward_compatible());
            assert_eq!(context.get_required_version(), DESKTOP_MINIMUM);
            assert!(!context.get_use_es(), "FALSE before realization");
            assert_eq!(context.get_version(), Err(GdkGlError::NotRealized));
            assert_eq!(context.is_legacy(), Err(GdkGlError::NotRealized));
            assert!(context.info().is_none());
            context.realize(&session).unwrap();
            context.realize(&session).unwrap();
            assert!(session.get_current().is_none(), "realizing does not bind");
            let info = context.make_current(&session).unwrap();
            assert_eq!(info.api, GdkGlApi::Desktop);
            assert!(
                info.renderer.contains(SOFTWARE_RENDERER),
                "software rendering only: {}",
                info.renderer
            );
            let version = context.get_version().unwrap();
            assert_eq!(version, (info.major, info.minor));
            assert!(version >= DESKTOP_MINIMUM);
            assert_eq!(context.is_legacy(), Ok(false), "a core profile context");
            assert!(!context.get_use_es());
            assert!(same(&session.get_current(), &context));
            // Setters only act before realization (GTK: critical, value kept).
            assert_eq!(
                context.set_debug_enabled(true),
                Err(GdkGlError::AlreadyRealized)
            );
            assert_eq!(
                context.set_forward_compatible(true),
                Err(GdkGlError::AlreadyRealized)
            );
            assert_eq!(context.set_use_es(1), Err(GdkGlError::AlreadyRealized));
            assert_eq!(
                context.set_required_version(4, 5),
                Err(GdkGlError::AlreadyRealized)
            );
            assert!(!context.get_debug_enabled() && !context.get_forward_compatible());
            assert_eq!(context.get_required_version(), DESKTOP_MINIMUM);
            // A second context takes over; clearing leaves none, and clearing twice is harmless.
            let second = session.create_context(None, None).unwrap();
            second.make_current(&session).unwrap();
            assert!(same(&session.get_current(), &second));
            context.make_current(&session).unwrap();
            assert!(same(&session.get_current(), &context));
            session.clear_current().unwrap();
            assert!(session.get_current().is_none());
            session.clear_current().unwrap();
            assert_construct_values(&context, &display, None, None);
            // Contexts of another session are refused by this one.
            let foreign = session_for(fake).create_context(None, None).unwrap();
            assert_eq!(foreign.realize(&session), Err(GdkGlError::WrongSession));
            assert_eq!(
                foreign.make_current(&session).err(),
                Some(GdkGlError::WrongSession)
            );
            assert!(session.get_current().is_none());
            assert_eq!(
                session.create_context(None, Some(&foreign)).err(),
                Some(GdkGlError::WrongSession)
            );
        },
    );
}

#[test]
fn required_versions_follow_the_gtk_minimums_and_es_realizes() {
    in_gl_sandbox(
        "gdk_g04_gl::required_versions_follow_the_gtk_minimums_and_es_realizes",
        FakeXOptions::default(),
        |fake| {
            let session = session_for(fake);
            let context = session.create_context(None, None).unwrap();
            context.set_required_version(1, 0).unwrap();
            assert_eq!(context.get_required_version(), DESKTOP_MINIMUM, "raised");
            context.set_required_version(3, 3).unwrap();
            assert_eq!(context.get_required_version(), (3, 3));
            // A zero minor reads back as the default minor, exactly as GTK's getter.
            context.set_required_version(4, 0).unwrap();
            assert_eq!(context.get_required_version(), (4, 2));
            context.set_required_version(0, 0).unwrap();
            assert_eq!(context.get_required_version(), DESKTOP_MINIMUM, "reset");
            assert_eq!(
                context.set_required_version(i32::MAX, 1),
                Err(GdkGlError::InvalidVersion)
            );
            assert_eq!(context.get_required_version(), DESKTOP_MINIMUM);
            context.set_debug_enabled(true).unwrap();
            context.set_forward_compatible(true).unwrap();
            assert!(context.get_debug_enabled() && context.get_forward_compatible());
            context.set_required_version(3, 3).unwrap();
            context.make_current(&session).unwrap();
            assert!(context.get_version().unwrap() >= (3, 3));
            assert!(context.get_debug_enabled() && context.get_forward_compatible());
            // OpenGL ES: the minimum drops to 2.0 and use_es reads TRUE once realized.
            let es = session.create_context(None, None).unwrap();
            es.set_use_es(1).unwrap();
            es.set_required_version(1, 0).unwrap();
            assert_eq!(es.get_required_version(), ES_MINIMUM);
            assert!(!es.get_use_es());
            let info = es.make_current(&session).unwrap();
            assert_eq!(info.api, GdkGlApi::Es);
            assert!(es.get_use_es());
            assert!(es.get_version().unwrap() >= ES_MINIMUM);
            assert!(same(&session.get_current(), &es));
            // A version no driver offers falls back to a legacy context, as GDK retries.
            let impossible = session.create_context(None, None).unwrap();
            impossible.set_required_version(9, 9).unwrap();
            impossible.realize(&session).unwrap();
            assert_eq!(impossible.is_legacy(), Ok(true));
            assert!(impossible.get_version().unwrap() < (9, 9));
            assert!(
                same(&session.get_current(), &es),
                "realizing does not change current"
            );
            session.clear_current().unwrap();
        },
    );
}

#[test]
fn shared_and_window_contexts_keep_their_construct_properties() {
    in_gl_sandbox(
        "gdk_g04_gl::shared_and_window_contexts_keep_their_construct_properties",
        FakeXOptions::default(),
        |fake| {
            let display = fake.display.identity();
            let session = session_for(fake);
            let parent = session.create_context(None, None).unwrap();
            let child = session.create_context(None, Some(&parent)).unwrap();
            assert_construct_values(&child, &display, None, Some(&parent));
            // Realizing the child realizes the shared parent first.
            child.make_current(&session).unwrap();
            assert!(parent.get_version().is_ok());
            assert_construct_values(&child, &display, None, Some(&parent));
            // Window contexts share the window's paint context, one per window.
            let window = fake.toplevel(0, 0, 16, 16);
            let first = fake.run(window.create_gl_context(&session)).unwrap();
            let second = fake.run(window.create_gl_context(&session)).unwrap();
            let paint = first.get_shared_context().expect("the paint context");
            assert!(same(&second.get_shared_context(), &paint));
            assert!(!first.same_context(&second));
            assert_construct_values(&first, &display, Some(&window), Some(&paint));
            assert_eq!(
                paint.get_window().map(|got| got.native_window()),
                Some(window.native_window())
            );
            assert_eq!(first.get_display(), display);
            first.make_current(&session).unwrap();
            assert!(same(&session.get_current(), &first));
            session.clear_current().unwrap();
            assert_construct_values(&first, &display, Some(&window), Some(&paint));
            // The window goes: the property still names it, but nothing new realizes on it.
            fake.run(window.destroy()).unwrap();
            assert!(first.get_window().is_some_and(|got| got.is_destroyed()));
            assert_eq!(second.realize(&session), Err(GdkGlError::WindowDestroyed));
            assert_eq!(
                session.create_context(Some(&window), None).err(),
                Some(GdkGlError::WindowDestroyed)
            );
            assert!(matches!(
                fake.run(window.create_gl_context(&session)),
                Err(GdkWindowGlError::Gl(GdkGlError::WindowDestroyed))
            ));
            first.make_current(&session).unwrap();
            session.clear_current().unwrap();
            // Closing the display ends the session's authority.
            fake.display.close();
            assert_eq!(
                session.create_context(None, None).err(),
                Some(GdkGlError::DisplayClosed)
            );
            assert_eq!(
                child.make_current(&session).err(),
                Some(GdkGlError::DisplayClosed)
            );
            assert_eq!(
                GdkGlSession::new(&display).err(),
                Some(GdkGlError::DisplayClosed)
            );
            assert_construct_values(&child, &display, None, Some(&parent));
        },
    );
}

#[test]
fn window_contexts_are_refused_without_glx_or_with_gl_disabled() {
    in_gl_sandbox(
        "gdk_g04_gl::window_contexts_are_refused_without_glx_or_with_gl_disabled",
        FakeXOptions::default().without_extension("GLX"),
        |fake| {
            let session = session_for(fake);
            let window = fake.toplevel(0, 0, 16, 16);
            // GTK: GDK_GL_ERROR_NOT_AVAILABLE, "No GL implementation is available", when the
            // server lacks GLX (V/probes/gdk-fix-rest/misc_a_probe.c gl).
            match fake.run(window.create_gl_context(&session)) {
                Err(GdkWindowGlError::Gl(GdkGlError::Unavailable(message))) => {
                    assert_eq!(message, "No GL implementation is available");
                }
                other => panic!("GL without GLX is not available: {:?}", other.err()),
            }
            assert!(session.get_current().is_none());
            // GDK_GL=disable refuses every context of that program; gles makes ES the default.
            let disabled = GdkProgram::new(Some("gl-test")).unwrap();
            let environment = GdkStartupEnvironment {
                gl: Some("disable".to_owned()),
                ..GdkStartupEnvironment::default()
            };
            disabled.pre_parse_with_environment(&environment).unwrap();
            let display = fake.display.identity();
            let refused = GdkGlSession::with_program(&display, &disabled).unwrap();
            assert!(matches!(
                refused.create_context(None, None),
                Err(GdkGlError::Unavailable(_))
            ));
            let gles = GdkProgram::new(Some("gl-test")).unwrap();
            let environment = GdkStartupEnvironment {
                gl: Some("gles".to_owned()),
                ..GdkStartupEnvironment::default()
            };
            gles.pre_parse_with_environment(&environment).unwrap();
            let es_session = GdkGlSession::with_program(&display, &gles).unwrap();
            let es = es_session.create_context(None, None).unwrap();
            assert_eq!(es.get_required_version(), ES_MINIMUM);
            es.make_current(&es_session).unwrap();
            assert!(es.get_use_es());
            es_session.clear_current().unwrap();
        },
    );
}

#[test]
fn cairo_draw_from_gl_paints_the_framebuffer_rectangle_over_the_context() {
    in_gl_sandbox(
        "gdk_g04_gl::cairo_draw_from_gl_paints_the_framebuffer_rectangle_over_the_context",
        FakeXOptions::default(),
        |fake| {
            let session = session_for(fake);
            let window = fake.toplevel(0, 0, 16, 16);
            let context = session.create_context(None, None).unwrap();
            let options = GdkGlBufferOptions {
                width: 4,
                height: 3,
                alpha: true,
                depth: false,
                stencil: false,
            };
            let framebuffer = GdkGlFramebuffer::new(&context, &session, options).unwrap();
            framebuffer.clear(&session, [0.0, 1.0, 0.0, 1.0]).unwrap();
            let target = GdkRasterSurface::allocate(
                PixelDimensions::new(6, 4).unwrap(),
                ScaleFactor::default(),
                RgbProfile::Srgb,
                GdkRasterContent::ColorAlpha,
            )
            .unwrap();
            let cairo = GdkRasterContext::new(&target).unwrap();
            cairo
                .set_source_rgba(GdkRgba::new(1.0, 0.0, 0.0, 1.0))
                .unwrap();
            let whole = GdkRectangle {
                x: 0,
                y: 0,
                width: 4,
                height: 3,
            };
            cairo_draw_from_gl(&cairo, &window, &framebuffer, &session, 1, whole).unwrap();
            let pixels = pixbuf_get_from_surface(&target, 0, 0, 6, 4).unwrap();
            let green = RgbaPixel::new(0, 255, 0, 255);
            assert_eq!(pixels.surface().pixel(0, 0), Some(green));
            assert_eq!(pixels.surface().pixel(3, 2), Some(green));
            assert_eq!(pixels.surface().pixel(4, 0), Some(RgbaPixel::TRANSPARENT));
            assert_eq!(pixels.surface().pixel(0, 3), Some(RgbaPixel::TRANSPARENT));
            // The context's own source survives the call.
            cairo.paint().unwrap();
            let after = pixbuf_get_from_surface(&target, 5, 3, 1, 1).unwrap();
            assert_eq!(
                after.surface().pixel(0, 0),
                Some(RgbaPixel::new(255, 0, 0, 255))
            );
            // Refusals: scale, sizes, a destroyed window.
            let refuse = |scale: i32, source: GdkRectangle| {
                cairo_draw_from_gl(&cairo, &window, &framebuffer, &session, scale, source)
            };
            assert!(matches!(
                refuse(0, whole),
                Err(GdkRasterError::InvalidScale)
            ));
            assert!(matches!(
                refuse(-2, whole),
                Err(GdkRasterError::InvalidScale)
            ));
            let empty = GdkRectangle { width: 0, ..whole };
            assert!(matches!(refuse(1, empty), Err(GdkRasterError::InvalidSize)));
            // A source reaching past the framebuffer leaves the outside part transparent.
            let fresh = GdkRasterSurface::allocate(
                PixelDimensions::new(6, 4).unwrap(),
                ScaleFactor::default(),
                RgbProfile::Srgb,
                GdkRasterContent::ColorAlpha,
            )
            .unwrap();
            let partial = GdkRasterContext::new(&fresh).unwrap();
            let wide = GdkRectangle {
                x: 2,
                y: 0,
                width: 4,
                height: 3,
            };
            cairo_draw_from_gl(&partial, &window, &framebuffer, &session, 1, wide).unwrap();
            let pixels = pixbuf_get_from_surface(&fresh, 0, 0, 6, 4).unwrap();
            assert_eq!(pixels.surface().pixel(1, 1), Some(green));
            assert_eq!(pixels.surface().pixel(2, 1), Some(RgbaPixel::TRANSPARENT));
            fake.run(window.destroy()).unwrap();
            assert!(matches!(
                refuse(1, whole),
                Err(GdkRasterError::InvalidContext)
            ));
            session.clear_current().unwrap();
        },
    );
}

#[test]
fn one_context_is_current_per_thread_across_sessions() {
    in_gl_sandbox(
        "gdk_g04_gl::one_context_is_current_per_thread_across_sessions",
        FakeXOptions::default(),
        |fake| {
            let first = session_for(fake);
            let second = session_for(fake);
            let a = first.create_context(None, None).unwrap();
            let b = second.create_context(None, None).unwrap();
            a.make_current(&first).unwrap();
            assert!(same(&first.get_current(), &a));
            assert!(second.get_current().is_none());
            // Making another session's context current replaces the thread's current context.
            b.make_current(&second).unwrap();
            assert!(same(&second.get_current(), &b));
            assert!(first.get_current().is_none(), "a is no longer current");
            first.clear_current().unwrap();
            assert!(
                same(&second.get_current(), &b),
                "clearing an idle session is a no-op"
            );
            // Dropping a session drops its hold; the context keeps its values and refuses others.
            drop(second);
            assert!(b.get_version().is_ok());
            assert_eq!(b.realize(&first), Err(GdkGlError::WrongSession));
            a.make_current(&first).unwrap();
            assert!(same(&first.get_current(), &a));
            drop(a);
            assert!(
                first.get_current().is_some(),
                "the session holds its current context"
            );
            first.clear_current().unwrap();
            assert!(first.get_current().is_none());
        },
    );
}
