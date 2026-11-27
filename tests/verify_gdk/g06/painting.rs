//! Module: hex_toolkit.tests.verify_gdk.g06.painting
//! Purpose: Prove window painting: paint and draw frames, invalidation with handlers and child
//! recursion, update areas, moving regions and scrolling, freezing, update processing, debug
//! flashing, backgrounds, similar surfaces, composited children and window GL contexts.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession; pixels are read back from the
//! server with the g04 helpers. GTK facts from V/probes/g06/win_probe.c and native_probe.c
//! (GTK 3.24.52): handlers see the requested region unclipped and run children first (B, G, A,
//! T) with the child function called on the parent; the update area is clipped and taken.

use crate::fakes::{FakeSession, FakeX, FakeXOptions};
use crate::gdk_g02_support::shown_toplevel;
use crate::gdk_g04_support::{in_gl_sandbox, wait_for_pixel, window_pixel};
use crate::gdk_g06_support::{
    Rect, assert_covers, child, pixels_of, rect, region, shown_child, window_in,
};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterError};
use hex_toolkit::gdk_gl::GdkGlSession;
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::gdk_window::{
    GdkBackgroundPattern, GdkNativeWindowType, GdkWindowError, GdkWindowRegion,
    GdkWindowWindowClass,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::{GdkWindow, GdkWindowDisplay};
use std::cell::RefCell;
use std::rc::Rc;

const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const GREEN: RgbaPixel = RgbaPixel::new(0, 255, 0, 255);
const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);

fn rgba(pixel: RgbaPixel) -> GdkRgba {
    let channel = |value: u8| f64::from(value) / 255.0;
    GdkRgba::new(
        channel(pixel.red),
        channel(pixel.green),
        channel(pixel.blue),
        channel(pixel.alpha),
    )
}

/// The regions an invalidate handler saw, labelled by window, in call order.
#[derive(Clone, Default)]
struct HandlerLog(Rc<RefCell<Vec<(String, Vec<Rect>)>>>);

impl HandlerLog {
    fn watch(&self, window: &GdkWindow, label: &str) {
        let (log, label) = (self.clone(), label.to_owned());
        window
            .set_invalidate_handler(Some(Rc::new(move |region: &mut GdkWindowRegion| {
                let areas = region
                    .rectangles()
                    .iter()
                    .map(|area| (area.x(), area.y(), area.width(), area.height()))
                    .collect();
                log.0.borrow_mut().push((label.clone(), areas));
            })))
            .unwrap();
    }

    fn take(&self) -> Vec<(String, Vec<Rect>)> {
        std::mem::take(&mut *self.0.borrow_mut())
    }

    fn labels(&self) -> Vec<String> {
        self.take().into_iter().map(|(label, _)| label).collect()
    }
}

fn update_area(session: &FakeSession, window: &GdkWindow) -> GdkWindowRegion {
    session.run(window.get_update_area()).unwrap()
}

