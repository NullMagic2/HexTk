//! Module: hex_toolkit.tests.verify_gdk.g06.offscreen
//! Purpose: Prove offscreen embedding: the create-surface, to-embedder, from-embedder and
//! pick-embedded-child signals with their class (virtual method) fallbacks, effective parents and
//! toplevels across embedders, and crossing re-picks after a geometry change.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession and embeds offscreen windows in a
//! shown native toplevel. As GTK 3.24.52 gdkwindow.c/gdkoffscreenwindow.c, handlers run in
//! connection order before the class, the first surface or child returned wins, and coordinate
//! handlers share one output while each sees the original input.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{pump_for, shown_toplevel};
use crate::gdk_g03_support::{drain_events, move_to};
use hex_toolkit::color::{GdkRgba, RgbProfile};
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};
use hex_toolkit::gdk_event::{GdkEventMask, GdkEventType};
use hex_toolkit::gdk_offscreen::{
    GdkEffectiveWindow, GdkEmbeddedPick, GdkEmbedder, GdkEmbeddingClass, GdkOffscreenCoordinates,
    GdkOffscreenError, GdkOffscreenWindow,
};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::{GdkWindow, MainContext};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(150);

fn dimensions(width: u32, height: u32) -> PixelDimensions {
    PixelDimensions::new(width, height).unwrap()
}

fn offscreen(embedder: &GdkWindow, width: u32, height: u32) -> GdkOffscreenWindow {
    GdkOffscreenWindow::new(
        GdkEmbedder::Native(embedder.clone()),
        dimensions(width, height),
        ScaleFactor::default(),
        RgbProfile::Srgb,
    )
    .unwrap()
}

fn surface(width: u32, height: u32) -> GdkRasterSurface {
    GdkRasterSurface::allocate(
        dimensions(width, height),
        ScaleFactor::default(),
        RgbProfile::Srgb,
        GdkRasterContent::ColorAlpha,
    )
    .unwrap()
}

fn pixel(surface: &GdkRasterSurface, x: u32, y: u32) -> RgbaPixel {
    surface.snapshot().unwrap().surface().pixel(x, y).unwrap()
}

/// A class that answers every virtual method and counts its calls.
#[derive(Default)]
struct CountingClass {
    surfaces: Cell<u32>,
    picks: Cell<u32>,
    transforms: Cell<u32>,
    pick: RefCell<Option<GdkOffscreenWindow>>,
}

impl GdkEmbeddingClass for CountingClass {
    fn pick_embedded_child(&self, _query: &GdkEmbeddedPick) -> Option<GdkOffscreenWindow> {
        self.picks.set(self.picks.get() + 1);
        self.pick.borrow().clone()
    }

    fn create_surface(
        &self,
        window: &GdkOffscreenWindow,
        size: PixelDimensions,
    ) -> Result<Option<GdkRasterSurface>, GdkOffscreenError> {
        self.surfaces.set(self.surfaces.get() + 1);
        assert_eq!(window.dimensions(), size);
        Ok(Some(surface(size.width(), size.height())))
    }

    fn to_embedder(&self, query: &GdkOffscreenCoordinates) {
        self.transforms.set(self.transforms.get() + 1);
        if query.output().is_none() {
            query
                .set_output([query.input[0] + 100.0, query.input[1] + 100.0])
                .unwrap();
        }
    }

    fn from_embedder(&self, query: &GdkOffscreenCoordinates) {
        self.transforms.set(self.transforms.get() + 1);
        if query.output().is_none() {
            query
                .set_output([query.input[0] - 100.0, query.input[1] - 100.0])
                .unwrap();
        }
    }
}

