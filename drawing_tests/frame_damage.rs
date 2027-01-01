//! Module: hex_toolkit.tests.frame_damage
//! Purpose: Check frame-local damage and allocation reuse using public widget APIs.
//! Created: 2026-12-12
//! Architecture: Synthetic frame clock and CPU pixels keep the assertions deterministic.
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::frame_pacing::GdkFrameClock;
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{WidgetClass, WidgetDrawContext, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAxisAllocation, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SIZE: i32 = 32;
const OFFER: GdkRectangle = GdkRectangle {
    x: 0,
    y: 0,
    width: SIZE,
    height: SIZE,
};
#[derive(Default)]
struct LayoutProbe(Cell<usize>);
impl WidgetClass for LayoutProbe {
    fn adjust_size_allocation(
        &self,
        _: &WidgetState,
        _: WidgetLayoutAxis,
        allocation: WidgetAxisAllocation,
    ) -> Result<WidgetAxisAllocation, hex_toolkit::ToolkitError> {
        self.0.set(self.0.get() + 1);
        Ok(allocation)
    }
}

#[test]
fn paint_does_not_repeat_allocation_and_external_geometry_invalidates_it() {
    let probe = Rc::new(LayoutProbe::default());
    let widget = WidgetState::with_class(probe.clone());
    widget.show().unwrap();
    widget.size_allocate(OFFER).unwrap();
    let first = probe.0.get();
    assert!(first > 0);
    widget.queue_draw().unwrap();
    widget.size_allocate(OFFER).unwrap();
    assert_eq!(probe.0.get(), first);
    widget
        .set_allocation(GdkRectangle { x: 1, ..OFFER })
        .unwrap();
    widget.size_allocate(OFFER).unwrap();
    assert_eq!(widget.allocation(), OFFER);
    assert_eq!(probe.0.get(), first * 2);
    widget.queue_resize().unwrap();
    widget.size_allocate(OFFER).unwrap();
    assert_eq!(probe.0.get(), first * 3);
    widget.destroy();
}

#[test]
fn raster_damage_is_local_and_overlapping_rectangles_paint_once() {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.set_homogeneous(true).unwrap();
    let host = row.widget();
    host.show().unwrap();
    let children = [WidgetState::new(), WidgetState::new()];
    for child in &children {
        child.set_has_window(false).unwrap();
        child.show().unwrap();
        row.add(OwnedWidget::new(child.clone())).unwrap();
    }
    host.size_allocate(OFFER).unwrap();
    let size = PixelDimensions::new(SIZE as u32, SIZE as u32).unwrap();
    let target = Rc::new(RefCell::new(
        CpuSurface::new(size, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let clock = GdkFrameClock::new();
    let clips = Rc::new(RefCell::new(Vec::new()));
    let seen = clips.clone();
    host.connect_draw(move |event| {
        seen.borrow_mut().push(event.context.clip);
        true
    })
    .unwrap();
    host.attach_frame_clock(&clock, Some(WidgetDrawContext::new(target, size.bounds())))
        .unwrap();
    host.queue_draw().unwrap();
    clock.drive_at(1_000).unwrap();
    clips.borrow_mut().clear();
    let right = &children[1];
    right.queue_draw_area(1, 1, 4, 4).unwrap();
    right.queue_draw_area(2, 2, 2, 2).unwrap();
    clock.drive_at(21_000).unwrap();
    let origin = i64::from(right.allocation().x);
    assert!(origin > 0);
    assert_eq!(
        *clips.borrow(),
        [PixelRect::new(origin + 1, 1, 4, 4).unwrap()]
    );
    clips.borrow_mut().clear();
    right.queue_draw().unwrap();
    clock.drive_at(41_000).unwrap();
    assert_eq!(
        *clips.borrow(),
        [PixelRect::new(origin, 0, SIZE as u32 / 2, SIZE as u32).unwrap()]
    );
    host.destroy();
}

#[test]
fn partial_opacity_is_applied_once_to_the_clipped_group() {
    let widget = WidgetState::new();
    widget.show().unwrap();
    widget.size_allocate(OFFER).unwrap();
    widget.set_opacity(0.5);
    let size = PixelDimensions::new(SIZE as u32, SIZE as u32).unwrap();
    let target = Rc::new(RefCell::new(
        CpuSurface::new(size, RgbaPixel::BLACK).unwrap(),
    ));
    let clip = PixelRect::new(3, 4, 5, 6).unwrap();
    widget
        .connect_draw(move |draw| {
            // Overlapping fills must share one opacity group.
            draw.context.fill(size.bounds(), RgbaPixel::WHITE).unwrap();
            draw.context.fill(size.bounds(), RgbaPixel::WHITE).unwrap();
            true
        })
        .unwrap();
    widget
        .draw(&WidgetDrawContext::new(target.clone(), clip))
        .unwrap();
    let mut expected = CpuSurface::new(size, RgbaPixel::BLACK).unwrap();
    let half = u8::MAX.div_ceil(2);
    expected.fill_rect(clip, RgbaPixel::new(half, half, half, u8::MAX));
    assert_eq!(target.borrow().pixels(), expected.pixels());
    widget.destroy();
}

#[test]
fn retained_page_reuses_pixels_until_child_damage_or_resize() {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let page = row.widget();
    row.set_homogeneous(true).unwrap();
    page.show().unwrap();
    page.set_retain_drawing(true).unwrap();
    let child = WidgetState::new();
    child.set_has_window(false).unwrap();
    child.show().unwrap();
    row.add(OwnedWidget::new(child.clone())).unwrap();
    page.size_allocate(OFFER).unwrap();
    let draws = Rc::new(Cell::new(0));
    let seen = draws.clone();
    let size = PixelDimensions::new(SIZE as u32, SIZE as u32).unwrap();
    page.connect_draw(move |draw| {
        seen.set(seen.get() + 1);
        draw.context.fill(size.bounds(), RgbaPixel::WHITE).unwrap();
        true
    })
    .unwrap();
    let paint = || {
        let target = Rc::new(RefCell::new(
            CpuSurface::new(size, RgbaPixel::BLACK).unwrap(),
        ));
        page.draw(&WidgetDrawContext::new(target.clone(), size.bounds()))
            .unwrap();
        assert_eq!(target.borrow().pixels()[0], RgbaPixel::WHITE);
        draws.get()
    };
    assert_eq!(paint(), 1);
    page.hide().unwrap();
    page.show().unwrap();
    assert_eq!(paint(), 1);
    page.hide().unwrap();
    child.queue_draw().unwrap();
    page.show().unwrap();
    assert_eq!(paint(), 2);
    assert_eq!(paint(), 2);
    page.size_allocate(GdkRectangle {
        width: SIZE / 2,
        ..OFFER
    })
    .unwrap();
    assert_eq!(paint(), 3);
    page.set_retain_drawing(false).unwrap();
    assert_eq!(paint(), 4);
    assert_eq!(paint(), 5);
    page.destroy();
}

#[test]
fn redraw_requested_during_paint_does_not_retain_stale_pixels() {
    let page = WidgetState::new();
    page.show().unwrap();
    page.size_allocate(OFFER).unwrap();
    page.set_retain_drawing(true).unwrap();
    let draws = Rc::new(Cell::new(0));
    let seen = draws.clone();
    let widget = page.downgrade();
    page.connect_draw(move |_| {
        seen.set(seen.get() + 1);
        if seen.get() == 1 {
            widget.upgrade().unwrap().queue_draw().unwrap();
        }
        true
    })
    .unwrap();
    let size = PixelDimensions::new(SIZE as u32, SIZE as u32).unwrap();
    let target = Rc::new(RefCell::new(
        CpuSurface::new(size, RgbaPixel::BLACK).unwrap(),
    ));
    let context = WidgetDrawContext::new(target, size.bounds());
    for expected in [1, 2, 2] {
        page.draw(&context).unwrap();
        assert_eq!(draws.get(), expected);
    }
    page.destroy();
}

#[test]
fn retained_layer_serves_partial_damage_and_tracks_display_scale() {
    let page = WidgetState::new();
    page.show().unwrap();
    page.size_allocate(OFFER).unwrap();
    page.set_retain_drawing(true).unwrap();
    let draws = Rc::new(Cell::new(0));
    let seen = draws.clone();
    let size = PixelDimensions::new(SIZE as u32, SIZE as u32).unwrap();
    page.connect_draw(move |draw| {
        seen.set(seen.get() + 1);
        draw.context.fill(size.bounds(), RgbaPixel::WHITE).unwrap();
        true
    })
    .unwrap();
    let target = Rc::new(RefCell::new(
        CpuSurface::new(size, RgbaPixel::BLACK).unwrap(),
    ));
    let full = WidgetDrawContext::new(target.clone(), size.bounds());
    page.draw(&full).unwrap();
    let clip = PixelRect::new(2, 3, 5, 6).unwrap();
    target
        .borrow_mut()
        .fill_rect(size.bounds(), RgbaPixel::BLACK);
    page.draw(&WidgetDrawContext::new(target.clone(), clip))
        .unwrap();
    let mut expected = CpuSurface::new(size, RgbaPixel::BLACK).unwrap();
    expected.fill_rect(clip, RgbaPixel::WHITE);
    assert_eq!(target.borrow().pixels(), expected.pixels());
    assert_eq!(draws.get(), 1);
    let scaled = full
        .with_scale(hex_toolkit::scaling::ScaleFactor::new(2, 1).unwrap())
        .unwrap();
    page.draw(&scaled).unwrap();
    assert_eq!(draws.get(), 2);
    page.queue_draw_area(1, 1, 1, 1).unwrap();
    page.draw(&scaled).unwrap();
    assert_eq!(draws.get(), 3);
    page.destroy();
}

#[test]
fn clipped_translucent_image_keeps_source_position_and_opacity() {
    use hex_toolkit::color::RgbProfile;
    use hex_toolkit::image::Image;
    let size = PixelDimensions::new(4, 1).unwrap();
    let ink = RgbaPixel::new(24, 90, 155, 127);
    let mut source = CpuSurface::new(size, RgbaPixel::TRANSPARENT).unwrap();
    source.set_pixel(0, 0, RgbaPixel::WHITE).unwrap();
    source.set_pixel(1, 0, ink).unwrap();
    source.set_pixel(3, 0, RgbaPixel::WHITE).unwrap();
    let image = Image::new_from_surface(source, RgbProfile::Srgb);
    image.widget().show().unwrap();
    image
        .widget()
        .size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: 4,
            height: 1,
        })
        .unwrap();
    let target = Rc::new(RefCell::new(
        CpuSurface::new(size, RgbaPixel::BLACK).unwrap(),
    ));
    let mut context = WidgetDrawContext::new(target.clone(), PixelRect::new(1, 0, 2, 1).unwrap());
    context.opacity = 0.5;
    image.widget().draw(&context).unwrap();
    let expected = RgbaPixel { alpha: 64, ..ink }.source_over(RgbaPixel::BLACK);
    assert_eq!(
        target.borrow().pixels(),
        &[
            RgbaPixel::BLACK,
            expected,
            RgbaPixel::BLACK,
            RgbaPixel::BLACK
        ]
    );
}

mod window_damage;
mod raster;