#[test]
fn paints_clear_their_region_to_the_background_and_upload_only_it() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 40, 40);
    window.set_background_rgba(Some(rgba(RED))).unwrap();
    let paint = session
        .run(window.begin_paint_rect(rect((0, 0, 20, 20))))
        .unwrap();
    assert!(paint.is_valid());
    assert_eq!(paint.get_window().native_window(), window.native_window());
    assert_covers(&paint.get_clip(), &[(0, 0, 20, 20)], "paint clip");
    paint.fill(rect((5, 5, 5, 5)), GREEN).unwrap();
    // One paint at a time (GTK warns and ignores a nested begin).
    assert!(matches!(
        session.run(window.begin_paint_rect(rect((0, 0, 5, 5)))),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    // Cairo contexts of the paint mark nothing (no GL-flushed part).
    let cairo = paint.get_cairo_context().unwrap();
    window.mark_paint_from_clip(&cairo);
    // A context outside any paint is accepted and changes nothing either.
    let loose = window
        .create_similar_surface(GdkRasterContent::ColorAlpha, 4, 4)
        .unwrap();
    window.mark_paint_from_clip(&GdkRasterContext::new(&loose).unwrap());
    session.run(window.end_paint(paint.clone())).unwrap();
    assert!(!paint.is_valid());
    assert!(wait_for_pixel(&session, &window, 6, 6, GREEN));
    assert_eq!(window_pixel(&session, &window, 1, 1), RED);
    // A region paint with the background changed to blue touches only its rectangles.
    window.set_background_rgba(Some(rgba(BLUE))).unwrap();
    let paint = session
        .run(window.begin_paint_region(&region(&[(30, 30, 5, 5), (0, 30, 2, 2)])))
        .unwrap();
    session.run(window.end_paint(paint.clone())).unwrap();
    assert!(wait_for_pixel(&session, &window, 31, 31, BLUE));
    assert_eq!(window_pixel(&session, &window, 0, 30), BLUE);
    assert_eq!(window_pixel(&session, &window, 6, 6), GREEN, "outside kept");
    // Ended, foreign and stale contexts refuse; so do input-only and destroyed windows.
    assert!(matches!(
        session.run(window.end_paint(paint)),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    let other = shown_toplevel(&session, 50, 0, 10, 10);
    let foreign = session
        .run(other.begin_draw_frame(&region(&[(0, 0, 10, 10)])))
        .unwrap();
    assert!(matches!(
        session.run(window.end_draw_frame(foreign.clone())),
        Err(GdkWindowError::InvalidDrawingContext)
    ));
    session.run(other.end_draw_frame(foreign)).unwrap();
    let catcher = window_in(
        &session,
        Some(&window),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 0, 5, 5),
    );
    assert!(matches!(
        session.run(catcher.begin_paint_rect(rect((0, 0, 5, 5)))),
        Err(GdkWindowError::WrongWindowType)
    ));
    let open = session
        .run(window.begin_draw_frame(&region(&[(0, 0, 4, 4)])))
        .unwrap();
    session.run(window.destroy()).unwrap();
    assert!(!open.is_valid(), "destroy abandons the paint");
    assert!(session.run(window.end_draw_frame(open)).is_err());
    assert!(
        session
            .run(window.begin_paint_rect(rect((0, 0, 4, 4))))
            .is_err()
    );
    assert!(
        session
            .run(window.begin_paint_region(&region(&[])))
            .is_err()
    );
    window.mark_paint_from_clip(&GdkRasterContext::new(&loose).unwrap());
}

#[test]
fn invalidation_clips_the_update_area_after_the_handler_saw_the_request() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 50, 40);
    let _ = update_area(&session, &window);
    let log = HandlerLog::default();
    log.watch(&window, "T");
    session
        .run(window.invalidate_rect(Some(rect((-10, -10, 30, 30))), false))
        .unwrap();
    assert_eq!(log.take(), [("T".to_owned(), vec![(-10, -10, 30, 30)])]);
    assert_covers(
        &update_area(&session, &window),
        &[(0, 0, 20, 20)],
        "clipped",
    );
    assert!(
        update_area(&session, &window).is_empty(),
        "taken by the read"
    );
    // Damage accumulates until read; no rectangle means the whole window.
    session
        .run(window.invalidate_region(&region(&[(0, 0, 5, 5)]), false))
        .unwrap();
    session
        .run(window.invalidate_rect(Some(rect((40, 30, 20, 20))), false))
        .unwrap();
    assert_covers(
        &update_area(&session, &window),
        &[(0, 0, 5, 5), (40, 30, 10, 10)],
        "accumulated",
    );
    session.run(window.invalidate_rect(None, false)).unwrap();
    assert_covers(&update_area(&session, &window), &[(0, 0, 50, 40)], "whole");
    // A handler may edit the region, and replace or remove itself while it runs.
    let target = window.clone();
    window
        .set_invalidate_handler(Some(Rc::new(move |region: &mut GdkWindowRegion| {
            region.union_rectangle(rect((45, 0, 5, 5)));
            target.set_invalidate_handler(None).unwrap();
        })))
        .unwrap();
    session
        .run(window.invalidate_rect(Some(rect((0, 0, 1, 1))), false))
        .unwrap();
    assert_covers(
        &update_area(&session, &window),
        &[(0, 0, 1, 1), (45, 0, 5, 5)],
        "edited by the handler",
    );
    let _ = log.take();
    log.watch(&window, "T");
    session
        .run(window.invalidate_rect(Some(rect((0, 0, 1, 1))), false))
        .unwrap();
    assert_eq!(log.labels(), ["T"]);
    assert_covers(&update_area(&session, &window), &[(0, 0, 1, 1)], "plain");
    // Empty regions, hidden windows and input-only windows record nothing and call nobody.
    session
        .run(window.invalidate_region(&region(&[]), false))
        .unwrap();
    session.run(window.hide()).unwrap();
    session.run(window.invalidate_rect(None, false)).unwrap();
    assert!(log.take().is_empty());
    assert!(update_area(&session, &window).is_empty());
    let catcher = window_in(
        &session,
        Some(&window),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 0, 5, 5),
    );
    session.run(catcher.invalidate_rect(None, false)).unwrap();
    assert!(update_area(&session, &catcher).is_empty());
    // Destroyed windows refuse handlers and invalidation.
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        window.set_invalidate_handler(None),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(window.invalidate_rect(None, false)).is_err());
    assert!(session.run(window.get_update_area()).is_err());
}