#[test]
fn surfaces_come_from_handlers_first_then_the_class_then_the_default() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let native = shown_toplevel(&session, 0, 0, 40, 40);
    // Default: a transparent ColorAlpha surface of the window size, created once.
    let plain = offscreen(&native, 20, 10);
    let first = plain.get_surface().unwrap();
    assert_eq!(first.dimensions(), dimensions(20, 10));
    assert_eq!(first.content(), GdkRasterContent::ColorAlpha);
    assert_eq!(pixel(&first, 0, 0), RgbaPixel::TRANSPARENT);
    let context = GdkRasterContext::new(&first).unwrap();
    context
        .set_source_rgba(GdkRgba::new(1.0, 0.0, 0.0, 1.0))
        .unwrap();
    context.paint().unwrap();
    assert_eq!(
        pixel(&plain.get_surface().unwrap(), 3, 3),
        RgbaPixel::new(255, 0, 0, 255)
    );
    // Handlers in order until one returns a surface; the class is not asked then.
    let window = offscreen(&native, 8, 6);
    let class = Rc::new(CountingClass::default());
    window.set_class(Some(class.clone()));
    let order = Rc::new(RefCell::new(Vec::new()));
    let log = order.clone();
    let none = window.connect_create_surface(move |query| {
        assert_eq!(query.dimensions, dimensions(8, 6));
        log.borrow_mut().push("none");
        None
    });
    let log = order.clone();
    window.connect_create_surface(move |query| {
        log.borrow_mut().push("some");
        Some(surface(query.dimensions.width(), query.dimensions.height()))
    });
    let log = order.clone();
    window.connect_create_surface(move |_| {
        log.borrow_mut().push("late");
        None
    });
    window.get_surface().unwrap();
    assert_eq!(*order.borrow(), ["none", "some"]);
    assert_eq!(class.surfaces.get(), 0);
    window.get_surface().unwrap();
    assert_eq!(order.borrow().len(), 2, "kept until resized");
    // Resizing replaces the surface (class now, the returning handler disconnected later).
    assert!(window.disconnect_create_surface(none));
    assert!(!window.disconnect_create_surface(none));
    let other = offscreen(&native, 5, 5);
    other.set_class(Some(class.clone()));
    assert_eq!(other.get_surface().unwrap().dimensions(), dimensions(5, 5));
    assert_eq!(
        class.surfaces.get(),
        1,
        "the class answers without handlers"
    );
    // A resize keeps the old pixels in the new surface.
    plain.resize(dimensions(30, 12)).unwrap();
    let grown = plain.get_surface().unwrap();
    assert_eq!(grown.dimensions(), dimensions(30, 12));
    assert_eq!(pixel(&grown, 3, 3), RgbaPixel::new(255, 0, 0, 255));
    assert_eq!(pixel(&grown, 25, 3), RgbaPixel::TRANSPARENT);
    // Wrong sizes are refused; asking for the surface from its own handler is refused.
    let wrong = offscreen(&native, 4, 4);
    wrong.connect_create_surface(|_| Some(surface(3, 3)));
    assert!(matches!(
        wrong.get_surface(),
        Err(GdkOffscreenError::InvalidSurface)
    ));
    let reentrant = offscreen(&native, 4, 4);
    let inner_result = Rc::new(RefCell::new(None));
    let (me, result) = (reentrant.downgrade(), inner_result.clone());
    reentrant.connect_create_surface(move |_| {
        let window = me.upgrade().unwrap();
        *result.borrow_mut() = Some(matches!(
            window.get_surface(),
            Err(GdkOffscreenError::Reentered)
        ));
        None
    });
    assert_eq!(
        reentrant.get_surface().unwrap().dimensions(),
        dimensions(4, 4)
    );
    assert_eq!(*inner_result.borrow(), Some(true));
    // Destroyed windows drop the surface and refuse.
    plain.destroy();
    plain.destroy();
    assert!(plain.is_destroyed());
    assert!(matches!(
        plain.get_surface(),
        Err(GdkOffscreenError::Destroyed)
    ));
    assert!(plain.resize(dimensions(2, 2)).is_err());
}

