//! Module: hex_toolkit.image
//! Purpose: Own immutable raster images, decoding, icon resolution, and clipped widget painting.

use crate::box_layout::BoxMeasurement;
use crate::color::{ProfiledColor, RgbProfile};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{PixelDimensions, PixelRect};
use crate::icon_set::{IconNameRequest, IconSize, IconSizes};
use crate::identity::OwnerId;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::png::{PngDecodeOptions, decode_png_rgba};
use crate::scaling::ScaleFactor;
use crate::signal::{HandlerId, Signal};
use crate::surface::{CpuSurface, RgbaPixel, SurfaceError};
use crate::widget::{WidgetClass, WidgetDraw, WidgetState, WidgetTick, WidgetTickId};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis};
use crate::widget_object::WidgetObject;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, Weak as SyncWeak};

pub const IMAGE_DEFAULT_PIXEL_SIZE: i32 = -1;
pub const MAX_IMAGE_DECODE_BYTES: usize = crate::png::MAX_PNG_BYTES;
const NANOSECONDS_PER_MICROSECOND: u64 = 1000;
const PNG_SIGNATURE_BYTES: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const MISSING_IMAGE_SIZE: IconSize = IconSize::BUTTON;

pub type ImageError = ToolkitError;
pub type ImageSourceId = OwnerId;

