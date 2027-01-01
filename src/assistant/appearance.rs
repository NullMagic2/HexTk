//! The Assistant shares one set of pages between the two presentations.
use super::*;
use crate::geometry::{PixelDimensions, PixelRect};
use crate::image::{ImageSnapshot, scale_icon_pixels};
use crate::surface::{CpuSurface, RgbaPixel};
use crate::widget::WidgetDraw;

const STEP_INSET: i32 = 4;

fn bounds(w: &WidgetState) -> Result<PixelRect, ToolkitError> {
    let a = w.allocation();
    PixelRect::new(a.x.into(), a.y.into(), a.width.max(0) as u32, a.height.max(0) as u32)
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Marker {
    selected: bool,
    done: bool,
    position: usize,
    last: bool,
}

#[derive(Clone)]
pub(super) struct Step {
    pub row: WidgetBox,
    number: Label,
    title: Label,
    marker: Rc<Cell<Marker>>,
}

impl Step {
    pub fn new() -> Result<Self, ToolkitError> {
        let row = WidgetBox::new(BoxOrientation::Horizontal, 12);
        row.widget().set_size_request(-1, 42);
        row.widget().set_margins(WidgetMargins { left: 10, right: 10, ..Default::default() });
        let number = Label::new("");
        number.widget().set_size_request(24, -1);
        number.widget().set_margin_start(9);
        let title = Label::new("");
        title.set_xalign(0.);
        title.set_ellipsize(crate::text_layout::TextEllipsizeMode::End)?;
        title.widget().set_margin_end(6);
        for (label, expand) in [(&number, false), (&title, true)] {
            label.widget().set_margin_top(STEP_INSET as i16);
            label.widget().set_margin_bottom(STEP_INSET as i16);
            label.widget().set_visible(true)?;
            row.pack_start(OwnedWidget::new(label.clone()), expand, true, 0)?;
        }
        let marker = Rc::new(Cell::new(Marker::default()));
        let state = marker.clone();
        let badge = number.widget().downgrade();
        row.widget().connect_draw(move |e| {
            if let Some(badge) = badge.upgrade() { let _ = draw_step(e, &badge, state.get()); }
            false
        })?;
        Ok(Self { row, number, title, marker })
    }

    fn update(&self, text: &str, marker: Marker) -> Result<(), ToolkitError> {
        let old = self.marker.get();
        if old.selected != marker.selected || self.title.snapshot().text.as_ref() != text {
            if marker.selected {
                self.title.set_markup(format!("<b>{}</b>", crate::text_markup::escape_text(text)))?;
            } else {
                self.title.set_text(text)?;
            }
        }
        if old == marker { return Ok(()); }
        if marker.done {
            if !old.done { self.number.set_text("")?; }
        } else if marker.selected {
            self.number.set_markup(format!("<span foreground='#ffffff' weight='bold'>{}</span>", marker.position))?;
        } else {
            self.number.set_text(marker.position.to_string())?;
        }
        self.marker.set(marker);
        let row = self.row.widget();
        if old.position != marker.position || old.last != marker.last {
            row.set_margin_top(if marker.position == 1 { 12 } else { 0 });
            row.set_margin_bottom(if marker.last { ART_HEIGHT as i16 } else { 0 });
            return row.queue_draw();
        }
        // The connecting lines between steps are unchanged on navigation.
        let r = row.allocation();
        row.queue_draw_area(0, STEP_INSET, r.width, r.height - 2 * STEP_INSET)
    }
}

fn draw_step(e: &WidgetDraw, badge: &WidgetState, m: Marker) -> Result<(), ToolkitError> {
    let r = bounds(&e.widget)?;
    if r.height() < 26 { return Ok(()); }
    let b = bounds(badge)?;
    let x = b.x() + i64::from(b.width()/2);
    let y = r.y() + i64::from(r.height()/2);
    let theme = crate::theme::current_theme();
    let accent = theme.resolved_accent;
    let line = theme.palette.borders.strong.0;
    let ctx = &e.context;
    if m.selected {
        ctx.fill_rounded_box(PixelRect::new(r.x(), r.y()+i64::from(STEP_INSET), r.width(), r.height()-2*STEP_INSET as u32)?, 7., accent.soft.0, 0, line)?;
    }
    if m.position > 1 { ctx.fill(PixelRect::new(x, r.y(), 1, (y-13-r.y()) as u32)?, line)?; }
    if !m.last { ctx.fill(PixelRect::new(x, y+13, 1, (r.bottom()-y-13) as u32)?, line)?; }
    let fill = if m.selected || m.done { accent.base.0 } else { RgbaPixel::TRANSPARENT };
    ctx.fill_rounded_box(PixelRect::new(x-12, y-12, 24, 24)?, 12., fill, u32::from(!m.selected && !m.done), line)?;
    if m.done {
        // Avoid a system-wide fallback font search for a single check mark.
        use std::sync::LazyLock;
        static CHECK: LazyLock<Arc<ImagePixels>> = LazyLock::new(|| {
            let svg = br##"<svg viewBox="0 0 14 14"><path d="M2 7l3 3 7-7" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;
            let pixels = crate::svg::SvgDocument::parse(svg)
                .and_then(|doc| doc.render(28, 28, None)).expect("assistant check mark");
            Arc::new(pixels)
        });
        let mut image = ImageSnapshot::from_pixels(CHECK.clone());
        image.logical_dimensions = Some(PixelDimensions::new(14, 14)?);
        ctx.paint_image(&image, PixelRect::new(x-7, y-7, 14, 14)?)?;
    }
    Ok(())
}

pub(super) fn sync(a: &Assistant) -> Result<(), ToolkitError> {
    let inner = &a.0;
    let banner = a.layout() == AssistantLayout::Banner;
    let (steps, current, total, heading, artwork) = {
        let s = inner.state.borrow();
        let page = s.current_page();
        let mut steps = Vec::with_capacity(if banner { 0 } else { s.pages.len() });
        let mut current = 0;
        let mut previous = None;
        let mut count = 0;
        for p in &s.pages {
            let title = p.title.as_deref().unwrap_or("");
            let visible = p.page.widget_state().is_visible();
            // Consecutive pages with the same title form one step.
            let shown = visible && (banner || !title.is_empty()) && (title.is_empty() || previous != Some(title));
            if visible { previous = Some(title); }
            if shown { count += 1; }
            if !banner { steps.push((p.step.clone(), if shown { p.title.clone() } else { None }, count)); }
            if Some(p.id) == s.current { current = count; }
        }
        let heading = page.and_then(|p| p.heading.as_deref().or(p.title.as_deref()).map(str::to_owned));
        let artwork = page.and_then(|p| if banner { p.header_image.clone() } else { p.side_image.clone() });
        (steps, current, count, heading, artwork)
    };
    a.update_page_layout()?;
    inner.sidebar.widget().set_visible(!banner && total > 0)?;
    for (step, title, index) in steps {
        step.row.widget().set_visible(title.is_some())?;
        if let Some(title) = title {
            step.update(&title, Marker {
                position: index, last: index == total, selected: index == current, done: index < current,
            })?;
        }
    }
    inner.counter.widget().set_visible(banner && current > 0)?;
    if banner && inner.artwork.progress.get() != (current, total) {
        let (old_index, old_total) = inner.artwork.progress.replace((current, total));
        if current > 0 { inner.counter.set_text(format!("Step {current} of {total}"))?; }
        let header = inner.heading_box.widget();
        let r = header.allocation();
        if r.height >= TRACK {
            let old = progress_width(r.width, old_index, old_total);
            let new = progress_width(r.width, current, total);
            header.queue_draw_area(old.min(new), r.height-TRACK, (new-old).abs(), TRACK)?;
        }
    }
    inner.heading.widget().set_visible(heading.is_some())?;
    if let Some(text) = heading && inner.heading.snapshot().text.as_ref() != text {
        inner.heading.set_markup(format!("<span size='x-large' weight='bold'>{}</span>", crate::text_markup::escape_text(&text)))?;
    }
    a.set_artwork(artwork)
}

const ART_HEIGHT: i32 = 84;
const FADE_WIDTH: i32 = 104;
const TRACK: i32 = 6;

fn progress_width(width: i32, index: usize, total: usize) -> i32 {
    (width.max(0) as usize * index / total.max(1)) as i32
}

pub(super) fn install(a: &Assistant) -> Result<(), ToolkitError> {
    let weak = a.downgrade();
    a.0.middle.widget().connect_draw(move |e| {
        if let Some(a) = weak.upgrade() { a.retain(draw_background(&a, e)); }
        false
    })?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Artwork {
    progress: Cell<(usize, usize)>,
    source: RefCell<Option<Arc<ImagePixels>>>,
    cache: RefCell<Option<(ArtKey, ImageSnapshot)>>,
}

impl Assistant {
    pub(super) fn set_artwork(&self, image: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        let art = &self.0.artwork;
        if art.source.borrow().as_ref().map(Arc::as_ptr) == image.as_ref().map(Arc::as_ptr) { return Ok(()); }
        art.source.replace(image);
        art.cache.take();
        if self.layout() == AssistantLayout::Banner {
            let header = self.0.heading_box.widget();
            let r = header.allocation();
            header.queue_draw_area(0, 0, r.width, r.height-TRACK)
        } else {
            self.invalidate_sidebar(false)
        }
    }

    pub(super) fn invalidate_sidebar(&self, style_changed: bool) -> Result<(), ToolkitError> {
        let sidebar = self.0.sidebar.widget();
        if !sidebar.is_visible() { return Ok(()); }
        let side = sidebar.allocation();
        let body = self.0.middle.widget();
        let r = body.allocation();
        let (x, y) = (side.x-r.x, side.y-r.y);
        let height = side.height.min(ART_HEIGHT);
        let fade = style_changed || self.sidebar_style() == AssistantSidebarStyle::Fade;
        let width = if fade { side.width + FADE_WIDTH } else { side.width - 1 };
        body.queue_draw_area(x, y+side.height-height, width, height)?;
        if style_changed { body.queue_draw_area(x+side.width-1, y, 1, side.height-height)?; }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ArtKey {
    size: PixelDimensions,
    dark: bool,
    banner: bool,
    fade: bool,
}

fn draw_background(a: &Assistant, e: &WidgetDraw) -> Result<(), ToolkitError> {
    let ctx = &e.context;
    let art = &a.0.artwork;
    let theme = crate::theme::current_theme();
    let banner = a.layout() == AssistantLayout::Banner;
    let fade = !banner && a.sidebar_style() == AssistantSidebarStyle::Fade;
    let rect = if banner {
        let r = bounds(&a.0.heading_box.widget())?;
        if r.height() <= TRACK as u32 || r.width() == 0 { return Ok(()); }
        let track = PixelRect::new(r.x(), r.bottom()-i64::from(TRACK), r.width(), TRACK as u32)?;
        let (index, total) = art.progress.get();
        if ctx.clip.intersection(track).is_some() && total > 0 {
            ctx.fill(track, theme.palette.borders.default.0)?;
            let filled = progress_width(r.width() as i32, index, total) as u32;
            ctx.fill(PixelRect::new(track.x(), track.y(), filled, track.height())?, theme.resolved_accent.base.0)?;
        }
        PixelRect::new(r.x(), r.y(), r.width(), r.height()-TRACK as u32)?
    } else {
        let sidebar = a.0.sidebar.widget();
        if !sidebar.is_visible() { return Ok(()); }
        let side = bounds(&sidebar)?;
        if !fade {
            ctx.fill(PixelRect::new(side.right()-1, side.y(), 1, side.height())?, theme.palette.borders.strong.0)?;
        }
        let height = side.height().min(ART_HEIGHT as u32);
        let width = if fade { (side.width()+FADE_WIDTH as u32).min(bounds(&e.widget)?.width()) } else { side.width().saturating_sub(1) };
        PixelRect::new(side.x(), side.bottom()-i64::from(height), width, height)?
    };
    if ctx.clip.intersection(rect).is_none() { return Ok(()); }
    let size = match ctx.direct_physical_target(rect)? {
        Some((_, r)) => PixelDimensions::new(r.width(), r.height())?,
        None => PixelDimensions::new(rect.width(), rect.height())?,
    };
    let key = ArtKey { size, dark: theme.variant.is_dark(), banner, fade };
    let mut cache = art.cache.borrow_mut();
    if !matches!(cache.as_ref(), Some((k,_)) if *k == key) {
        *cache = Some((key, make_art(key, art.source.borrow().clone())?));
    }
    if let Some((_, image)) = cache.as_mut() {
        image.logical_dimensions = Some(PixelDimensions::new(rect.width(), rect.height())?);
        ctx.paint_image(image, rect)?;
    }
    Ok(())
}

// Prepare the texture once per image, size and theme. Page changes and damage
// clips reuse it through the native shared-image path.
fn make_art(key: ArtKey, source: Option<Arc<ImagePixels>>) -> Result<ImageSnapshot, ToolkitError> {
    let builtin = source.is_none();
    let image = match source {
        Some(p) => p,
        None => {
            use std::sync::OnceLock;
            static LIGHT: OnceLock<Arc<ImagePixels>> = OnceLock::new();
            static DARK: OnceLock<Arc<ImagePixels>> = OnceLock::new();
            let image = if key.dark { &DARK } else { &LIGHT };
            image.get_or_init(|| {
                let data: &[u8] = if key.dark { include_bytes!("dark.png") } else { include_bytes!("light.png") };
                crate::image::decode_image_bytes(data, crate::png::PngDecodeOptions::pixbuf()).expect("built-in assistant artwork")
            }).clone()
        }
    };
    let (w,h) = (key.size.width(), key.size.height());
    let src = image.dimensions();
    let fit = (w as f64 / src.width() as f64).max(h as f64 / src.height() as f64);
    let scaled = scale_icon_pixels(image, (src.width() as f64 * fit).round() as u32, (src.height() as f64 * fit).round() as u32)?;
    if key.banner && scaled.dimensions() == key.size {
        return Ok(ImageSnapshot::from_pixels(scaled));
    }
    let stride = scaled.dimensions().width() as usize;
    let x = if builtin { stride-w as usize } else { (stride-w as usize)/2 };
    let y = (scaled.dimensions().height()-h) as usize / 2;
    let mut out = CpuSurface::new(key.size, RgbaPixel::TRANSPARENT)?;
    for (i, row) in out.pixels_mut().chunks_exact_mut(w as usize).enumerate() {
        let offset = (i+y)*stride+x;
        row.copy_from_slice(&scaled.surface().pixels()[offset..offset+w as usize]);
        if !key.banner {
            if builtin { row.reverse(); }
            let top = (i as f32 / (0.52*h as f32)).min(1.);
            for (j, pixel) in row.iter_mut().enumerate() {
                let right = if key.fade { ((1.-j as f32/w as f32)*2.).min(1.) } else { 1. };
                pixel.alpha = (pixel.alpha as f32 * top * right * if builtin { 0.78 } else { 1. }) as u8;
            }
        }
    }
    Ok(ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(out, scaled.profile()))))
}