#[test]
fn coordinate_handlers_share_one_output_and_the_class_runs_last() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let native = shown_toplevel(&session, 100, 100, 40, 40);
    let window = offscreen(&native, 20, 20);
    window
        .set_embedder(Some(GdkEmbedder::Native(native.clone())))
        .unwrap();
    // No handler and no class: the transform is missing.
    assert!(matches!(
        window.to_embedder([1.0, 1.0]),
        Err(GdkOffscreenError::MissingTransform)
    ));
    let order = Rc::new(RefCell::new(Vec::new()));
    let log = order.clone();
    window.connect_to_embedder(move |query| {
        log.borrow_mut().push(("first", query.output()));
        query
            .set_output([query.input[0] + 10.0, query.input[1] + 10.0])
            .unwrap();
    });
    let log = order.clone();
    let second = window.connect_to_embedder(move |query| {
        log.borrow_mut().push(("second", query.output()));
        assert_eq!(query.input, [1.5, 2.0], "the input never changes");
        query
            .set_output([query.input[0] + 5.0, query.input[1] + 5.0])
            .unwrap();
    });
    assert_eq!(window.to_embedder([1.5, 2.0]).unwrap(), [6.5, 7.0]);
    assert_eq!(
        *order.borrow(),
        [("first", None), ("second", Some([11.5, 12.0]))]
    );
    assert!(window.disconnect_to_embedder(second));
    assert_eq!(window.to_embedder([1.5, 2.0]).unwrap(), [11.5, 12.0]);
    // The from-embedder handler may call the opposite transform while it runs.
    let me = window.downgrade();
    window.connect_from_embedder(move |query| {
        let window = me.upgrade().unwrap();
        let there = window.to_embedder([0.0, 0.0]).unwrap();
        query
            .set_output([query.input[0] - there[0], query.input[1] - there[1]])
            .unwrap();
    });
    assert_eq!(window.from_embedder([11.5, 12.0]).unwrap(), [1.5, 2.0]);
    // Root coordinates go through the embedder chain to the native window's origin.
    let root = session.run(window.get_root_coords([1.0, 2.0])).unwrap();
    assert_eq!(root.point, [111.0, 112.0]);
    assert!(root.native.is_some());
    // The class transforms after the handlers and only fills a missing output.
    let classy = offscreen(&native, 20, 20);
    let class = Rc::new(CountingClass::default());
    classy.set_class(Some(class.clone()));
    assert_eq!(classy.to_embedder([1.0, 1.0]).unwrap(), [101.0, 101.0]);
    assert_eq!(classy.from_embedder([101.0, 101.0]).unwrap(), [1.0, 1.0]);
    classy.connect_to_embedder(|query| query.set_output([7.0, 7.0]).unwrap());
    assert_eq!(classy.to_embedder([1.0, 1.0]).unwrap(), [7.0, 7.0]);
    assert_eq!(class.transforms.get(), 3);
    // A to-embedder handler may ask the opposite transform of the same window.
    let back = Rc::new(Cell::new(None));
    let (me, seen) = (classy.downgrade(), back.clone());
    classy.connect_to_embedder(move |_| {
        let window = me.upgrade().unwrap();
        seen.set(window.from_embedder([101.0, 101.0]).ok());
    });
    assert_eq!(classy.to_embedder([1.0, 1.0]).unwrap(), [7.0, 7.0]);
    assert_eq!(back.get(), Some([1.0, 1.0]));
    // A detached window keeps its coordinates as root coordinates.
    let detached = offscreen(&native, 5, 5);
    let root = session.run(detached.get_root_coords([3.0, 4.0])).unwrap();
    assert_eq!(root.point, [3.0, 4.0]);
    assert!(root.native.is_none());
    // Non-finite points and outputs refuse; destroyed windows refuse.
    assert!(matches!(
        window.to_embedder([f64::NAN, 0.0]),
        Err(GdkOffscreenError::InvalidCoordinates)
    ));
    let bad = offscreen(&native, 5, 5);
    bad.connect_to_embedder(|query| {
        assert!(query.set_output([f64::INFINITY, 0.0]).is_err());
    });
    assert!(matches!(
        bad.to_embedder([0.0, 0.0]),
        Err(GdkOffscreenError::MissingTransform)
    ));
    window.destroy();
    assert!(matches!(
        window.to_embedder([1.0, 1.0]),
        Err(GdkOffscreenError::Destroyed)
    ));
    assert!(window.from_embedder([1.0, 1.0]).is_err());
}