/// GTK's native_probe tree: T 60x50 with A (10,5 20x20) holding G (2,3 5x5) and B (35,5 20x20).
fn tree(session: &FakeSession) -> [GdkWindow; 4] {
    let toplevel = shown_toplevel(session, 0, 0, 60, 50);
    let a = shown_child(session, &toplevel, (10, 5, 20, 20));
    let b = shown_child(session, &toplevel, (35, 5, 20, 20));
    let g = shown_child(session, &a, (2, 3, 5, 5));
    for window in [&toplevel, &a, &b, &g] {
        let _ = update_area(session, window);
    }
    [toplevel, a, b, g]
}

#[test]
fn recursive_invalidation_reaches_children_in_gtk_order() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let [toplevel, a, b, g] = tree(&session);
    let log = HandlerLog::default();
    for (window, label) in [(&toplevel, "T"), (&a, "A"), (&b, "B"), (&g, "G")] {
        log.watch(window, label);
    }
    let asked = Rc::new(RefCell::new(Vec::new()));
    let record = asked.clone();
    let (top_id, a_id) = (toplevel.native_window().id(), a.native_window().id());
    let all = region(&[(0, 0, 100, 100)]);
    session
        .run(toplevel.invalidate_maybe_recurse(&all, move |parent| {
            let id = parent.native_window().id();
            record
                .borrow_mut()
                .push(if id == top_id { "T" } else { "A" });
            true
        }))
        .unwrap();
    assert_eq!(*asked.borrow(), ["T", "T", "A"], "called with the parent");
    let label = |label: &str, area: Rect| (label.to_owned(), vec![area]);
    assert_eq!(
        log.take(),
        [
            label("B", (-35, -5, 100, 100)),
            label("G", (-12, -8, 100, 100)),
            label("A", (-10, -5, 100, 100)),
            label("T", (0, 0, 100, 100)),
        ]
    );
    assert_covers(&update_area(&session, &toplevel), &[(0, 0, 60, 50)], "T");
    assert_covers(&update_area(&session, &a), &[(0, 0, 20, 20)], "A");
    assert_covers(&update_area(&session, &b), &[(0, 0, 20, 20)], "B");
    assert_covers(&update_area(&session, &g), &[(0, 0, 5, 5)], "G");
    // A refusing predicate stops the recursion below that parent.
    session
        .run(
            toplevel
                .invalidate_maybe_recurse(&all, move |parent| parent.native_window().id() != a_id),
        )
        .unwrap();
    assert_eq!(log.labels(), ["B", "A", "T"]);
    assert!(update_area(&session, &g).is_empty());
    // The children flag of invalidate_rect recurses into every mapped child.
    session.run(toplevel.invalidate_rect(None, true)).unwrap();
    assert_eq!(log.labels(), ["B", "G", "A", "T"]);
    session
        .run(toplevel.invalidate_region(&region(&[(0, 0, 12, 12)]), false))
        .unwrap();
    assert_eq!(log.labels(), ["T"]);
    // Hidden children are skipped; an empty region reaches nobody.
    session.run(b.hide()).unwrap();
    session.run(toplevel.invalidate_rect(None, true)).unwrap();
    assert_eq!(log.labels(), ["G", "A", "T"]);
    session
        .run(toplevel.invalidate_maybe_recurse(&region(&[]), |_| true))
        .unwrap();
    assert!(log.take().is_empty());
    // Destroying a mapped child damages its area in the parent first, as GDK does.
    session.run(a.destroy()).unwrap();
    assert_eq!(log.take(), [("T".to_owned(), vec![(10, 5, 20, 20)])]);
    session.run(toplevel.invalidate_rect(None, true)).unwrap();
    assert_eq!(log.labels(), ["T"]);
    assert!(
        session
            .run(a.invalidate_maybe_recurse(&all, |_| true))
            .is_err()
    );
}