fn img_err(kind: ErrorKind, msg: &'static str) -> ImageError { ToolkitError::new(ErrorDomain::Render, kind, msg) }
fn bounds_err() -> ImageError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImagePixelChannels { Rgb, Rgba }

#[derive(Debug)]
pub struct ImagePixels { surface: CpuSurface, profile: RgbProfile, channels: ImagePixelChannels }

pub(crate) struct ImageLinearSample { pub premultiplied: [f64; 3], pub alpha: f64 }

impl ImagePixels {
    pub fn new(surface: CpuSurface, profile: RgbProfile) -> Self {
        Self { surface, profile, channels: ImagePixelChannels::Rgba }
    }

    pub fn new_with_channels(mut surface: CpuSurface, profile: RgbProfile, channels: ImagePixelChannels) -> Result<Self, SurfaceError> {
        if channels == ImagePixelChannels::Rgb {
            for pixel in surface.pixels_mut() { pixel.alpha = u8::MAX; }
        }
        Ok(Self { surface, profile, channels })
    }

    pub fn from_png(bytes: &[u8], options: PngDecodeOptions) -> Result<Self, ImageError> {
        let decoded = decode_png_rgba(bytes, options)?;
        let (dimensions, profile) = (decoded.dimensions(), decoded.profile());
        Ok(Self::new(CpuSurface::from_pixels(dimensions, decoded.into_pixels())?, profile))
    }

    pub fn surface(&self) -> &CpuSurface { &self.surface }
    pub fn profile(&self) -> RgbProfile { self.profile }
    pub fn dimensions(&self) -> PixelDimensions { self.surface.dimensions() }
    pub fn channels(&self) -> ImagePixelChannels { self.channels }
    pub fn has_alpha(&self) -> bool { self.channels == ImagePixelChannels::Rgba }

    pub(crate) fn into_surface(self: Arc<Self>) -> CpuSurface {
        Arc::try_unwrap(self).map_or_else(|shared| shared.surface.clone(), |image| image.surface)
    }

    pub(crate) fn sample_linear(&self, x: f64, y: f64, output: RgbProfile) -> Result<ImageLinearSample, ImageError> {
        if !x.is_finite() || !y.is_finite() { return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source")); }
        let dims = self.dimensions();
        let [(x0, x1, fx), (y0, y1, fy)] = [(x, dims.width()), (y, dims.height())].map(|(pos, extent)| {
            let c = (pos - 0.5).clamp(0.0, f64::from(extent - 1));
            let lo = c.floor() as u32;
            (lo, (lo + 1).min(extent - 1), c - f64::from(lo))
        });
        let (pixels, stride) = (self.surface.pixels(), dims.width() as usize);
        let mut sample = ImageLinearSample { premultiplied: [0.0; 3], alpha: 0.0 };
        for (px, py, weight) in [
            (x0, y0, (1.0 - fx) * (1.0 - fy)),
            (x1, y0, fx * (1.0 - fy)),
            (x0, y1, (1.0 - fx) * fy),
            (x1, y1, fx * fy),
        ] {
            if weight == 0.0 { continue; }
            let pixel = pixels[py as usize * stride + px as usize];
            if pixel.alpha == 0 { continue; }
            let color = ProfiledColor::from_pixel(pixel, self.profile);
            let alpha = color.alpha() * weight;
            sample.alpha += alpha;
            let linear = if self.profile == output { ProfiledColor::linear_pixel(pixel) } else { color.linear_in(output) };
            for (dst, val) in sample.premultiplied.iter_mut().zip(linear) { *dst += val * alpha; }
        }
        Ok(sample)
    }
}

#[derive(Clone, Debug)]
pub enum ImageStorage { Empty, Pixels(Arc<ImagePixels>) }

impl PartialEq for ImageStorage {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Empty, Self::Empty) => true,
            (Self::Pixels(a), Self::Pixels(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageStorageType { Empty, Pixels, IconName, Gicon, Animation, Surface }

impl ImageStorage {
    pub fn storage_type(&self) -> ImageStorageType {
        match self { Self::Empty => ImageStorageType::Empty, Self::Pixels(_) => ImageStorageType::Pixels }
    }
    pub fn pixels(&self) -> Option<&Arc<ImagePixels>> {
        match self { Self::Empty => None, Self::Pixels(p) => Some(p) }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImageOrigin { Pixels, Surface, Png, File(PathBuf), Resource(String), Icon(ImageIcon), Animation }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ImageAlign { Start, #[default] Center, End, Fractional(f32) }

impl ImageAlign {
    pub fn from_fraction(value: f32) -> Result<Self, ImageError> {
        if !value.is_finite() { return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source")); }
        Ok(match value.clamp(0.0, 1.0) {
            0.0 => Self::Start,
            0.5 => Self::Center,
            1.0 => Self::End,
            v => Self::Fractional(v),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImageGicon {
    Custom(crate::gdk_desktop::GdkLaunchIconObject),
    Themed(Arc<[Arc<str>]>),
    File(PathBuf),
    Bytes { mime_type: Arc<str>, bytes: Arc<[u8]> },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImageIcon {
    Name(Arc<str>),
    Gicon(Arc<ImageGicon>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageIconRequest {
    pub icon: ImageIcon,
    pub semantic_size: IconSize,
    pub width: u32,
    pub height: u32,
    pub use_fallback: bool,
    pub force_size: bool,
    pub symbolic: Option<crate::icon_theme::IconSymbolicColors>,
}

/// Symbolic icons share the current foreground and the image widget's scale cache.
pub(crate) struct ButtonSymbol;

impl ImageIconProvider for ButtonSymbol {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.load_for_scale(request, ScaleFactor::default())
    }

    fn load_for_scale(&self, request: &ImageIconRequest, scale: ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Name(name) = &request.icon else { return Ok(None); };
        let path = match name.as_ref() {
            "places-recent-symbolic" => "M8 1a7 7 0 1 1 0 14A7 7 0 0 1 8 1M8 4v4h3",
            "places-home-symbolic" => "M1 7.5L8 1l7 6.5M2.5 6.5V15H6v-5h4v5h3.5V6.5",
            "places-pin-symbolic" => "M8 1l6 3-2.5 1.5L10 9l.5 3-8-4L6 7l2-3.5zM6.5 10L4 15",
            "places-eject-symbolic" => "M2 10l6-7 6 7zM2 13.5h12",
            "places-add-symbolic" => "M4.5 8h7M8 4.5v7",
            "external-link-symbolic" => "M7 2.5H3A1.5 1.5 0 0 0 1.5 4v9A1.5 1.5 0 0 0 3 14.5h9a1.5 1.5 0 0 0 1.5-1.5V9M7 9L14.5 1.5M9.5 1.5h5v5",
            "pan-down-symbolic" => "M3 5.5 L8 10.5 L13 5.5",
            "pan-up-symbolic" => "M3 10.5 L8 5.5 L13 10.5",
            "pan-start-symbolic" => "M10.5 3 L5.5 8 L10.5 13",
            "pan-end-symbolic" => "M5.5 3 L10.5 8 L5.5 13",
            "changes-prevent-symbolic" => "M4.5 7V4.5a3.5 3.5 0 0 1 7 0V7",
            "changes-allow-symbolic" => "M4.5 7V4.5a3.5 3.5 0 0 1 6.9-.9",
            "scale-symbolic" => "M1 4.5h2m4 0h8M1 11.5h8m4 0h2M3 4.5a2 2 0 1 0 4 0a2 2 0 1 0-4 0M9 11.5a2 2 0 1 0 4 0a2 2 0 1 0-4 0",
            "list-add-symbolic" => "M2 8h12M8 2v12",
            "list-remove-symbolic" => "M2 8h12",
            "audio-volume-muted-symbolic" => "M10.5 6.3l3.5 3.5M14 6.3l-3.5 3.5",
            "audio-volume-low-symbolic" => "M10 6q1.5 2 0 4",
            "audio-volume-medium-symbolic" => "M10 6q1.5 2 0 4M12 4q3 4 0 8",
            "audio-volume-high-symbolic" => "M9 6q1.5 2 0 4M11 4.5q2.5 3.5 0 7M13 2.5q4 5.5 0 11",
            "open-menu-symbolic" => "M2 3 H14 M2 8 H14 M2 13 H14",
            _ => return Ok(None),
        };
        let size = i64::from(request.width.min(request.height).max(1));
        let px = scale.snap_edge(size).unwrap_or(size).clamp(1, 256) as u32;
        let ink = if name.as_ref() == "places-add-symbolic" { crate::theme::ThemeColor::WHITE.pixel() } else { request.symbolic.as_ref()
            .map(|s| s.foreground.convert(crate::color::RgbProfile::Srgb).color.to_pixel())
            .unwrap_or_else(|| crate::toggle_style::ToggleStyle::current().off_ink) };
        let (body, stroke) = match name.as_ref() {
            "changes-prevent-symbolic" | "changes-allow-symbolic" => (
                "M4 7h8q1.5 0 1.5 1.5v5q0 1.5-1.5 1.5H4q-1.5 0-1.5-1.5v-5Q2.5 7 4 7z ",
                1.3,
            ),
            n if n.starts_with("places-") => ("", 1.35),
            "scale-symbolic" => ("", 1.5),
            n if n.starts_with("audio-volume-") => ("", 1.25),
            _ => ("", 1.8),
        };
        let speaker = if name.as_ref() == "places-add-symbolic" {
            r##"<circle cx="8" cy="8" r="7.6" fill="#38a52c"/>"##.to_owned()
        } else if name.starts_with("audio-volume-") {
            format!(r##"<path d="M1 5.5h2.3L7.4 2.2v11.6l-4.1-3.3H1z" fill="#{:02x}{:02x}{:02x}" fill-opacity="{}"/>"##,
                ink.red, ink.green, ink.blue, f64::from(ink.alpha) / 255.0)
        } else { String::new() };
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{speaker}<path d="{body}{path}" fill="none" stroke="#{:02x}{:02x}{:02x}" stroke-opacity="{}" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"/></svg>"##,
            ink.red, ink.green, ink.blue, f64::from(ink.alpha) / 255.0
        );
        let doc = crate::svg::SvgDocument::parse(svg.as_bytes())
            .map_err(|_| img_err(ErrorKind::Render, "button symbol path"))?;
        let pixels = doc.render(px, px, None)
            .map_err(|_| img_err(ErrorKind::Render, "button symbol render"))?;
        Ok(Some(Arc::new(pixels)))
    }
}

pub trait ImageIconProvider {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError>;

    fn load_for_scale(&self, request: &ImageIconRequest, scale: ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if scale == ScaleFactor::default() { return self.load(request); }
        let dims = scaled_icon_dimensions(PixelDimensions::new(request.width, request.height)?, scale)?;
        self.load(&ImageIconRequest { width: dims.width(), height: dims.height(), force_size: true, ..request.clone() })
    }

    fn available_icon_sizes(&self, _name: &str) -> Result<Vec<i32>, ImageError> { Ok(Vec::new()) }

    fn load_icon_names(&self, request: &IconNameRequest<'_>) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if request.logical_size == 0 || request.scale == 0 {
            return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source"));
        }
        let side = request.logical_size.checked_mul(request.scale)
            .ok_or_else(|| img_err(ErrorKind::Overflow, "image: size overflow"))?;
        for name in request.names {
            validate_image_icon_name(name)?;
            let load = ImageIconRequest {
                icon: ImageIcon::Name(Arc::from(*name)),
                semantic_size: request.semantic_size,
                width: side,
                height: side,
                use_fallback: false,
                force_size: true,
                symbolic: None,
            };
            if let Some(pixels) = self.load(&load)? { return Ok(Some(pixels)); }
        }
        Ok(None)
    }
}

#[derive(Clone, Debug)]
pub struct ImageAnimationFrame { pub pixels: Arc<ImagePixels>, pub duration_ns: u64 }

#[derive(Debug)]
pub struct ImageAnimation { frames: Vec<ImageAnimationFrame>, duration_ns: u64, repeat: bool }

impl ImageAnimation {
    pub fn new(frames: Vec<ImageAnimationFrame>, repeat: bool) -> Result<Self, ImageError> {
        let dims = frames.first().map(|f| f.pixels.dimensions());
        let mut duration_ns = 0u64;
        for frame in &frames {
            if frame.duration_ns == 0 || Some(frame.pixels.dimensions()) != dims {
                return Err(img_err(ErrorKind::Io, "image: invalid animation"));
            }
            duration_ns = duration_ns.checked_add(frame.duration_ns)
                .ok_or_else(|| img_err(ErrorKind::Io, "image: invalid animation"))?;
        }
        Ok(Self { frames, duration_ns, repeat })
    }

    pub fn frames(&self) -> &[ImageAnimationFrame] { &self.frames }
    pub fn duration_ns(&self) -> u64 { self.duration_ns }
    pub fn repeats(&self) -> bool { self.repeat }

    pub fn frame_at(&self, elapsed_ns: u64) -> Option<&ImageAnimationFrame> {
        let last = self.frames.last()?;
        let elapsed = if self.repeat { elapsed_ns % self.duration_ns } else { elapsed_ns.min(self.duration_ns - 1) };
        let mut end = 0u64;
        for frame in &self.frames {
            end += frame.duration_ns;
            if elapsed < end { return Some(frame); }
        }
        Some(last)
    }
}

crate::define_property_enum! {
    pub enum ImageProperty {
        File => "file",
        Surface => "surface",
        Resource => "resource",
        Pixels => "pixbuf",
        Animation => "pixbuf-animation",
        IconName => "icon-name",
        Gicon => "gicon",
        IconSize => "icon-size",
        PixelSize => "pixel-size",
        StorageType => "storage-type",
        UseFallback => "use-fallback",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageSnapshot {
    pub storage: ImageStorage,
    pub origin: Option<ImageOrigin>,
    pub pixel_size: i32,
    pub icon_size: IconSize,
    pub pending_icon_dimensions: Option<PixelDimensions>,
    pub logical_dimensions: Option<PixelDimensions>,
    pub use_fallback: bool,
    pub horizontal_alignment: ImageAlign,
    pub vertical_alignment: ImageAlign,
    pub horizontal_padding: u32,
    pub vertical_padding: u32,
}

impl ImageSnapshot {
    pub fn from_pixels(pixels: Arc<ImagePixels>) -> Self {
        Self::from_storage(ImageStorage::Pixels(pixels), Some(ImageOrigin::Pixels))
    }

    fn from_storage(storage: ImageStorage, origin: Option<ImageOrigin>) -> Self {
        Self {
            storage,
            icon_size: if origin.is_none() { IconSize::BUTTON } else { IconSize::INVALID },
            origin,
            pixel_size: IMAGE_DEFAULT_PIXEL_SIZE,
            pending_icon_dimensions: None,
            logical_dimensions: None,
            use_fallback: false,
            horizontal_alignment: ImageAlign::Center,
            vertical_alignment: ImageAlign::Center,
            horizontal_padding: 0,
            vertical_padding: 0,
        }
    }

    pub fn storage_type(&self) -> ImageStorageType {
        match &self.origin {
            Some(ImageOrigin::Icon(ImageIcon::Name(_))) => ImageStorageType::IconName,
            Some(ImageOrigin::Icon(ImageIcon::Gicon(_))) => ImageStorageType::Gicon,
            Some(ImageOrigin::Animation) => ImageStorageType::Animation,
            Some(ImageOrigin::Surface) => ImageStorageType::Surface,
            _ => self.storage.storage_type(),
        }
    }

    fn hidden(&self) -> bool {
        self.pixel_size == 0 && matches!(self.origin, Some(ImageOrigin::Icon(_)))
    }

    pub fn measure(&self) -> Result<BoxMeasurement, ImageError> {
        let dims = if self.hidden() {
            None
        } else {
            self.logical_dimensions
                .or_else(|| self.storage.pixels().map(|p| p.dimensions()))
                .or_else(|| matches!(self.origin, Some(ImageOrigin::Icon(_))).then_some(self.pending_icon_dimensions).flatten())
        };
        let w = image_request(dims.map_or(0, PixelDimensions::width), self.horizontal_padding)?;
        let h = image_request(dims.map_or(0, PixelDimensions::height), self.vertical_padding)?;
        Ok(BoxMeasurement { horizontal: RequestedSize::new(w, w)?, vertical: RequestedSize::new(h, h)? })
    }

    pub fn geometry(&self, bounds: PixelRect, clip: PixelRect) -> Result<ImageGeometry, ImageError> {
        let Some(pixels) = self.storage.pixels().filter(|_| !self.hidden()) else {
            return Ok(ImageGeometry { image: None, painted: None });
        };
        let dims = self.logical_dimensions.unwrap_or_else(|| pixels.dimensions());
        let x = image_position(bounds.x(), bounds.width(), dims.width(), self.horizontal_padding, self.horizontal_alignment)?;
        let y = image_position(bounds.y(), bounds.height(), dims.height(), self.vertical_padding, self.vertical_alignment)?;
        let image = PixelRect::new(x, y, dims.width(), dims.height())?;
        let painted = image.intersection(bounds).and_then(|r| r.intersection(clip));
        Ok(ImageGeometry { image: Some(image), painted })
    }

    pub fn paint(&self, target: &mut CpuSurface, bounds: PixelRect, clip: PixelRect, target_profile: RgbProfile) -> Result<ImageGeometry, ImageError> {
        let mut geometry = self.geometry(bounds, clip)?;
        if let (Some(image), Some(painted)) = (geometry.image, geometry.painted) {
            geometry.painted = self.paint_region(target, image, painted, target_profile, 1.0)?;
        }
        Ok(geometry)
    }

    pub(crate) fn paint_region(
        &self,
        target: &mut CpuSurface,
        image: PixelRect,
        clip: PixelRect,
        target_profile: RgbProfile,
        opacity: f64,
    ) -> Result<Option<PixelRect>, ImageError> {
        let Some(painted) = image.intersection(clip).and_then(|r| r.intersection(target.dimensions().bounds())) else {
            return Ok(None);
        };
        let Some(pixels) = self.storage.pixels() else { return Ok(None); };
        let pixels = scale_icon_pixels(pixels.clone(), image.width(), image.height())?;
        let direct = opacity == 1.0 && pixels.profile() == target_profile;
        if painted == image && direct && RgbaPixel::all_opaque(pixels.surface().pixels()) {
            target.copy_rect_from(pixels.surface(), (0, 0), painted);
            return Ok(Some(painted));
        }
        let surface = pixels.surface();
        let (stride, width) = (surface.dimensions().width() as usize, painted.width() as usize);
        for y in painted.y()..painted.bottom() {
            let first = (y - image.y()) as usize * stride + (painted.x() - image.x()) as usize;
            let row = surface.pixels().get(first..first + width).ok_or_else(bounds_err)?;
            let out_row = target.row_mut(painted.x() as u32, y as u32, width).ok_or_else(bounds_err)?;
            // Rounded thumbnails still have fully opaque interior rows.
            if direct && RgbaPixel::all_opaque(row) {
                out_row.copy_from_slice(row);
                continue;
            }
            for (dst, &pixel) in out_row.iter_mut().zip(row) {
                if pixel.alpha == 0 { continue; }
                if direct && pixel.alpha == u8::MAX { *dst = pixel; continue; }
                let (mut src, mut profile) = (pixel, pixels.profile());
                if opacity != 1.0 {
                    src = ProfiledColor::from_pixel(src, profile).convert(target_profile).color.to_pixel();
                    src.alpha = (f64::from(src.alpha) * opacity).round() as u8;
                    profile = target_profile;
                }
                *dst = if (src.alpha == u8::MAX || dst.alpha == 0) && profile == target_profile {
                    src
                } else {
                    ProfiledColor::from_pixel(src, profile)
                        .source_over(ProfiledColor::from_pixel(*dst, target_profile), target_profile)
                        .color
                        .to_pixel()
                };
            }
        }
        Ok(Some(painted))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageGeometry {
    pub image: Option<PixelRect>,
    pub painted: Option<PixelRect>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ImageChangeKind {
    Content(&'static [ImageProperty]),
    Layout,
    Capture,
    AnimationFrame,
}

pub trait ImageResourceProvider {
    fn open(&self, resource: &str) -> io::Result<Box<dyn Read>>;

    fn enumerate_children(&self, _path: &str) -> io::Result<Vec<String>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[derive(Clone)]
pub struct ImageResourceNamespace(Rc<(OwnerId, Arc<()>, Rc<dyn ImageResourceProvider>)>);

impl ImageResourceNamespace {
    pub fn new(provider: Rc<dyn ImageResourceProvider>) -> Self {
        Self(Rc::new((OwnerId::new(), Arc::new(()), provider)))
    }

    pub fn provider(&self) -> &dyn ImageResourceProvider { self.0.2.as_ref() }
}

impl ImageResourceProvider for ImageResourceNamespace {
    fn open(&self, resource: &str) -> io::Result<Box<dyn Read>> { self.provider().open(resource) }
    fn enumerate_children(&self, path: &str) -> io::Result<Vec<String>> { self.provider().enumerate_children(path) }
}

#[derive(Clone)]
pub(crate) struct ImageSourceCache(Arc<Mutex<Vec<ImageSourceCacheEntry>>>);

impl fmt::Debug for ImageSourceCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("ImageSourceCache(..)") }
}

struct ImageSourceCacheEntry {
    source: ImageSourceId,
    namespace: Option<OwnerId>,
    lifetime: Option<SyncWeak<()>>,
    options: PngDecodeOptions,
    state: ImageSourceCacheValue,
}

enum ImageSourceCacheValue {
    Loading(OwnerId),
    Ready(Option<Arc<ImagePixels>>),
}

pub(crate) enum ImageCacheAdmission {
    Ready(Option<Arc<ImagePixels>>),
    Load(ImageCacheLease),
}

pub(crate) struct ImageCacheLease {
    cache: ImageSourceCache,
    token: OwnerId,
}

impl ImageSourceCache {
    pub fn new() -> Self { Self(Arc::new(Mutex::new(Vec::new()))) }

    pub(crate) fn begin(
        &self,
        source: ImageSourceId,
        namespace: Option<&ImageResourceNamespace>,
        options: PngDecodeOptions,
    ) -> Result<ImageCacheAdmission, ImageError> {
        let mut entries = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.retain(|e| e.lifetime.as_ref().is_none_or(|w| w.strong_count() > 0));
        let identity = namespace.map(|ns| ns.0.0);
        if let Some(entry) = entries.iter().find(|e| e.source == source && e.namespace == identity && e.options == options) {
            return match &entry.state {
                ImageSourceCacheValue::Ready(pixels) => Ok(ImageCacheAdmission::Ready(pixels.clone())),
                ImageSourceCacheValue::Loading(_) => Err(img_err(ErrorKind::Busy, "image: load in progress")),
            };
        }
        let token = OwnerId::new();
        entries.push(ImageSourceCacheEntry {
            source,
            namespace: identity,
            lifetime: namespace.map(|ns| Arc::downgrade(&ns.0.1)),
            options,
            state: ImageSourceCacheValue::Loading(token),
        });
        Ok(ImageCacheAdmission::Load(ImageCacheLease { cache: self.clone(), token }))
    }
}

impl ImageCacheLease {
    pub(crate) fn complete(self, pixels: Option<Arc<ImagePixels>>) {
        let mut entries = self.cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = entries.iter_mut().find(|e| matches!(e.state, ImageSourceCacheValue::Loading(t) if t == self.token)) {
            entry.state = ImageSourceCacheValue::Ready(pixels);
        }
    }
}

impl Drop for ImageCacheLease {
    fn drop(&mut self) {
        let mut entries = self.cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(index) = entries.iter().position(|e| matches!(e.state, ImageSourceCacheValue::Loading(t) if t == self.token)) {
            entries.swap_remove(index);
        }
    }
}

#[doc(hidden)]
pub struct ImageInner {
    widget: WidgetState,
    snapshot: RefCell<Rc<ImageSnapshot>>,
    thumbnail: RefCell<Option<Box<Thumbnail>>>,
    icon_provider: RefCell<Option<Rc<dyn ImageIconProvider>>>,
    icon_sizes: IconSizes,
    animation: RefCell<Option<Arc<ImageAnimation>>>,
    properties: Signal<ImageProperty>,
    animation_tick: Cell<Option<WidgetTickId>>,
    animation_start: Cell<Option<i64>>,
    animation_visibility: Cell<Option<HandlerId>>,
    animation_mapping: Cell<Option<HandlerId>>,
    dmabuf: RefCell<Option<crate::dmabuf::DmabufFrame>>,
}

#[derive(Clone)]
pub struct Image { inner: Rc<ImageInner> }

crate::impl_rc_handle!(Image => ImageInner, inner);
pub type WeakImage = crate::handle::WeakHandle<Image>;
impl Default for Image { fn default() -> Self { Self::new() } }
impl WidgetObject for Image { fn widget_state(&self) -> WidgetState { self.widget() } }

impl Image {
    pub fn new() -> Self { Self::with_content(ImageStorage::Empty, None) }

    pub fn new_from_surface(surface: CpuSurface, profile: RgbProfile) -> Self {
        Self::with_content(ImageStorage::Pixels(Arc::new(ImagePixels::new(surface, profile))), Some(ImageOrigin::Surface))
    }

    pub fn new_from_pixels(pixels: Arc<ImagePixels>) -> Self {
        Self::with_content(ImageStorage::Pixels(pixels), Some(ImageOrigin::Pixels))
    }

    pub fn new_from_pixbuf(pixels: Option<Arc<ImagePixels>>) -> Self {
        pixels.map_or_else(Self::new, Self::new_from_pixels)
    }

    pub fn new_from_scaled_pixels(pixels: Arc<ImagePixels>, logical: PixelDimensions) -> Result<Self, ImageError> {
        let image = Self::new_from_pixels(pixels);
        image.edit(ImageChangeKind::Capture, None, None, |s| s.logical_dimensions = Some(logical))?;
        Ok(image)
    }

    pub(crate) fn new_from_named_resource(name: &str, size: IconSize, pixels: Option<Arc<ImagePixels>>) -> Result<Self, ImageError> {
        validate_image_icon_name(name)?;
        if size.0 < 0 { return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source")); }
        let image = Self::with_content(
            pixels.map_or(ImageStorage::Empty, ImageStorage::Pixels),
            Some(ImageOrigin::Icon(ImageIcon::Name(Arc::from(name)))),
        );
        let dimensions = image.inner.icon_sizes.lookup(size)
            .map(|(w, h)| PixelDimensions::new(
                u32::try_from(w).map_err(|_| img_err(ErrorKind::Overflow, "image: size overflow"))?,
                u32::try_from(h).map_err(|_| img_err(ErrorKind::Overflow, "image: size overflow"))?,
            ))
            .transpose()?;
        {
            let mut snapshot = image.inner.snapshot.borrow_mut();
            let snap = Rc::make_mut(&mut *snapshot);
            snap.icon_size = size;
            snap.pending_icon_dimensions = dimensions;
        }
        Ok(image)
    }

    pub fn new_from_png(bytes: &[u8], options: PngDecodeOptions) -> Result<Self, ImageError> {
        Ok(Self::with_content(ImageStorage::Pixels(Arc::new(ImagePixels::from_png(bytes, options)?)), Some(ImageOrigin::Png)))
    }

    pub fn new_from_file(path: impl AsRef<Path>, options: PngDecodeOptions) -> Result<Self, ImageError> {
        let image = Self::new();
        image.set_from_file(Some(path.as_ref()), options)?;
        Ok(image)
    }

    pub fn new_from_resource(resource: &str, provider: &impl ImageResourceProvider, options: PngDecodeOptions) -> Result<Self, ImageError> {
        let image = Self::new();
        image.set_from_resource(Some(resource), provider, options)?;
        Ok(image)
    }

    pub fn new_from_icon_name(name: Option<&str>, size: IconSize, provider: Rc<dyn ImageIconProvider>) -> Result<Self, ImageError> {
        let image = Self::new();
        image.inner.icon_provider.replace(Some(provider));
        image.set_from_icon_name(name, size)?;
        Ok(image)
    }

    pub fn new_from_gicon(icon: Option<Arc<ImageGicon>>, size: IconSize, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<Self, ImageError> {
        let image = Self::new();
        image.inner.icon_provider.replace(provider);
        image.set_from_gicon(icon, size)?;
        Ok(image)
    }

    pub fn new_from_animation(animation: Arc<ImageAnimation>) -> Result<Self, ImageError> {
        let image = Self::new();
        image.set_from_animation(Some(animation))?;
        Ok(image)
    }

    fn with_content(storage: ImageStorage, origin: Option<ImageOrigin>) -> Self {
        let class = Rc::new(ImageWidgetClass(RefCell::new(Weak::new())));
        let image = Self {
            inner: Rc::new(ImageInner {
                widget: WidgetState::with_builtin_class(class.clone(), "GtkImage", "image"),
                snapshot: RefCell::new(Rc::new(ImageSnapshot::from_storage(storage, origin))),
                thumbnail: RefCell::new(None),
                icon_provider: RefCell::new(None),
                icon_sizes: IconSizes::new(),
                animation: RefCell::new(None),
                properties: Signal::new(),
                animation_tick: Cell::new(None),
                animation_start: Cell::new(None),
                animation_visibility: Cell::new(None),
                animation_mapping: Cell::new(None),
                dmabuf: RefCell::new(None),
            }),
        };
        *class.0.borrow_mut() = Rc::downgrade(&image.inner);
        let (w1, w2) = (image.downgrade(), image.downgrade());
        image.inner.animation_visibility.set(image.widget().connect_changed(move |change| {
            if let crate::widget::WidgetChange::Visible(c) | crate::widget::WidgetChange::ChildVisible(c) = change {
                if !c.current && let Some(img) = w1.upgrade() { img.inner.animation_start.set(None); }
            }
        }).ok());
        image.inner.animation_mapping.set(image.widget().connect_mapping_changed(move |change| {
            if !change.current && let Some(img) = w2.upgrade() { img.inner.animation_start.set(None); }
        }).ok());
        image
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakImage { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> Rc<ImageSnapshot> { self.inner.snapshot.borrow().clone() }
    pub fn storage_type(&self) -> ImageStorageType { self.snapshot().storage_type() }
    pub fn pixels(&self) -> Option<Arc<ImagePixels>> { self.snapshot().storage.pixels().cloned() }
    pub fn pixel_size(&self) -> i32 { self.snapshot().pixel_size }
    pub fn dmabuf(&self) -> Option<crate::dmabuf::DmabufFrame> { self.inner.dmabuf.borrow().clone() }
    pub fn icon_sizes(&self) -> IconSizes { self.inner.icon_sizes.clone() }
    pub fn icon_provider(&self) -> Option<Rc<dyn ImageIconProvider>> { self.inner.icon_provider.borrow().clone() }

    pub fn file(&self) -> Option<PathBuf> {
        match &self.snapshot().origin { Some(ImageOrigin::File(p)) => Some(p.clone()), _ => None }
    }

    pub fn resource(&self) -> Option<String> {
        match &self.snapshot().origin { Some(ImageOrigin::Resource(r)) => Some(r.clone()), _ => None }
    }

    pub fn get_icon_name(&self) -> (Option<Arc<str>>, IconSize) {
        let snap = self.snapshot();
        let name = match &snap.origin { Some(ImageOrigin::Icon(ImageIcon::Name(n))) => Some(n.clone()), _ => None };
        (name, snap.icon_size)
    }

    pub fn get_gicon(&self) -> (Option<Arc<ImageGicon>>, IconSize) {
        let snap = self.snapshot();
        let icon = match &snap.origin { Some(ImageOrigin::Icon(ImageIcon::Gicon(g))) => Some(g.clone()), _ => None };
        (icon, snap.icon_size)
    }

    pub fn get_pixbuf(&self) -> Option<Arc<ImagePixels>> {
        (self.storage_type() == ImageStorageType::Pixels).then(|| self.pixels()).flatten()
    }

    pub fn get_animation(&self) -> Option<Arc<ImageAnimation>> {
        (self.snapshot().origin == Some(ImageOrigin::Animation))
            .then(|| self.inner.animation.borrow().clone())
            .flatten()
    }

    pub fn clear(&self) -> Result<(), ImageError> { self.set_content(ImageStorage::Empty, None, &[]) }

    pub fn set_from_surface(&self, surface: CpuSurface, profile: RgbProfile) -> Result<(), ImageError> {
        self.set_content(ImageStorage::Pixels(Arc::new(ImagePixels::new(surface, profile))), Some(ImageOrigin::Surface), &[])
    }

    pub fn set_from_pixels(&self, pixels: Option<Arc<ImagePixels>>) -> Result<(), ImageError> {
        match pixels { Some(p) => self.set_content(ImageStorage::Pixels(p), Some(ImageOrigin::Pixels), &[]), None => self.clear() }
    }

    pub fn set_from_pixbuf(&self, pixels: Option<Arc<ImagePixels>>) -> Result<(), ImageError> {
        match pixels { Some(p) => self.set_from_pixels(Some(p)), None => self.set_content(ImageStorage::Empty, None, &[ImageProperty::Pixels]) }
    }

    pub fn set_from_dmabuf(&self, frame: Option<crate::dmabuf::DmabufFrame>) -> Result<(), ImageError> {
        if self.inner.widget.is_destroyed() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"));
        }
        let Some(frame) = frame else {
            return self.clear();
        };
        self.clear()?;
        self.inner.dmabuf.replace(Some(frame));
        self.widget().queue_resize_and_draw()
    }

    pub fn set_from_png(&self, bytes: &[u8], options: PngDecodeOptions) -> Result<(), ImageError> {
        self.set_content(ImageStorage::Pixels(Arc::new(ImagePixels::from_png(bytes, options)?)), Some(ImageOrigin::Png), &[])
    }

    pub fn set_from_file(&self, path: Option<&Path>, options: PngDecodeOptions) -> Result<(), ImageError> {
        let Some(path) = path else { return self.clear() };
        match load_image_file_pixels(path, options) {
            Ok(pixels) => self.set_content(ImageStorage::Pixels(pixels), Some(ImageOrigin::File(path.to_path_buf())), &[]),
            Err(_) => self.set_icon(ImageIcon::Name(Arc::from(crate::icon_theme::MISSING_IMAGE_ICON)), MISSING_IMAGE_SIZE),
        }
    }

    pub fn set_from_resource(&self, resource: Option<&str>, provider: &impl ImageResourceProvider, options: PngDecodeOptions) -> Result<(), ImageError> {
        let Some(resource) = resource else { return self.clear() };
        match load_image_resource_pixels(resource, provider, options) {
            Ok(pixels) => self.set_content(ImageStorage::Pixels(pixels), Some(ImageOrigin::Resource(resource.to_owned())), &[]),
            Err(_) => self.set_icon(ImageIcon::Name(Arc::from(crate::icon_theme::MISSING_IMAGE_ICON)), MISSING_IMAGE_SIZE),
        }
    }

    pub fn set_from_icon_name(&self, name: Option<&str>, size: IconSize) -> Result<(), ImageError> {
        match name {
            None => self.set_content(ImageStorage::Empty, None, &[ImageProperty::IconName, ImageProperty::IconSize]),
            Some("") => self.edit(ImageChangeKind::Content(&[ImageProperty::IconName, ImageProperty::IconSize]), None, None, |s| {
                s.storage = ImageStorage::Empty;
                s.origin = None;
                s.icon_size = size;
            }),
            Some(name) => {
                validate_image_icon_name(name)?;
                self.set_icon(ImageIcon::Name(Arc::from(name)), size)
            }
        }
    }

    pub fn set_from_gicon(&self, icon: Option<Arc<ImageGicon>>, size: IconSize) -> Result<(), ImageError> {
        let Some(icon) = icon else {
            return self.set_content(ImageStorage::Empty, None, &[ImageProperty::Gicon, ImageProperty::IconSize]);
        };
        if let ImageGicon::Themed(names) = icon.as_ref() {
            for name in names.iter() { validate_image_icon_name(name)?; }
        }
        self.set_icon(ImageIcon::Gicon(icon), size)
    }

    pub fn set_from_animation(&self, animation: Option<Arc<ImageAnimation>>) -> Result<(), ImageError> {
        let Some(animation) = animation else {
            return self.set_content(ImageStorage::Empty, None, &[ImageProperty::Animation]);
        };
        let pixels = animation.frames.first().map(|f| f.pixels.clone());
        self.edit(ImageChangeKind::Content(&[]), None, Some(animation), |s| {
            s.storage = pixels.map_or(ImageStorage::Empty, ImageStorage::Pixels);
            s.origin = Some(ImageOrigin::Animation);
            s.icon_size = IconSize::INVALID;
        })
    }

    pub fn set_pixel_size(&self, pixel_size: i32) -> Result<(), ImageError> { self.change_icon_policy(Some(pixel_size), None, None) }
    pub fn set_icon_size(&self, size: IconSize) -> Result<(), ImageError> { self.change_icon_policy(None, Some(size), None) }
    pub fn set_use_fallback(&self, value: bool) -> Result<(), ImageError> { self.change_icon_policy(None, None, Some(value)) }

    pub fn set_alignment(&self, horizontal: ImageAlign, vertical: ImageAlign) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Layout, None, None, |s| { s.horizontal_alignment = horizontal; s.vertical_alignment = vertical; })
    }

    pub fn set_padding(&self, horizontal: u32, vertical: u32) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Layout, None, None, |s| { s.horizontal_padding = horizontal; s.vertical_padding = vertical; })
    }

    pub fn set_icon_provider(&self, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ImageError> {
        self.inner.icon_provider.replace(provider);
        self.widget().queue_draw()
    }

    pub fn measure(&self) -> Result<BoxMeasurement, ImageError> { self.snapshot().measure() }

    pub fn paint(&self, target: &mut CpuSurface, bounds: PixelRect, clip: PixelRect, target_profile: RgbProfile) -> Result<ImageGeometry, ImageError> {
        self.prepare_snapshot()?.paint(target, bounds, clip, target_profile)
    }

    pub fn prepare_snapshot(&self) -> Result<Rc<ImageSnapshot>, ImageError> {
        self.prepare_snapshot_for_scale(self.widget().get_scale_factor().map_err(style_err)?, true)
    }

    pub(crate) fn prepare_snapshot_at_scale(&self, scale: ScaleFactor) -> Result<Rc<ImageSnapshot>, ImageError> {
        self.prepare_snapshot_for_scale(scale, false)
    }

    pub fn advance_animation(&self, elapsed_ns: u64) -> Result<(), ImageError> {
        let animation = self.get_animation().ok_or_else(|| img_err(ErrorKind::Io, "image: invalid animation"))?;
        let Some(frame) = animation.frame_at(elapsed_ns) else { return Ok(()) };
        let pixels = frame.pixels.clone();
        self.edit(ImageChangeKind::AnimationFrame, None, None, |s| s.storage = ImageStorage::Pixels(pixels))
    }

    pub fn paint_animation_at(
        &self,
        elapsed_ns: u64,
        target: &mut CpuSurface,
        bounds: PixelRect,
        clip: PixelRect,
        target_profile: RgbProfile,
    ) -> Result<ImageGeometry, ImageError> {
        self.advance_animation(elapsed_ns)?;
        self.paint(target, bounds, clip, target_profile)
    }

    crate::signal_methods! {
        pub connect connect_property_notify(&ImageProperty) => [inner.properties];
        pub disconnect disconnect_property_notify => [inner.properties];
    }

    fn set_content(&self, storage: ImageStorage, origin: Option<ImageOrigin>, null_props: &'static [ImageProperty]) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Content(null_props), None, None, |s| {
            s.storage = storage;
            s.origin = origin;
            s.icon_size = IconSize::INVALID;
        })
    }

    fn set_icon(&self, icon: ImageIcon, size: IconSize) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Content(&[]), None, None, |s| {
            s.storage = ImageStorage::Empty;
            s.origin = Some(ImageOrigin::Icon(icon));
            s.icon_size = size;
        })
    }

    fn change_icon_policy(&self, pixel_size: Option<i32>, size: Option<IconSize>, fallback: Option<bool>) -> Result<(), ImageError> {
        if size.is_some_and(|s| s.0 < 0) || pixel_size.is_some_and(|s| s < IMAGE_DEFAULT_PIXEL_SIZE) {
            return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source"));
        }
        self.edit(ImageChangeKind::Layout, None, None, |s| {
            let changed = pixel_size.is_some_and(|v| v != s.pixel_size)
                || size.is_some_and(|v| v != s.icon_size)
                || fallback.is_some_and(|v| v != s.use_fallback);
            if !changed { return; }
            if let Some(v) = pixel_size { s.pixel_size = v; }
            if let Some(v) = size { s.icon_size = v; }
            if let Some(v) = fallback { s.use_fallback = v; }
            if matches!(s.origin, Some(ImageOrigin::Icon(_))) {
                s.logical_dimensions = None;
                s.storage = ImageStorage::Empty;
            }
        })
    }

    fn prepare_snapshot_for_scale(&self, scale: ScaleFactor, follow_widget: bool) -> Result<Rc<ImageSnapshot>, ImageError> {
        let before = self.snapshot();
        let Some(ImageOrigin::Icon(icon)) = &before.origin else { return Ok(before); };
        if before.pixel_size == 0 { return Ok(before); }
        let provider = self.effective_icon_provider()?;
        let base_dims = self.icon_dimensions(&before)?;
        let request = ImageIconRequest {
            icon: icon.clone(),
            semantic_size: before.icon_size,
            width: base_dims.width(),
            height: base_dims.height(),
            use_fallback: before.use_fallback,
            force_size: before.pixel_size >= 0,
            symbolic: self.symbolic_colors(),
        };
        let mut base = self.load_icon_or_missing(provider.as_ref(), &request, ScaleFactor::default())?;
        if request.force_size {
            base = fit_icon_pixels(base, base_dims.width().min(base_dims.height()), false)?;
        }
        let logical = base.dimensions();
        let pixels = if scale == ScaleFactor::default() {
            base
        } else {
            let scaled_req = ImageIconRequest {
                width: logical.width(),
                height: logical.height(),
                force_size: true,
                ..request
            };
            let loaded = self.load_icon_or_missing(provider.as_ref(), &scaled_req, scale)?;
            let target = scaled_icon_dimensions(logical, scale)?;
            scale_icon_pixels(loaded, target.width(), target.height())?
        };
        if follow_widget && self.widget().get_scale_factor().map_err(style_err)? != scale {
            return Err(img_err(ErrorKind::Stale, "image: stale load"));
        }
        self.edit(ImageChangeKind::Capture, Some(&before), None, |next| {
            next.storage = ImageStorage::Pixels(pixels);
            next.logical_dimensions = Some(logical);
        })?;
        Ok(self.snapshot())
    }

    fn edit(
        &self,
        kind: ImageChangeKind,
        expected: Option<&Rc<ImageSnapshot>>,
        animation: Option<Arc<ImageAnimation>>,
        edit: impl FnOnce(&mut ImageSnapshot),
    ) -> Result<(), ImageError> {
        if self.inner.widget.is_destroyed() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"));
        }
        let before = self.snapshot();
        if expected.is_some_and(|exp| !Rc::ptr_eq(exp, &before)) {
            return Err(img_err(ErrorKind::Stale, "image: stale load"));
        }
        let is_content = matches!(kind, ImageChangeKind::Content(_));
        let mut after = (*before).clone();
        if is_content { after.logical_dimensions = None; }
        edit(&mut after);
        if is_content || after.origin != before.origin || after.pixel_size != before.pixel_size || after.icon_size != before.icon_size {
            after.pending_icon_dimensions = self.pending_icon_dimensions(&after)?;
        }
        let measured = after.measure()?;
        if !is_content && after == *before { return Ok(()); }
        let after = Rc::new(after);
        self.inner.snapshot.replace(after.clone());
        // Content setters still replace the snapshot and publish their notifications.
        // A DMA buffer lives outside the snapshot and can look like an empty image.
        let same_pixels = is_content && matches!(after.origin, None | Some(ImageOrigin::Pixels))
            && before.origin == after.origin && before.storage == after.storage
            && before.logical_dimensions == after.logical_dimensions && self.inner.dmabuf.borrow().is_none();
        if let Some(anim) = animation {
            self.inner.animation.replace(Some(anim));
        } else if is_content {
            self.inner.animation.replace(None);
            self.inner.dmabuf.replace(None);
        }
        let notifications = changed_properties(kind, &before, &after);
        // Updating pixels in a fixed-size image only needs paint.
        if !same_pixels && !matches!(kind, ImageChangeKind::Capture | ImageChangeKind::AnimationFrame)
            && (!is_content || before.measure().ok() != Some(measured)) {
            let _ = self.widget().queue_resize();
        }
        if !same_pixels && kind != ImageChangeKind::Capture {
            if is_content && let Some(cached) = self.inner.thumbnail.take() {
                self.update_thumbnail(cached, &before.storage, &after.storage);
            } else {
                let _ = self.widget().queue_draw();
            }
            if is_content { let _ = self.synchronize_animation(); }
        }
        {
            let _freeze = self.widget().freeze_notify();
            for prop in &notifications { self.widget().notify_property(prop.name()); }
        }
        for prop in notifications { self.inner.properties.emit(&prop); }
        Ok(())
    }

    fn icon_dimensions(&self, snapshot: &ImageSnapshot) -> Result<PixelDimensions, ImageError> {
        if snapshot.pixel_size >= 0 {
            let size = (snapshot.pixel_size as u32).max(1);
            return PixelDimensions::new(size, size);
        }
        let (w, h) = self.inner.icon_sizes.lookup(snapshot.icon_size)
            .ok_or_else(|| img_err(ErrorKind::InvalidArgument, "image: invalid source"))?;
        PixelDimensions::new(
            u32::try_from(w).map_err(|_| img_err(ErrorKind::Overflow, "image: size overflow"))?,
            u32::try_from(h).map_err(|_| img_err(ErrorKind::Overflow, "image: size overflow"))?,
        )
    }

    fn pending_icon_dimensions(&self, snapshot: &ImageSnapshot) -> Result<Option<PixelDimensions>, ImageError> {
        if !matches!(snapshot.origin, Some(ImageOrigin::Icon(_)))
            || (snapshot.pixel_size < 0 && self.inner.icon_sizes.lookup(snapshot.icon_size).is_none()) {
            return Ok(None);
        }
        self.icon_dimensions(snapshot).map(Some)
    }

    fn load_icon_or_missing(&self, provider: &dyn ImageIconProvider, request: &ImageIconRequest, scale: ScaleFactor) -> Result<Arc<ImagePixels>, ImageError> {
        let failed = match self.load_icon_request(provider, request, scale) {
            Ok(Some(pixels)) => return Ok(pixels),
            failed => failed,
        };
        let missing = ImageIconRequest {
            icon: ImageIcon::Name(Arc::from(crate::icon_theme::MISSING_IMAGE_ICON)),
            use_fallback: true,
            symbolic: None,
            ..request.clone()
        };
        match provider.load_for_scale(&missing, scale) {
            Ok(Some(pixels)) => Ok(pixels),
            _ => failed.and_then(|_| Err(img_err(ErrorKind::NotFound, "image: missing icon"))),
        }
    }

    fn effective_icon_provider(&self) -> Result<Rc<dyn ImageIconProvider>, ImageError> {
        if let Some(provider) = self.icon_provider() { return Ok(provider); }
        let window = self.widget().containing_window()?
            .ok_or_else(|| img_err(ErrorKind::NotFound, "image: missing icon provider"))?;
        Ok(Rc::new(window.environment().icon_theme()))
    }

    fn symbolic_colors(&self) -> Option<crate::icon_theme::IconSymbolicColors> {
        let ctx = self.widget().get_style_context().ok()?;
        let foreground = ctx.get_color(ctx.get_state()).ok()?;
        Some(crate::icon_theme::IconSymbolicColors { foreground, success: None, warning: None, error: None })
    }

    fn load_icon_request(&self, provider: &dyn ImageIconProvider, request: &ImageIconRequest, scale: ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Gicon(gicon) = &request.icon else {
            return resolve_named_icon(provider, request.clone(), scale);
        };
        // With explicit fallbacks, exhaust the theme hierarchy for each name
        // before trying the next one. A generic icon can otherwise hide an
        // installed application's own icon in an inherited theme.
        let ordered = request.use_fallback && matches!(gicon.as_ref(), ImageGicon::Themed(_));
        if !ordered && let Some(pixels) = provider.load_for_scale(request, scale)? { return Ok(Some(pixels)); }
        let pixels = match gicon.as_ref() {
            ImageGicon::Custom(_) => return Ok(None),
            ImageGicon::Themed(names) => {
                for name in names.iter() {
                    let named = ImageIconRequest { icon: ImageIcon::Name(name.clone()), use_fallback: false, ..request.clone() };
                    if let Some(pixels) = resolve_named_icon(provider, named, scale)? { return Ok(Some(pixels)); }
                }
                return Ok(None);
            }
            ImageGicon::File(path) => load_image_file_pixels(path, PngDecodeOptions::pixbuf())?,
            ImageGicon::Bytes { bytes, .. } => decode_image_bytes(bytes, PngDecodeOptions::pixbuf())?,
        };
        let dims = scaled_icon_dimensions(PixelDimensions::new(request.width, request.height)?, scale)?;
        fit_icon_pixels(pixels, dims.width().min(dims.height()), !request.force_size).map(Some)
    }

    fn synchronize_animation(&self) -> Result<(), ImageError> {
        if let Some(tick) = self.inner.animation_tick.take() { self.widget().remove_tick_callback(tick); }
        self.inner.animation_start.set(None);
        let Some(animation) = self.get_animation().filter(|a| a.frames.len() > 1) else { return Ok(()); };
        let weak = self.downgrade();
        let tick = self.widget().add_tick_callback(move |frame| {
            weak.upgrade().is_some_and(|image| image.animation_tick(&animation, frame))
        })?;
        self.inner.animation_tick.set(Some(tick));
        Ok(())
    }

    fn animation_tick(&self, animation: &Arc<ImageAnimation>, frame: &WidgetTick) -> bool {
        if !self.get_animation().is_some_and(|cur| Arc::ptr_eq(&cur, animation)) { return false; }
        if !self.widget().get_mapped() || !self.widget().is_effectively_visible() {
            self.inner.animation_start.set(None);
            return true;
        }
        let Ok(now) = frame.clock.get_frame_time() else { self.inner.animation_tick.set(None); return false; };
        let start = self.inner.animation_start.get().filter(|s| *s <= now).unwrap_or(now);
        self.inner.animation_start.set(Some(start));
        let Some(elapsed) = (now.saturating_sub(start) as u64).checked_mul(NANOSECONDS_PER_MICROSECOND) else {
            self.inner.animation_tick.set(None);
            return false;
        };
        if self.advance_animation(elapsed).is_err() { self.inner.animation_tick.set(None); return false; }
        let keep = animation.repeat || elapsed < animation.duration_ns;
        if !keep { self.inner.animation_tick.set(None); }
        keep
    }
}

fn changed_properties(kind: ImageChangeKind, before: &ImageSnapshot, after: &ImageSnapshot) -> Vec<ImageProperty> {
    use ImageProperty as P;
    let mut props = Vec::new();
    let mut push = |p: P| { if !props.contains(&p) { props.push(p); } };
    if let ImageChangeKind::Content(null_props) = kind {
        if before.storage_type() != ImageStorageType::Empty { push(P::StorageType); }
        push(P::IconSize);
        match before.storage_type() {
            ImageStorageType::Pixels => push(P::Pixels),
            ImageStorageType::Animation => push(P::Animation),
            ImageStorageType::IconName => push(P::IconName),
            ImageStorageType::Gicon => push(P::Gicon),
            ImageStorageType::Surface | ImageStorageType::Empty => {}
        }
        match &before.origin {
            Some(ImageOrigin::File(_)) => push(P::File),
            Some(ImageOrigin::Resource(_)) => push(P::Resource),
            _ => {}
        }
        let setter: &[P] = match &after.origin {
            Some(ImageOrigin::Icon(ImageIcon::Name(_))) => &[P::IconName, P::IconSize],
            Some(ImageOrigin::Icon(ImageIcon::Gicon(_))) => &[P::Gicon, P::IconSize],
            Some(ImageOrigin::Animation) => &[P::Animation],
            Some(ImageOrigin::Surface) => &[P::Surface],
            Some(_) => &[P::Pixels],
            None => null_props,
        };
        for &p in setter { push(p); }
    } else {
        if before.icon_size != after.icon_size { push(P::IconSize); }
        if before.pixel_size != after.pixel_size { push(P::PixelSize); }
        if before.use_fallback != after.use_fallback { push(P::UseFallback); }
    }
    props
}

fn resolve_named_icon(provider: &dyn ImageIconProvider, mut request: ImageIconRequest, scale: ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
    loop {
        if let Some(pixels) = provider.load_for_scale(&request, scale)? { return Ok(Some(pixels)); }
        let shorter = match &request.icon {
            ImageIcon::Name(name) if request.use_fallback => name.rfind('-').filter(|i| *i > 0).map(|i| Arc::from(&name[..i])),
            _ => None,
        };
        let Some(shorter) = shorter else { return Ok(None) };
        request.icon = ImageIcon::Name(shorter);
    }
}

fn style_err(error: impl Into<ToolkitError>) -> ImageError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::Style, format!("image: style: {:?}", Box::new(error.into())))
}

fn validate_image_icon_name(name: &str) -> Result<(), ImageError> {
    if name.is_empty() || name.contains('\0') { Err(img_err(ErrorKind::InvalidArgument, "image: invalid source")) } else { Ok(()) }
}

pub(crate) fn scaled_icon_dimensions(logical: PixelDimensions, scale: ScaleFactor) -> Result<PixelDimensions, ImageError> {
    let physical = scale.damage_rect(logical.bounds()).map_err(|_| img_err(ErrorKind::Overflow, "image: size overflow"))?;
    PixelDimensions::new(physical.width(), physical.height())
}

pub(crate) fn fit_icon_pixels(pixels: Arc<ImagePixels>, side: u32, cap: bool) -> Result<Arc<ImagePixels>, ImageError> {
    let dims = pixels.dimensions();
    let longest = dims.width().max(dims.height());
    if longest == side || (cap && longest < side) { return Ok(pixels); }
    let [w, h] = [dims.width(), dims.height()].map(|v| (u64::from(v) * u64::from(side) / u64::from(longest)).max(1) as u32);
    scale_icon_pixels(pixels, w, h)
}

pub(crate) fn scale_icon_pixels(pixels: Arc<ImagePixels>, width: u32, height: u32) -> Result<Arc<ImagePixels>, ImageError> {
    let dims = PixelDimensions::new(width, height)?;
    let src = pixels.dimensions();
    if src == dims { return Ok(pixels); }
    let fit = (f64::from(width) / f64::from(src.width())).min(f64::from(height) / f64::from(src.height()));
    let fitted = [src.width(), src.height()].map(|s| ((f64::from(s) * fit).round() as u32).max(1));
    if width.abs_diff(fitted[0]) <= 1 && height.abs_diff(fitted[1]) <= 1 {
        return resample_icon_pixels(&pixels, dims);
    }
    let scaled = resample_icon_pixels(&pixels, PixelDimensions::new(fitted[0], fitted[1])?)?;
    let mut surface = CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?;
    let at = PixelRect::new(i64::from((width - fitted[0]) / 2), i64::from((height - fitted[1]) / 2), fitted[0], fitted[1])?;
    surface.copy_rect_from(scaled.surface(), (0, 0), at);
    Ok(Arc::new(ImagePixels::new(surface, scaled.profile())))
}

fn axis_taps(src: u32, dst: u32, out: u32, mut f: impl FnMut(u32, f64)) {
    if dst == src {
        f(out, 1.0);
    } else if dst > src {
        let pos = ((f64::from(out) + 0.5) * f64::from(src) / f64::from(dst) - 0.5).clamp(0.0, f64::from(src - 1));
        let lo = pos.floor() as u32;
        let frac = pos - f64::from(lo);
        f(lo, 1.0 - frac);
        if frac > 0.0 { f((lo + 1).min(src - 1), frac); }
    } else {
        let scale = f64::from(src) / f64::from(dst);
        let (start, end) = (f64::from(out) * scale, (f64::from(out + 1) * scale).min(f64::from(src)));
        let inv = 1.0 / (end - start);
        for i in (start.floor() as u32)..(end.ceil() as u32).min(src) {
            let cov = (f64::from(i + 1).min(end) - f64::from(i).max(start)).max(0.0);
            if cov > 0.0 { f(i, cov * inv); }
        }
    }
}

fn resample_icon_pixels(pixels: &ImagePixels, dims: PixelDimensions) -> Result<Arc<ImagePixels>, ImageError> {
    let src = pixels.surface();
    let (sw, sh) = (src.dimensions().width(), src.dimensions().height());
    let (dw, dh) = (dims.width(), dims.height());
    let rgba = pixels.channels() == ImagePixelChannels::Rgba;
    let src_px = src.pixels();
    let mut tmp = vec![[0.0_f64; 4]; (dw as usize) * (sh as usize)];
    for sy in 0..sh {
        let srow = &src_px[(sy as usize) * (sw as usize)..((sy + 1) as usize) * (sw as usize)];
        let drow = &mut tmp[(sy as usize) * (dw as usize)..((sy + 1) as usize) * (dw as usize)];
        for (dx, slot) in drow.iter_mut().enumerate() {
            axis_taps(sw, dw, dx as u32, |sx, w| {
                let p = srow[sx as usize];
                let wa = w * if rgba { f64::from(p.alpha) } else { 255.0 };
                slot[0] += f64::from(p.red) * wa;
                slot[1] += f64::from(p.green) * wa;
                slot[2] += f64::from(p.blue) * wa;
                slot[3] += wa;
            });
        }
    }
    let mut out = Vec::with_capacity((dw as usize) * (dh as usize));
    for dy in 0..dh {
        for dx in 0..dw {
            let mut acc = [0.0_f64; 4];
            axis_taps(sh, dh, dy, |sy, w| {
                let s = tmp[(sy as usize) * (dw as usize) + (dx as usize)];
                for i in 0..4 { acc[i] += s[i] * w; }
            });
            let [r, g, b] = if acc[3] > 0.0 {
                let inv = 1.0 / acc[3];
                [acc[0], acc[1], acc[2]].map(|v| (v * inv).round().clamp(0.0, 255.0) as u8)
            } else {
                [0, 0, 0]
            };
            let a = if rgba { acc[3].round().clamp(0.0, 255.0) as u8 } else { u8::MAX };
            out.push(RgbaPixel::new(r, g, b, a));
        }
    }
    let surface = CpuSurface::from_pixels(dims, out)?;
    Ok(Arc::new(ImagePixels { surface, profile: pixels.profile(), channels: pixels.channels() }))
}

fn decode_pixels(bytes: &[u8], options: PngDecodeOptions) -> Result<ImagePixels, ImageError> {
    if bytes.starts_with(&PNG_SIGNATURE_BYTES) {
        ImagePixels::from_png(bytes, options)
    } else if crate::jpeg::is_jpeg(bytes) {
        crate::jpeg::decode_jpeg(bytes, options.max_decoded_bytes)
    } else if crate::svg::is_svg(bytes) {
        let doc = crate::svg::SvgDocument::parse(bytes)?;
        let (w, h) = doc.intrinsic_size();
        doc.render(((w + 0.5).floor() as u32).max(1), ((h + 0.5).floor() as u32).max(1), None)
    } else {
        Err(img_err(ErrorKind::Unsupported, "image: unknown format"))
    }
}

pub fn decode_image_bytes(bytes: &[u8], options: PngDecodeOptions) -> Result<Arc<ImagePixels>, ImageError> {
    decode_pixels(bytes, options).map(Arc::new)
}

pub fn load_image_file_pixels(path: &Path, options: PngDecodeOptions) -> Result<Arc<ImagePixels>, ImageError> {
    let bytes = read_image_bytes(File::open(path)?, options)?;
    decode_image_bytes(&bytes, options)
}

pub fn load_image_resource_pixels(
    resource: &str,
    provider: &(impl ImageResourceProvider + ?Sized),
    options: PngDecodeOptions,
) -> Result<Arc<ImagePixels>, ImageError> {
    if !resource.starts_with('/') || resource.contains('\0') {
        return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source"));
    }
    let bytes = read_image_bytes(provider.open(resource)?, options)?;
    decode_image_bytes(&bytes, options)
}

fn image_request(pixels: u32, padding: u32) -> Result<u32, ImageError> {
    padding.checked_mul(2).and_then(|p| p.checked_add(pixels)).filter(|r| *r <= MAX_PIXEL_COUNT)
        .ok_or_else(|| img_err(ErrorKind::Overflow, "image: size overflow"))
}

fn image_position(origin: i64, allocation: u32, pixels: u32, padding: u32, alignment: ImageAlign) -> Result<i64, ImageError> {
    let spare = i64::from(allocation) - i64::from(padding) * 2 - i64::from(pixels);
    let offset = match alignment {
        ImageAlign::Start => 0,
        ImageAlign::Center => spare.div_euclid(2),
        ImageAlign::End => spare,
        ImageAlign::Fractional(f) => (spare as f64 * f64::from(f)).floor() as i64,
    };
    origin.checked_add(i64::from(padding)).and_then(|p| p.checked_add(offset))
        .ok_or_else(|| img_err(ErrorKind::Overflow, "image: size overflow"))
}

fn read_image_bytes(reader: impl Read, options: PngDecodeOptions) -> Result<Vec<u8>, ImageError> {
    let mut bytes = Vec::new();
    reader.take((options.max_bytes as u64).saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() > options.max_bytes { return Err(img_err(ErrorKind::Overflow, "image: byte limit")); }
    Ok(bytes)
}

// Trim unchanged rows and columns. Stop checking the sides once the
// difference spans the width, as it typically does for unrelated photos.
fn changed_pixels(old: &CpuSurface, new: &CpuSurface) -> Option<crate::geometry::GdkRectangle> {
    let width = old.dimensions().width() as usize;
    let mut rows = old.pixels().chunks_exact(width).zip(new.pixels().chunks_exact(width)).enumerate();
    let (top, first) = rows.find(|(_, (a, b))| a != b)?;
    let (bottom, last) = rows.rfind(|(_, (a, b))| a != b).unwrap_or((top, first));
    let (mut left, mut right) = (width, 0);
    for (a, b) in [first, last].into_iter().chain(rows.map(|(_, row)| row)) {
        if let Some(x) = a[..left].iter().zip(b).position(|(p, q)| p != q) { left = x; }
        if let Some(x) = a[right..].iter().zip(&b[right..]).rposition(|(p, q)| p != q) { right += x + 1; }
        if left == 0 && right == width { break; }
    }
    Some(crate::geometry::GdkRectangle {
        x: left as i32, y: top as i32, width: (right - left) as i32, height: (bottom - top + 1) as i32,
    })
}

// Keep only the current thumbnail. Window exposures should not resample the source.
struct Thumbnail {
    source: SyncWeak<ImagePixels>,
    pixels: Arc<ImagePixels>,
    radius: f64,
}

impl Thumbnail {
    fn render(source: &Arc<ImagePixels>, w: u32, h: u32, radius: f64) -> Result<Self, ImageError> {
        let scaled = scale_icon_pixels(source.clone(), w, h)?;
        let pixels = if radius > 0.0 {
            let profile = scaled.profile();
            let mut surface = scaled.into_surface();
            crate::gdk_window::clip_rounded_pixels(surface.pixels_mut(), w as usize, 0, 0, w as i32, h as i32, [radius; 4]);
            Arc::new(ImagePixels::new(surface, profile))
        } else {
            scaled
        };
        Ok(Self { source: Arc::downgrade(source), pixels, radius })
    }
}

struct ImageWidgetClass(RefCell<Weak<ImageInner>>);

impl ImageWidgetClass {
    fn image(&self) -> Option<Image> { self.0.borrow().upgrade().map(|inner| Image { inner }) }
}

impl Image {
    fn update_thumbnail(&self, mut cached: Box<Thumbnail>, before: &ImageStorage, after: &ImageStorage) {
        let widget = self.widget();
        // Only native-size thumbnails map source pixels directly to damage.
        // Drop the cache on clear, even when the empty image never draws again.
        if let (Some(old), Some(new)) = (before.pixels(), after.pixels())
            && cached.source.as_ptr() == Arc::as_ptr(old)
            && cached.pixels.dimensions() == old.dimensions()
            && new.dimensions() == old.dimensions() && new.profile() == old.profile()
            // Bound comparisons for distinct buffers to small, unscaled previews.
            && new.surface().pixels().len() <= 256 * 256
            && widget.allocated_width() == new.dimensions().width() as i32
            && widget.allocated_height() == new.dimensions().height() as i32
        {
            if let Some(r) = changed_pixels(old.surface(), new.surface()) {
                let _ = widget.queue_draw_area(r.x, r.y, r.width, r.height);
            } else {
                cached.source = Arc::downgrade(new);
                self.inner.thumbnail.replace(Some(cached));
            }
        } else {
            let _ = widget.queue_draw();
        }
    }

    fn draw_thumbnail(&self, draw: &WidgetDraw, bounds: PixelRect, source: &Arc<ImagePixels>) -> Result<(), ImageError> {
        let scale = draw.context.device_scale();
        let physical = scale.snap_rect(bounds)?;
        let (w, h) = (physical.width(), physical.height());
        if w == 0 || h == 0 { return Ok(()); }
        let style = draw.widget.get_style_context()?.capture()?.computed();
        let logical = style.border_radii.top_left.x.resolve(f64::from(bounds.width()));
        let radius = crate::effects::current_effect_settings().effective_corners().resolve_logical_radius(logical as f32);
        let radius = (f64::from(radius) * f64::from(scale.numerator()) / f64::from(scale.denominator())).min(f64::from(w.min(h) / 2));
        let mut cache = self.inner.thumbnail.borrow_mut();
        if cache.as_ref().is_none_or(|t| t.source.as_ptr() != Arc::as_ptr(source)
            || t.radius != radius || t.pixels.dimensions().width() != w || t.pixels.dimensions().height() != h) {
            *cache = Some(Box::new(Thumbnail::render(source, w, h, radius)?));
        }
        if let Some(t) = cache.as_ref() {
            let mut frame = ImageSnapshot::from_pixels(t.pixels.clone());
            frame.logical_dimensions = Some(PixelDimensions::new(bounds.width(), bounds.height())?);
            draw.context.paint_image(&frame, bounds)?;
        }
        Ok(())
    }
}

impl WidgetClass for ImageWidgetClass {
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, _: i32) -> WidgetAxisSize {
        let horizontal = axis == WidgetLayoutAxis::Horizontal;
        let Some(image) = self.image() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        if let Some(frame) = image.dmabuf() {
            let (crop, snap) = (frame.effective_crop(), image.snapshot());
            let extent = if horizontal {
                crop.width().saturating_add(snap.horizontal_padding.saturating_mul(2))
            } else {
                crop.height().saturating_add(snap.vertical_padding.saturating_mul(2))
            } as i32;
            return WidgetAxisSize { minimum: extent, natural: extent };
        }
        let size = image.measure().ok().map(|s| if horizontal { s.horizontal } else { s.vertical });
        WidgetAxisSize { minimum: size.map_or(0, |a| a.minimum() as i32), natural: size.map_or(0, |a| a.natural() as i32) }
    }

    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(image) = self.image() else { return Ok(false) };
        let alloc = draw.widget.allocation();
        if alloc.width <= 0 || alloc.height <= 0 { return Ok(false); }
        let Ok(bounds) = PixelRect::new(i64::from(alloc.x), i64::from(alloc.y), alloc.width as u32, alloc.height as u32) else { return Ok(false) };
        if let Some(frame) = image.dmabuf() {
            if let Some((dst, vis)) = crate::dmabuf::compute_content_fit(crate::dmabuf::DmabufContentFit::Contain, frame.effective_crop(), bounds) {
                let _ = draw.context.paint_dmabuf(&frame.with_crop(Some(vis)), dst, true);
            }
        } else if let Ok(snapshot) = image.prepare_snapshot() {
            if let Some(pixels) = snapshot.storage.pixels()
                && draw.widget.get_style_context().is_ok_and(|s| s.has_class("thumbnail")) {
                let _ = image.draw_thumbnail(draw, bounds, pixels);
            } else {
                image.inner.thumbnail.take();
                let _ = draw.context.paint_image(&snapshot, bounds);
            }
        }
        Ok(false)
    }

    fn destroy(&self, widget: &WidgetState) {
        if let Some(tick) = self.image().and_then(|img| img.inner.animation_tick.take()) {
            widget.remove_tick_callback(tick);
        }
    }
}

impl Drop for ImageInner {
    fn drop(&mut self) {
        if let Some(h) = self.animation_visibility.take() { self.widget.disconnect_changed(h); }
        if let Some(h) = self.animation_mapping.take() { self.widget.disconnect_mapping_changed(h); }
        if let Some(tick) = self.animation_tick.take() { self.widget.remove_tick_callback(tick); }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageFormat { Png, Jpeg, Gif, Xpm, Svg, Bmp, Tiff, Ico }

impl ImageFormat {
    pub fn supported() -> &'static [Self] {
        &[Self::Png, Self::Jpeg, Self::Gif, Self::Xpm, Self::Svg, Self::Bmp, Self::Tiff, Self::Ico]
    }

    pub fn name(self) -> &'static str {
        match self { Self::Png => "png", Self::Jpeg => "jpeg", Self::Gif => "gif", Self::Xpm => "xpm", Self::Svg => "svg", Self::Bmp => "bmp", Self::Tiff => "tiff", Self::Ico => "ico" }
    }

    pub fn mime_types(self) -> &'static [&'static str] {
        match self {
            Self::Png => &["image/png"],
            Self::Jpeg => &["image/jpeg"],
            Self::Gif => &["image/gif"],
            Self::Xpm => &["image/x-xpixmap"],
            Self::Svg => &["image/svg+xml", "image/svg", "image/svg-xml"],
            Self::Bmp => &["image/bmp", "image/x-bmp", "image/x-MS-bmp"],
            Self::Tiff => &["image/tiff"],
            Self::Ico => &["image/x-icon", "image/x-ico", "image/x-win-bitmap", "image/vnd.microsoft.icon", "application/ico", "image/ico", "image/icon", "text/ico"],
        }
    }

    pub fn is_writable(self) -> bool { matches!(self, Self::Png | Self::Jpeg) }
    pub fn is_loadable(self) -> bool { matches!(self, Self::Png | Self::Jpeg | Self::Svg) }

    pub fn decode(self, bytes: &[u8], options: PngDecodeOptions) -> Result<ImagePixels, ImageError> {
        let matched = match self {
            Self::Png => return ImagePixels::from_png(bytes, options),
            Self::Jpeg => crate::jpeg::is_jpeg(bytes),
            Self::Svg => crate::svg::is_svg(bytes),
            _ => false,
        };
        if !matched { return Err(img_err(ErrorKind::NotFound, "image: unknown format")); }
        decode_pixels(bytes, options)
    }

    pub fn encode(self, pixels: &ImagePixels) -> Result<Vec<u8>, ToolkitError> {
        let dims = pixels.dimensions();
        match self {
            Self::Png => crate::png::encode_png_rgba(dims, pixels.surface().pixels(), pixels.profile(), crate::png::PngEncodeOptions::default())
                .map(crate::png::EncodedPng::into_bytes)
                .map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("image format save: png: {e:?}"))),
            Self::Jpeg => {
                let srgb: Vec<RgbaPixel> = if pixels.profile() == RgbProfile::Srgb {
                    pixels.surface().pixels().to_vec()
                } else {
                    pixels.surface().pixels().iter().map(|&p| ProfiledColor::from_pixel(p, pixels.profile()).convert(RgbProfile::Srgb).color.to_pixel()).collect()
                };
                crate::jpeg::encode_jpeg(dims, &srgb, crate::jpeg::JPEG_DEFAULT_QUALITY)
                    .map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("image format save: jpeg: {e:?}")))
            }
            _ => Err(img_err(ErrorKind::InvalidArgument, "image format save: not writable")),
        }
    }
}