#[test]
fn embedded_children_are_picked_by_handlers_then_the_class() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let native = shown_toplevel(&session, 0, 0, 100, 100);
    let embedder = native.embedding();
    let child = offscreen(&native, 50, 50);
    child
        .set_embedder(Some(GdkEmbedder::Native(native.clone())))
        .unwrap();
    child.connect_from_embedder(|query| {
        query
            .set_output([query.input[0] - 10.0, query.input[1] - 10.0])
            .unwrap();
    });
    child.set_mapped(true);
    assert!(
        embedder
            .pick_embedded_child([20.0, 20.0])
            .unwrap()
            .is_none()
    );
    let order = Rc::new(RefCell::new(Vec::new()));
    let log = order.clone();
    embedder.connect_pick_embedded_child(move |query| {
        log.borrow_mut().push(("none", query.point));
        None
    });
    let log = order.clone();
    let picked = child.clone();
    let chooser = embedder.connect_pick_embedded_child(move |query| {
        log.borrow_mut().push(("child", query.point));
        let inside = (10.0..60.0).contains(&query.point[0]);
        inside.then(|| picked.clone())
    });
    let found = embedder.pick_embedded_child([20.0, 25.0]).unwrap().unwrap();
    assert!(found.same_window(&child));
    assert_eq!(
        *order.borrow(),
        [("none", [20.0, 25.0]), ("child", [20.0, 25.0])]
    );
    let located = embedder.locate_embedded([20.0, 25.0]).unwrap().unwrap();
    assert!(located.window.same_window(&child));
    assert_eq!(located.point, [10.0, 15.0]);
    let deepest = embedder.find_descendant_at([20.0, 25.0]).unwrap().unwrap();
    assert!(deepest.window.same_window(&child));
    assert!(
        embedder
            .pick_embedded_child([80.0, 25.0])
            .unwrap()
            .is_none()
    );
    // The class answers when no handler does.
    let class = Rc::new(CountingClass::default());
    *class.pick.borrow_mut() = Some(child.clone());
    embedder.set_class(Some(class.clone()));
    assert!(
        embedder
            .pick_embedded_child([80.0, 25.0])
            .unwrap()
            .is_some()
    );
    assert_eq!(class.picks.get(), 1);
    assert!(
        embedder
            .pick_embedded_child([20.0, 25.0])
            .unwrap()
            .is_some()
    );
    assert_eq!(class.picks.get(), 1, "a handler answered first");
    // Answers must be mapped children embedded here.
    child.set_mapped(false);
    assert!(matches!(
        embedder.pick_embedded_child([20.0, 25.0]),
        Err(GdkOffscreenError::InvalidChild)
    ));
    child.set_mapped(true);
    let stranger = offscreen(&native, 5, 5);
    stranger.set_mapped(true);
    *class.pick.borrow_mut() = Some(stranger);
    assert!(embedder.disconnect_pick_embedded_child(chooser));
    assert!(matches!(
        embedder.pick_embedded_child([20.0, 25.0]),
        Err(GdkOffscreenError::InvalidChild)
    ));
    embedder.set_class(None);
    assert!(matches!(
        embedder.pick_embedded_child([f64::NAN, 0.0]),
        Err(GdkOffscreenError::InvalidCoordinates)
    ));
    session.run(native.destroy()).unwrap();
    assert!(embedder.pick_embedded_child([20.0, 25.0]).is_err());
}

fn effective_id(window: &GdkEffectiveWindow) -> String {
    match window {
        GdkEffectiveWindow::Window(GdkEmbedder::Native(native)) => {
            format!("native {}", native.native_window().id())
        }
        GdkEffectiveWindow::Window(GdkEmbedder::Offscreen(window)) => {
            format!(
                "offscreen {}",
                window.get_device_window().unwrap().native_id()
            )
        }
        GdkEffectiveWindow::Root(_) => "root".to_owned(),
        GdkEffectiveWindow::Peer(_) => "peer".to_owned(),
    }
}