#[test]
fn move_region_and_scroll_invalidate_the_old_and_new_areas() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let [toplevel, a, b, g] = tree(&session);
    let log = HandlerLog::default();
    for (window, label) in [(&toplevel, "T"), (&a, "A"), (&b, "B"), (&g, "G")] {
        log.watch(window, label);
    }
    // GTK: the handler sees the union (-2,0 6x4); the update area is clipped to the window.
    session
        .run(toplevel.move_region(&region(&[(0, 0, 4, 4)]), -2, 0))
        .unwrap();
    let seen = log.take();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "T");
    assert_eq!(
        pixels_of(&seen[0].1),
        pixels_of(&[(-2, 0, 6, 4)]),
        "the union"
    );
    assert_covers(&update_area(&session, &toplevel), &[(0, 0, 4, 4)], "moved");
    session
        .run(toplevel.move_region(&region(&[(0, 0, 4, 4)]), 0, 0))
        .unwrap();
    assert!(log.take().is_empty(), "no offset, no damage");
    // Scrolling moves the children and invalidates everything (GTK: A at 13,7).
    session.run(toplevel.scroll(3, 2)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(session.run(a.get_position()).unwrap(), (13.0, 7.0));
    assert_eq!(session.run(b.get_position()).unwrap(), (38.0, 7.0));
    assert_eq!(
        session.run(g.get_position()).unwrap(),
        (2.0, 3.0),
        "inside A"
    );
    let label = |label: &str, area: Rect| (label.to_owned(), vec![area]);
    assert_eq!(
        log.take(),
        [
            label("B", (-38, -7, 60, 50)),
            label("G", (-15, -10, 60, 50)),
            label("A", (-13, -7, 60, 50)),
            label("T", (0, 0, 60, 50)),
        ]
    );
    assert_covers(&update_area(&session, &toplevel), &[(0, 0, 60, 50)], "T");
    assert_covers(&update_area(&session, &g), &[(0, 0, 5, 5)], "G");
    session.run(toplevel.scroll(0, 0)).unwrap();
    assert!(log.take().is_empty());
    session.run(toplevel.scroll(-3, -2)).unwrap();
    assert_eq!(session.run(a.get_position()).unwrap(), (10.0, 5.0));
    // Offsets past the X11 coordinate range refuse before moving anything.
    assert!(matches!(
        session.run(toplevel.scroll(40_000, 0)),
        Err(GdkWindowError::CoordinateRange)
    ));
    assert_eq!(session.run(a.get_position()).unwrap(), (10.0, 5.0));
    session.run(toplevel.destroy()).unwrap();
    assert!(session.run(toplevel.scroll(1, 1)).is_err());
    assert!(
        session
            .run(toplevel.move_region(&region(&[(0, 0, 1, 1)]), 1, 1))
            .is_err()
    );
}

fn draw_counter(window: &GdkWindow, color: RgbaPixel) -> Rc<RefCell<Vec<Vec<Rect>>>> {
    let draws = Rc::new(RefCell::new(Vec::new()));
    let record = draws.clone();
    window.connect_draw(move |draw| {
        let clip = draw.context.get_clip();
        record.borrow_mut().push(
            clip.rectangles()
                .iter()
                .map(|area| (area.x(), area.y(), area.width(), area.height()))
                .collect(),
        );
        for area in clip.rectangles() {
            draw.context.fill(*area, color).unwrap();
        }
    });
    draws
}