#[test]
fn effective_parents_and_toplevels_follow_embedders() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let native = shown_toplevel(&session, 0, 0, 60, 60);
    let native_id = format!("native {}", native.native_window().id());
    let outer = GdkOffscreenWindow::new_at_root(
        &session.display.identity(),
        dimensions(30, 30),
        ScaleFactor::default(),
        RgbProfile::Srgb,
    )
    .unwrap();
    let id = |window: &GdkOffscreenWindow| {
        format!(
            "offscreen {}",
            window.get_device_window().unwrap().native_id()
        )
    };
    // Unembedded: no effective parent, the window is its own effective toplevel.
    assert!(session.run(outer.get_effective_parent()).unwrap().is_none());
    assert_eq!(
        effective_id(&session.run(outer.get_effective_toplevel()).unwrap()),
        id(&outer)
    );
    outer
        .set_embedder(Some(GdkEmbedder::Native(native.clone())))
        .unwrap();
    let parent = session.run(outer.get_effective_parent()).unwrap().unwrap();
    assert_eq!(effective_id(&parent), native_id);
    // Nested: an embedded window inside the offscreen and an ordinary offscreen child.
    let inner = GdkOffscreenWindow::new_for_parent(
        GdkEmbedder::Offscreen(outer.clone()),
        dimensions(10, 10),
    )
    .unwrap();
    inner
        .set_embedder(Some(GdkEmbedder::Offscreen(outer.clone())))
        .unwrap();
    let leaf = GdkOffscreenWindow::new_child(&inner, [1.0, 1.0], dimensions(2, 2)).unwrap();
    assert_eq!(
        effective_id(&session.run(leaf.get_effective_parent()).unwrap().unwrap()),
        id(&inner)
    );
    assert_eq!(
        effective_id(&session.run(leaf.get_effective_toplevel()).unwrap()),
        native_id
    );
    let native_child = crate::gdk_g06_support::child(&session, &native, (0, 0, 5, 5));
    assert_eq!(
        effective_id(
            &session
                .run(native_child.embedding().get_effective_toplevel())
                .unwrap()
        ),
        native_id
    );
    assert_eq!(
        session
            .run(native_child.get_effective_toplevel())
            .unwrap()
            .native_window(),
        native.native_window()
    );
    // Cycles are refused; ordinary children take no embedder.
    assert!(matches!(
        outer.set_embedder(Some(GdkEmbedder::Offscreen(inner.clone()))),
        Err(GdkOffscreenError::Cycle)
    ));
    assert!(matches!(
        leaf.set_embedder(None),
        Err(GdkOffscreenError::InvalidChild)
    ));
    // Unembedding ends the chain at the offscreen root; destroying drops the links.
    outer.set_embedder(None).unwrap();
    assert_eq!(
        effective_id(&session.run(leaf.get_effective_toplevel()).unwrap()),
        id(&outer)
    );
    inner.destroy();
    assert!(
        leaf.is_destroyed(),
        "ordinary children go with their parent"
    );
    assert!(session.run(inner.get_effective_parent()).unwrap().is_none());
    assert_eq!(
        effective_id(&session.run(inner.get_effective_toplevel()).unwrap()),
        id(&inner)
    );
}

#[test]
fn geometry_changes_re_pick_embedded_children_once_per_idle() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let crossing = GdkEventMask::ENTER_NOTIFY
        .union(GdkEventMask::LEAVE_NOTIFY)
        .union(GdkEventMask::POINTER_MOTION);
    let native = shown_toplevel(&session, 0, 0, 100, 100);
    session.run(native.set_events(crossing)).unwrap();
    let embedded = offscreen(&native, 50, 50);
    embedded
        .set_embedder(Some(GdkEmbedder::Native(native.clone())))
        .unwrap();
    embedded.connect_from_embedder(|query| {
        query
            .set_output([query.input[0] - 10.0, query.input[1] - 10.0])
            .unwrap();
    });
    embedded.set_mapped(true);
    let present = Rc::new(Cell::new(true));
    let (pick, flag) = (embedded.clone(), present.clone());
    native
        .embedding()
        .connect_pick_embedded_child(move |query| {
            let inside =
                (10.0..60.0).contains(&query.point[0]) && (10.0..60.0).contains(&query.point[1]);
            (flag.get() && inside).then(|| pick.clone())
        });
    pump_for(&session, SETTLE);
    move_to(&fake, 20, 20);
    let offscreen_id = embedded.get_device_window().unwrap().native_id();
    let entered = drain_events(&session, SETTLE).iter().any(|event| {
        event.get_event_type() == GdkEventType::EnterNotify
            && event
                .get_window()
                .is_some_and(|w| w.native_id() == offscreen_id)
    });
    assert!(entered, "the pointer entered the embedded window");
    let queues = session.manager.event_queues();
    let identity = session.display.identity();
    // Nothing changed: the re-pick finds the same window and queues nothing.
    native.geometry_changed();
    assert!(!queues.has_display_events(&identity));
    // The embedded window goes away under the pointer; with a bound context the re-pick waits
    // for its idle and runs once for both calls.
    present.set(false);
    let context = MainContext::new();
    native.bind_device_policy_context(Some(&context));
    embedded.geometry_changed();
    native.geometry_changed();
    assert!(!queues.has_display_events(&identity), "deferred");
    for _ in 0..4 {
        let _ = context.iteration();
    }
    let mut synthesized = Vec::new();
    while let Some(event) = queues.pop_display_event(&identity) {
        synthesized.push(event);
    }
    let leaves: Vec<_> = synthesized
        .iter()
        .filter(|event| event.get_event_type() == GdkEventType::LeaveNotify)
        .collect();
    assert_eq!(leaves.len(), 1, "one re-pick");
    assert_eq!(leaves[0].get_time(), 0);
    assert_eq!(
        leaves[0].get_window().map(|w| w.native_id()),
        Some(offscreen_id)
    );
    // Without a context the re-pick runs at once; it comes back under the pointer.
    native.bind_device_policy_context(None);
    present.set(true);
    native.geometry_changed();
    let mut back = Vec::new();
    while let Some(event) = queues.pop_display_event(&identity) {
        back.push(event);
    }
    assert!(back.iter().any(|event| {
        event.get_event_type() == GdkEventType::EnterNotify
            && event
                .get_window()
                .is_some_and(|w| w.native_id() == offscreen_id)
    }));
    // Destroyed windows ignore the call.
    embedded.destroy();
    embedded.geometry_changed();
    session.run(native.destroy()).unwrap();
    native.geometry_changed();
    assert!(queues.pop_display_event(&identity).is_none());
}