#[test]
fn process_updates_paints_damage_through_draw_handlers() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let [toplevel, a, _b, _g] = tree(&session);
    let top_draws = draw_counter(&toplevel, RED);
    let child_draws = draw_counter(&a, GREEN);
    session
        .run(toplevel.invalidate_rect(Some(rect((0, 0, 8, 8))), false))
        .unwrap();
    session
        .run(a.invalidate_rect(Some(rect((0, 0, 4, 4))), false))
        .unwrap();
    session.run(toplevel.process_updates(false)).unwrap();
    assert_eq!(top_draws.borrow().len(), 1);
    assert_eq!(
        pixels_of(&top_draws.borrow()[0]),
        pixels_of(&[(0, 0, 8, 8)])
    );
    assert!(
        child_draws.borrow().is_empty(),
        "children wait without the flag"
    );
    assert!(wait_for_pixel(&session, &toplevel, 2, 2, RED));
    assert!(update_area(&session, &toplevel).is_empty(), "consumed");
    session.run(toplevel.process_updates(false)).unwrap();
    assert_eq!(top_draws.borrow().len(), 1, "nothing left to paint");
    session.run(toplevel.process_updates(true)).unwrap();
    assert_eq!(child_draws.borrow().len(), 1);
    assert!(wait_for_pixel(&session, &a, 1, 1, GREEN));
    // process_all_updates paints every damaged window of the display.
    session
        .run(toplevel.invalidate_rect(Some(rect((50, 40, 5, 5))), false))
        .unwrap();
    session
        .run(a.invalidate_rect(Some(rect((10, 10, 2, 2))), false))
        .unwrap();
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    session.run(windows.process_all_updates()).unwrap();
    assert_eq!(
        (top_draws.borrow().len(), child_draws.borrow().len()),
        (2, 2)
    );
    assert!(wait_for_pixel(&session, &toplevel, 51, 41, RED));
    session.run(windows.process_all_updates()).unwrap();
    assert_eq!(
        (top_draws.borrow().len(), child_draws.borrow().len()),
        (2, 2)
    );
    // A window with a paint in progress keeps its damage.
    let paint = session
        .run(toplevel.begin_paint_rect(rect((0, 0, 1, 1))))
        .unwrap();
    session.run(toplevel.invalidate_rect(None, false)).unwrap();
    session.run(toplevel.process_updates(false)).unwrap();
    assert_eq!(top_draws.borrow().len(), 2);
    session.run(toplevel.end_paint(paint)).unwrap();
    session.run(windows.process_all_updates()).unwrap();
    assert_eq!(top_draws.borrow().len(), 3);
    session.run(a.destroy()).unwrap();
    session.run(windows.process_all_updates()).unwrap();
    assert!(session.run(a.process_updates(false)).is_err());
}

#[test]
fn frozen_windows_keep_their_damage_until_thawed() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let [toplevel, a, _b, _g] = tree(&session);
    let draws = draw_counter(&toplevel, RED);
    let child_draws = draw_counter(&a, GREEN);
    toplevel.freeze_updates().unwrap();
    toplevel.freeze_updates().unwrap();
    session.run(toplevel.invalidate_rect(None, false)).unwrap();
    session.run(toplevel.process_updates(false)).unwrap();
    assert!(draws.borrow().is_empty(), "frozen");
    toplevel.thaw_updates().unwrap();
    session.run(toplevel.process_updates(false)).unwrap();
    assert!(draws.borrow().is_empty(), "still frozen once");
    toplevel.thaw_updates().unwrap();
    session.run(toplevel.process_updates(false)).unwrap();
    assert_eq!(draws.borrow().len(), 1, "the kept damage is painted");
    assert!(matches!(
        toplevel.thaw_updates(),
        Err(GdkWindowError::UnbalancedFreeze)
    ));
    // Freezing the toplevel's updates holds the children too, until the matching thaw.
    toplevel.freeze_toplevel_updates_libgtk_only().unwrap();
    session.run(a.invalidate_rect(None, false)).unwrap();
    session.run(toplevel.process_updates(true)).unwrap();
    assert!(child_draws.borrow().is_empty());
    assert!(matches!(
        a.freeze_toplevel_updates_libgtk_only(),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(a.thaw_toplevel_updates_libgtk_only().is_err());
    toplevel.thaw_toplevel_updates_libgtk_only().unwrap();
    session.run(toplevel.process_updates(true)).unwrap();
    assert_eq!(child_draws.borrow().len(), 1);
    assert!(
        toplevel.thaw_toplevel_updates_libgtk_only().is_err(),
        "unbalanced"
    );
    session.run(toplevel.destroy()).unwrap();
    assert!(toplevel.freeze_updates().is_err());
    assert!(toplevel.thaw_updates().is_err());
    assert!(toplevel.freeze_toplevel_updates_libgtk_only().is_err());
}

#[test]
fn debug_updates_flash_invalidated_areas_per_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    window.set_background_rgba(Some(rgba(BLUE))).unwrap();
    let paint = session
        .run(window.begin_paint_rect(rect((0, 0, 30, 30))))
        .unwrap();
    session.run(window.end_paint(paint)).unwrap();
    assert!(wait_for_pixel(&session, &window, 5, 5, BLUE));
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    assert!(!GdkWindow::get_debug_updates(&windows));
    GdkWindow::set_debug_updates(&windows, true);
    assert!(GdkWindow::get_debug_updates(&windows));
    let other = FakeX::plain();
    let elsewhere = FakeSession::open(&other);
    let other_windows = GdkWindowDisplay::from_native(&elsewhere.display).unwrap();
    assert!(!GdkWindow::get_debug_updates(&other_windows), "per display");
    // The invalidated area flashes red at once, then the paint replaces it.
    session
        .run(window.invalidate_rect(Some(rect((0, 0, 10, 10))), false))
        .unwrap();
    assert!(wait_for_pixel(&session, &window, 5, 5, RED));
    assert_eq!(window_pixel(&session, &window, 20, 20), BLUE);
    session.run(window.process_updates(false)).unwrap();
    assert!(wait_for_pixel(&session, &window, 5, 5, BLUE));
    GdkWindow::set_debug_updates(&windows, false);
    session
        .run(window.invalidate_rect(Some(rect((0, 0, 10, 10))), false))
        .unwrap();
    assert_eq!(window_pixel(&session, &window, 5, 5), BLUE, "no flash");
    // The flag outlives its windows.
    GdkWindow::set_debug_updates(&windows, true);
    session.run(window.destroy()).unwrap();
    assert!(GdkWindow::get_debug_updates(&windows));
}

#[test]
fn backgrounds_round_trip_as_gtk_patterns_and_reach_the_server() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    // GTK: a new window has a transparent solid pattern.
    let initial = window.get_background_pattern().expect("a pattern");
    assert_eq!(initial.rgba_color(), Some(GdkRgba::new(0.0, 0.0, 0.0, 0.0)));
    window.set_background_rgba(Some(rgba(RED))).unwrap();
    let first = window.get_background_pattern().unwrap();
    assert_eq!(first.solid_color(), Some(RED));
    window.set_background_rgba(Some(rgba(RED))).unwrap();
    assert!(
        window
            .get_background_pattern()
            .unwrap()
            .same_pattern(&first),
        "the same colour keeps the pattern"
    );
    window
        .set_background(Some(GdkColor {
            pixel: 0,
            red: 0,
            green: 0xffff,
            blue: 0,
        }))
        .unwrap();
    assert_eq!(
        window.get_background_pattern().unwrap().solid_color(),
        Some(GREEN)
    );
    let pattern = GdkBackgroundPattern::solid(BLUE);
    window.set_background_pattern(Some(&pattern)).unwrap();
    assert!(
        window
            .get_background_pattern()
            .unwrap()
            .same_pattern(&pattern)
    );
    // The server background follows: an exposure clears to blue.
    session.run(window.hide()).unwrap();
    session.run(window.show()).unwrap();
    assert!(wait_for_pixel(&session, &window, 15, 15, BLUE));
    window.set_background_pattern(None).unwrap();
    assert!(window.get_background_pattern().is_none());
    window.set_background_rgba(None).unwrap();
    assert!(window.get_background_pattern().is_none());
    // Input-only windows never have a background (GTK: NULL before and after a set).
    let catcher = window_in(
        &session,
        Some(&window),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 0, 5, 5),
    );
    assert!(catcher.get_background_pattern().is_none());
    catcher.set_background_rgba(Some(rgba(RED))).unwrap();
    assert!(catcher.get_background_pattern().is_none());
    // Destroyed windows drop the pattern and ignore new ones.
    window.set_background_rgba(Some(rgba(RED))).unwrap();
    session.run(window.destroy()).unwrap();
    assert!(window.get_background_pattern().is_none());
    window.set_background_rgba(Some(rgba(GREEN))).unwrap();
    assert!(window.get_background_pattern().is_none());
}