#[test]
fn ordinary_offscreen_children_are_found_topmost_first_through_the_embedder() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let native = shown_toplevel(&session, 0, 0, 100, 100);
    let root = offscreen(&native, 60, 60);
    root.set_embedder(Some(GdkEmbedder::Native(native.clone())))
        .unwrap();
    root.connect_from_embedder(|query| {
        query
            .set_output([query.input[0] - 10.0, query.input[1] - 10.0])
            .unwrap();
    });
    root.set_mapped(true);
    let picked = root.clone();
    let embedder = native.embedding();
    embedder.connect_pick_embedded_child(move |query| {
        let inside =
            (10.0..70.0).contains(&query.point[0]) && (10.0..70.0).contains(&query.point[1]);
        inside.then(|| picked.clone())
    });
    let lower = GdkOffscreenWindow::new_child(&root, [0.0, 0.0], dimensions(20, 20)).unwrap();
    let upper = GdkOffscreenWindow::new_child(&root, [10.0, 10.0], dimensions(20, 20)).unwrap();
    lower.set_mapped(true);
    upper.set_mapped(true);
    assert!(
        root.get_children()[0].same_window(&upper),
        "new children on top"
    );
    let path = |point: [f64; 2]| -> Vec<(u64, [f64; 2])> {
        embedder
            .find_descendant_path(point)
            .unwrap()
            .into_iter()
            .map(|location| {
                (
                    location.window.get_device_window().unwrap().native_id(),
                    location.point,
                )
            })
            .collect()
    };
    let id = |window: &GdkOffscreenWindow| window.get_device_window().unwrap().native_id();
    assert_eq!(
        path([25.0, 25.0]),
        [(id(&root), [15.0, 15.0]), (id(&upper), [5.0, 5.0])]
    );
    lower.raise().unwrap();
    assert_eq!(
        path([25.0, 25.0]),
        [(id(&root), [15.0, 15.0]), (id(&lower), [15.0, 15.0])]
    );
    upper.move_to([40.0, 40.0]).unwrap();
    assert_eq!(upper.get_position(), Some([40.0, 40.0]));
    assert_eq!(
        path([55.0, 55.0]),
        [(id(&root), [45.0, 45.0]), (id(&upper), [5.0, 5.0])]
    );
    lower.set_mapped(false);
    assert_eq!(path([25.0, 25.0]), [(id(&root), [15.0, 15.0])]);
    assert!(path([5.0, 5.0]).is_empty(), "outside the embedded window");
    // Offscreen roots have no position; destroying the root takes its children.
    assert!(matches!(
        root.move_to([1.0, 1.0]),
        Err(GdkOffscreenError::InvalidChild)
    ));
    root.destroy();
    assert!(upper.is_destroyed() && lower.is_destroyed());
    assert!(embedder.find_descendant_path([25.0, 25.0]).is_err());
}