#[test]
fn similar_surfaces_take_the_window_scale_and_refuse_bad_sizes() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 30, 30);
    let surface = window
        .create_similar_surface(GdkRasterContent::ColorAlpha, 10, 5)
        .unwrap();
    assert_eq!(
        (surface.dimensions().width(), surface.dimensions().height()),
        (10, 5)
    );
    assert_eq!(surface.device_scale(), window.get_scale_factor());
    assert_eq!(surface.content(), GdkRasterContent::ColorAlpha);
    let color = window
        .create_similar_surface(GdkRasterContent::Color, 1, 1)
        .unwrap();
    assert_eq!(color.content(), GdkRasterContent::Color);
    for (width, height) in [(0, 5), (5, 0), (-1, 5)] {
        assert!(matches!(
            window.create_similar_surface(GdkRasterContent::Color, width, height),
            Err(GdkRasterError::InvalidSize)
        ));
    }
    let image = window
        .create_similar_image_surface(GdkRasterContent::Alpha, 4, 3, 0)
        .unwrap();
    assert_eq!(
        (image.dimensions().width(), image.dimensions().height()),
        (4, 3)
    );
    assert_eq!(
        image.device_scale(),
        ScaleFactor::default(),
        "scale 0: the window's"
    );
    let doubled = window
        .create_similar_image_surface(GdkRasterContent::Color, 4, 3, 2)
        .unwrap();
    assert_eq!(doubled.device_scale(), ScaleFactor::new(2, 1).unwrap());
    assert_eq!(
        (doubled.dimensions().width(), doubled.dimensions().height()),
        (4, 3),
        "image sizes are device pixels"
    );
    assert!(matches!(
        window.create_similar_image_surface(GdkRasterContent::Color, 4, 3, -1),
        Err(GdkRasterError::InvalidScale)
    ));
    assert!(matches!(
        window.create_similar_image_surface(GdkRasterContent::Color, 0, 3, 1),
        Err(GdkRasterError::InvalidSize)
    ));
    let catcher = window_in(
        &session,
        Some(&window),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 0, 5, 5),
    );
    assert!(
        catcher
            .create_similar_surface(GdkRasterContent::Color, 2, 2)
            .is_err()
    );
    session.run(window.destroy()).unwrap();
    assert!(
        window
            .create_similar_surface(GdkRasterContent::Color, 2, 2)
            .is_err()
    );
    assert!(
        window
            .create_similar_image_surface(GdkRasterContent::Color, 2, 2, 1)
            .is_err()
    );
}

#[test]
fn composited_children_redirect_and_damage_their_parent() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let parent = shown_toplevel(&session, 0, 0, 40, 40);
    let inner = shown_child(&session, &parent, (5, 5, 10, 10));
    let hidden = child(&session, &parent, (20, 20, 5, 5));
    let _ = update_area(&session, &parent);
    assert!(!inner.get_composited(), "GTK default FALSE");
    session.run(inner.set_composited(true)).unwrap();
    assert!(inner.get_composited());
    assert_covers(
        &update_area(&session, &parent),
        &[(5, 5, 10, 10)],
        "the parent repaints the child's area",
    );
    session.run(inner.set_composited(true)).unwrap();
    assert!(
        update_area(&session, &parent).is_empty(),
        "no change, no damage"
    );
    session.run(inner.set_composited(false)).unwrap();
    assert!(!inner.get_composited());
    assert_covers(&update_area(&session, &parent), &[(5, 5, 10, 10)], "back");
    // Unmapped children change without damaging the parent.
    session.run(hidden.set_composited(true)).unwrap();
    assert!(hidden.get_composited());
    assert!(update_area(&session, &parent).is_empty());
    let catcher = window_in(
        &session,
        Some(&parent),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 0, 5, 5),
    );
    assert!(matches!(
        session.run(catcher.set_composited(true)),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(!catcher.get_composited());
    session.run(inner.destroy()).unwrap();
    assert!(session.run(inner.set_composited(true)).is_err());
    // Without the Composite extension the request refuses and nothing changes.
    let plain = FakeX::start(FakeXOptions::default().without_extension("Composite"));
    let bare = FakeSession::open(&plain);
    let top = shown_toplevel(&bare, 0, 0, 20, 20);
    let kid = shown_child(&bare, &top, (0, 0, 5, 5));
    assert!(bare.run(kid.set_composited(true)).is_err());
    assert!(!kid.get_composited());
}

#[test]
fn window_gl_contexts_share_one_paint_context_per_window() {
    in_gl_sandbox(
        "gdk_g06_painting::window_gl_contexts_share_one_paint_context_per_window",
        FakeXOptions::default(),
        |fake| {
            let session = GdkGlSession::new(&fake.display.identity()).unwrap();
            let window = fake.toplevel(0, 0, 16, 16);
            let first = fake.run(window.create_gl_context(&session)).unwrap();
            let second = fake.run(window.create_gl_context(&session)).unwrap();
            assert!(!first.same_context(&second));
            let paint = first.get_shared_context().expect("the paint context");
            assert!(
                second
                    .get_shared_context()
                    .is_some_and(|shared| shared.same_context(&paint))
            );
            assert_eq!(
                first.get_window().map(|got| got.native_window()),
                Some(window.native_window())
            );
            first.make_current(&session).unwrap();
            assert!(first.get_version().is_ok());
            session.clear_current().unwrap();
            let inner = crate::gdk_g06_support::child(fake, &window, (0, 0, 4, 4));
            let nested = fake.run(inner.create_gl_context(&session)).unwrap();
            assert_eq!(
                nested.get_window().map(|got| got.native_window()),
                Some(inner.native_window()),
                "a child window has its own context"
            );
            fake.run(window.destroy()).unwrap();
            assert!(fake.run(window.create_gl_context(&session)).is_err());
            assert!(fake.run(inner.create_gl_context(&session)).is_err());
        },
    );
}

#[test]
fn draw_frames_keep_the_requested_clip_and_draw_inside_the_window() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    window.set_background_rgba(Some(rgba(BLUE))).unwrap();
    let requested = region(&[(-5, -5, 100, 20), (0, 25, 30, 5)]);
    let frame = session.run(window.begin_draw_frame(&requested)).unwrap();
    // GTK keeps the requested region as the frame clip, beyond the window too.
    assert_covers(
        &frame.get_clip(),
        &[(-5, -5, 100, 20), (0, 25, 30, 5)],
        "the requested clip",
    );
    for area in frame.get_clip().rectangles() {
        frame.fill(*area, GREEN).unwrap();
    }
    session.run(window.end_draw_frame(frame)).unwrap();
    assert!(wait_for_pixel(&session, &window, 29, 14, GREEN));
    assert_eq!(window_pixel(&session, &window, 0, 0), GREEN);
    assert_eq!(window_pixel(&session, &window, 10, 27), GREEN);
    assert_ne!(
        window_pixel(&session, &window, 10, 20),
        GREEN,
        "outside the frame"
    );
    // An empty region is a valid frame that draws nothing.
    let empty = session.run(window.begin_draw_frame(&region(&[]))).unwrap();
    assert!(empty.get_clip().is_empty());
    session.run(window.end_draw_frame(empty)).unwrap();
    assert_eq!(window_pixel(&session, &window, 0, 0), GREEN);
}

#[test]
fn server_exposures_become_damage_that_waits_while_frozen() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    crate::gdk_g02_support::pump_for(&session, std::time::Duration::from_millis(150));
    session.run(window.process_updates(false)).unwrap();
    let log = HandlerLog::default();
    log.watch(&window, "T");
    let draws = draw_counter(&window, GREEN);
    window.freeze_updates().unwrap();
    session.run(window.hide()).unwrap();
    session.run(window.show()).unwrap();
    crate::gdk_g02_support::pump_for(&session, std::time::Duration::from_millis(200));
    assert!(
        !log.labels().is_empty(),
        "exposures run the invalidate handler"
    );
    session.run(window.process_updates(false)).unwrap();
    assert!(draws.borrow().is_empty(), "frozen");
    window.thaw_updates().unwrap();
    session.run(window.process_updates(false)).unwrap();
    assert_eq!(draws.borrow().len(), 1);
    assert_eq!(
        pixels_of(&draws.borrow()[0]),
        pixels_of(&[(0, 0, 30, 30)]),
        "the whole exposed window"
    );
    assert!(wait_for_pixel(&session, &window, 15, 15, GREEN));
}

#[test]
fn background_colours_clamp_like_cairo_and_refuse_nan() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 10, 10);
    window
        .set_background_rgba(Some(GdkRgba::new(1.5, -0.5, 0.25, 2.0)))
        .unwrap();
    assert_eq!(
        window.get_background_pattern().unwrap().rgba_color(),
        Some(GdkRgba::new(1.0, 0.0, 0.25, 1.0))
    );
    let before = window.get_background_pattern().unwrap();
    assert!(matches!(
        window.set_background_rgba(Some(GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0))),
        Err(GdkWindowError::InvalidColor)
    ));
    assert!(
        window
            .get_background_pattern()
            .unwrap()
            .same_pattern(&before)
    );
    // Legacy 16-bit colours scale to bytes with rounding.
    window
        .set_background(Some(GdkColor {
            pixel: 0,
            red: 0x8080,
            green: 0xffff,
            blue: 0x0101,
        }))
        .unwrap();
    assert_eq!(
        window.get_background_pattern().unwrap().solid_color(),
        Some(RgbaPixel::new(0x80, 0xff, 0x01, 0xff))
    );
    window.set_background(None).unwrap();
    assert!(window.get_background_pattern().is_none());
}
