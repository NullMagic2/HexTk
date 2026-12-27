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
use crate::widget_object::WidgetObject;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, MutexGuard, Weak as SyncWeak};

pub const IMAGE_DEFAULT_PIXEL_SIZE: i32 = -1;
pub const MAX_IMAGE_DECODE_BYTES: usize = crate::png::MAX_PNG_BYTES;
const IMAGE_PADDING_EDGES: u32 = 2;
const NANOSECONDS_PER_MICROSECOND: u64 = 1000;
const PNG_SIGNATURE_BYTES: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const SVG_PIXEL_ROUNDING: f64 = 0.5;
const MISSING_IMAGE_SIZE: IconSize = IconSize::BUTTON;

pub type ImageError = ToolkitError;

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
            for y in 0..surface.dimensions().height() {
                for x in 0..surface.dimensions().width() {
                    let mut p = surface.pixel(x, y).ok_or_else(bounds_err)?;
                    p.alpha = u8::MAX;
                    surface.set_pixel(x, y, p)?;
                }
            }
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
        let axis = |pos: f64, extent: u32| {
            let c = (pos - 0.5).clamp(0.0, f64::from(extent - 1));
            let lo = c.floor() as u32;
            (lo, (lo + 1).min(extent - 1), c - f64::from(lo))
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (axis(x, dims.width()), axis(y, dims.height()));
        let mut sample = ImageLinearSample { premultiplied: [0.0; 3], alpha: 0.0 };
        for (px, py, weight) in [(x0, y0, (1.0 - fx) * (1.0 - fy)), (x1, y0, fx * (1.0 - fy)), (x0, y1, (1.0 - fx) * fy), (x1, y1, fx * fy)] {
            if weight == 0.0 { continue; }
            let pixel = self.surface.pixel(px, py).ok_or_else(bounds_err)?;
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageSourceId(OwnerId);
impl ImageSourceId { pub fn new() -> Self { Self(OwnerId::new()) } }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImageOrigin { Pixels, Surface, Png, File(PathBuf), Resource(String), Icon(ImageIcon), Animation }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ImageAlign { Start, #[default] Center, End, Fractional(ImageAlignment) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageAlignment(u32);

impl ImageAlignment {
    pub fn new(value: f32) -> Result<Self, ImageError> {
        if !value.is_finite() { return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source")); }
        Ok(Self(value.clamp(0.0, 1.0).to_bits()))
    }
    pub fn value(self) -> f32 { f32::from_bits(self.0) }
}

impl ImageAlign {
    pub fn from_fraction(value: f32) -> Result<Self, ImageError> {
        let fraction = ImageAlignment::new(value)?;
        Ok(match fraction.value() {
            v if v == 0.0 => Self::Start,
            v if v == 0.5 => Self::Center,
            v if v == 1.0 => Self::End,
            _ => Self::Fractional(fraction),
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

#[derive(Clone, Debug)]
pub struct ImageIconRequest {
    pub icon: ImageIcon,
    pub semantic_size: IconSize,
    pub width: u32,
    pub height: u32,
    pub use_fallback: bool,
    pub force_size: bool,
    pub symbolic: Option<crate::icon_theme::IconSymbolicColors>,
}

pub trait ImageIconProvider {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError>;

    fn load_for_scale(
        &self,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if scale == ScaleFactor::default() {
            return self.load(request);
        }
        let dims = scaled_icon_dimensions(PixelDimensions::new(request.width, request.height)?, scale)?;
        self.load(&ImageIconRequest {
            width: dims.width(),
            height: dims.height(),
            force_size: true,
            ..request.clone()
        })
    }

    fn available_icon_sizes(&self, _name: &str) -> Result<Vec<i32>, ImageError> {
        Ok(Vec::new())
    }

    fn load_icon_names(&self, request: &IconNameRequest<'_>) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if request.logical_size == 0 || request.scale == 0 {
            return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source"));
        }
        let side = request
            .logical_size
            .checked_mul(request.scale)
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
            if let Some(pixels) = self.load(&load)? {
                return Ok(Some(pixels));
            }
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
    pub animation_source: Option<ImageOrigin>,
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
            animation_source: None,
        }
    }

    fn loaded_from(&self) -> Option<&ImageOrigin> {
        match &self.origin {
            Some(origin @ (ImageOrigin::File(_) | ImageOrigin::Resource(_))) => Some(origin),
            Some(ImageOrigin::Animation) => self.animation_source.as_ref(),
            _ => None,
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
        self.pixel_size == 0
            && matches!(self.origin, Some(ImageOrigin::Icon(ImageIcon::Name(_) | ImageIcon::Gicon(_))))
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
        Ok(BoxMeasurement {
            horizontal: RequestedSize::new(w, w)?,
            vertical: RequestedSize::new(h, h)?,
        })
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

    pub fn paint(
        &self,
        target: &mut CpuSurface,
        bounds: PixelRect,
        clip: PixelRect,
        target_profile: RgbProfile,
    ) -> Result<ImageGeometry, ImageError> {
        let mut geometry = self.geometry(bounds, clip)?;
        if let (Some(image), Some(painted)) = (geometry.image, geometry.painted) {
            geometry.painted = self.paint_region(target, image, painted, target_profile, 1.0)?;
        }
        Ok(geometry)
    }

    pub(crate) fn paint_region(&self, target: &mut CpuSurface, image: PixelRect, clip: PixelRect, target_profile: RgbProfile, opacity: f64) -> Result<Option<PixelRect>, ImageError> {
        let Some(painted) = image.intersection(clip).and_then(|r| r.intersection(target.dimensions().bounds())) else { return Ok(None); };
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
            if direct {
                let out = target.row_mut(painted.x() as u32, y as u32, width).ok_or_else(bounds_err)?;
                for (out, src) in out.iter_mut().zip(row) {
                    if src.alpha == u8::MAX { *out = *src; }
                }
            }
            for (x, &pixel) in (painted.x()..).zip(row) {
                let mut src = pixel;
                if src.alpha == 0 || direct && src.alpha == u8::MAX { continue; }
                let mut profile = pixels.profile();
                if opacity != 1.0 {
                    src = ProfiledColor::from_pixel(src, profile).convert(target_profile).color.to_pixel();
                    src.alpha = (f64::from(src.alpha) * opacity).round() as u8;
                    profile = target_profile;
                }
                if src.alpha == u8::MAX && profile == target_profile {
                    target.set_pixel(x as u32, y as u32, src)?;
                    continue;
                }
                let dst = target.pixel(x as u32, y as u32).ok_or_else(bounds_err)?;
                let out = if dst.alpha == 0 && profile == target_profile {
                    src
                } else {
                    ProfiledColor::from_pixel(src, profile).source_over(ProfiledColor::from_pixel(dst, target_profile), target_profile).color.to_pixel()
                };
                target.set_pixel(x as u32, y as u32, out)?;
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
    Content,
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
pub struct ImageResourceNamespace(Rc<ImageResourceNamespaceInner>);

struct ImageResourceNamespaceInner {
    identity: OwnerId,
    lifetime: Arc<()>,
    provider: Rc<dyn ImageResourceProvider>,
}

impl ImageResourceNamespace {
    pub fn new(provider: Rc<dyn ImageResourceProvider>) -> Self {
        Self(Rc::new(ImageResourceNamespaceInner {
            identity: OwnerId::new(),
            lifetime: Arc::new(()),
            provider,
        }))
    }

    pub fn provider(&self) -> &dyn ImageResourceProvider {
        self.0.provider.as_ref()
    }
}

impl ImageResourceProvider for ImageResourceNamespace {
    fn open(&self, resource: &str) -> io::Result<Box<dyn Read>> {
        self.provider().open(resource)
    }

    fn enumerate_children(&self, path: &str) -> io::Result<Vec<String>> {
        self.provider().enumerate_children(path)
    }
}

#[derive(Clone)]
pub(crate) struct ImageSourceCache(Arc<Mutex<Vec<ImageSourceCacheEntry>>>);

impl fmt::Debug for ImageSourceCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ImageSourceCache(..)")
    }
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

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl ImageSourceCache {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())))
    }

    pub(crate) fn begin(
        &self,
        source: ImageSourceId,
        namespace: Option<&ImageResourceNamespace>,
        options: PngDecodeOptions,
    ) -> Result<ImageCacheAdmission, ImageError> {
        let mut entries = lock_unpoison(&self.0);
        entries.retain(|e| e.lifetime.as_ref().is_none_or(|w| w.strong_count() > 0));
        let identity = namespace.map(|ns| ns.0.identity);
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
            lifetime: namespace.map(|ns| Arc::downgrade(&ns.0.lifetime)),
            options,
            state: ImageSourceCacheValue::Loading(token),
        });
        Ok(ImageCacheAdmission::Load(ImageCacheLease { cache: self.clone(), token }))
    }
}

impl ImageCacheLease {
    fn position(&self, entries: &[ImageSourceCacheEntry]) -> Option<usize> {
        entries.iter().position(|e| matches!(e.state, ImageSourceCacheValue::Loading(t) if t == self.token))
    }

    pub(crate) fn complete(self, pixels: Option<Arc<ImagePixels>>) {
        let mut entries = lock_unpoison(&self.cache.0);
        if let Some(index) = self.position(&entries) {
            entries[index].state = ImageSourceCacheValue::Ready(pixels);
        }
    }
}

impl Drop for ImageCacheLease {
    fn drop(&mut self) {
        let mut entries = lock_unpoison(&self.cache.0);
        if let Some(index) = self.position(&entries) {
            entries.swap_remove(index);
        }
    }
}

#[doc(hidden)]
pub struct ImageInner {
    widget: WidgetState,
    snapshot: RefCell<Rc<ImageSnapshot>>,
    icon_provider: RefCell<Option<Rc<dyn ImageIconProvider>>>,
    icon_sizes: IconSizes,
    animation: RefCell<Option<Arc<ImageAnimation>>>,
    properties: Signal<ImageProperty>,
    animation_tick: Cell<Option<WidgetTickId>>,
    animation_start: Cell<Option<i64>>,
    animation_visibility: Cell<Option<HandlerId>>,
    animation_mapping: Cell<Option<HandlerId>>,
    null_setter: Cell<&'static [ImageProperty]>,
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
    pub fn new_from_scaled_pixels(pixels: Arc<ImagePixels>, logical: PixelDimensions) -> Result<Self, ImageError> {
        let image = Self::new_from_pixels(pixels);
        image.edit(ImageChangeKind::Capture, None, None, |s| s.logical_dimensions = Some(logical))?;
        Ok(image)
    }

    pub(crate) fn new_from_named_resource(name: &str, size: IconSize, pixels: Option<Arc<ImagePixels>>) -> Result<Self, ImageError> {
        validate_image_icon_name(name)?;
        if size.0 < 0 { return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source")); }
        let image = Self::with_content(pixels.map_or(ImageStorage::Empty, ImageStorage::Pixels), Some(ImageOrigin::Icon(ImageIcon::Name(Arc::from(name)))));
        let dimensions = image.inner.icon_sizes.lookup(size).map(|(w, h)| icon_dimensions(w, h)).transpose()?;
        let mut snapshot = image.inner.snapshot.borrow_mut();
        let snap = Rc::make_mut(&mut *snapshot);
        snap.icon_size = size;
        snap.pending_icon_dimensions = dimensions;
        drop(snapshot);
        Ok(image)
    }

    pub fn new_from_png(bytes: &[u8], options: PngDecodeOptions) -> Result<Self, ImageError> {
        Ok(Self::with_content(ImageStorage::Pixels(Arc::new(ImagePixels::from_png(bytes, options)?)), Some(ImageOrigin::Png)))
    }
    pub fn new_from_file(path: impl AsRef<Path>, options: PngDecodeOptions) -> Result<Self, ImageError> {
        Self::built(None, |image| image.set_from_file(Some(path.as_ref()), options))
    }
    pub fn new_from_resource(resource: &str, provider: &impl ImageResourceProvider, options: PngDecodeOptions) -> Result<Self, ImageError> {
        Self::built(None, |image| image.set_from_resource(Some(resource), provider, options))
    }

    fn built(provider: Option<Rc<dyn ImageIconProvider>>, set: impl FnOnce(&Self) -> Result<(), ImageError>) -> Result<Self, ImageError> {
        let image = Self::new();
        image.inner.icon_provider.replace(provider);
        set(&image)?;
        Ok(image)
    }

    fn with_content(storage: ImageStorage, origin: Option<ImageOrigin>) -> Self {
        let class = Rc::new(ImageWidgetClass(RefCell::new(Weak::new()), RefCell::new(None)));
        let image = Self {
            inner: Rc::new(ImageInner {
                widget: WidgetState::with_builtin_class(class.clone(), "GtkImage", "image"),
                snapshot: RefCell::new(Rc::new(ImageSnapshot::from_storage(storage, origin))),
                icon_provider: RefCell::new(None),
                icon_sizes: IconSizes::new(),
                animation: RefCell::new(None),
                properties: Signal::new(),
                animation_tick: Cell::new(None),
                animation_start: Cell::new(None),
                animation_visibility: Cell::new(None),
                animation_mapping: Cell::new(None),
                null_setter: Cell::new(&[]),
                dmabuf: RefCell::new(None),
            }),
        };
        *class.0.borrow_mut() = Rc::downgrade(&image.inner);
        let (w1, w2) = (image.downgrade(), image.downgrade());
        image.inner.animation_visibility.set(image.widget().connect_changed(move |change| {
            if let crate::widget::WidgetChange::Visible(c) | crate::widget::WidgetChange::ChildVisible(c) = change {
                if !c.current { if let Some(img) = w1.upgrade() { img.inner.animation_start.set(None); } }
            }
        }).ok());
        image.inner.animation_mapping.set(image.widget().connect_mapping_changed(move |change| {
            if !change.current { if let Some(img) = w2.upgrade() { img.inner.animation_start.set(None); } }
        }).ok());
        image
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakImage { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> Rc<ImageSnapshot> { self.inner.snapshot.borrow().clone() }
    pub fn storage_type(&self) -> ImageStorageType { self.snapshot().storage_type() }
    pub fn pixels(&self) -> Option<Arc<ImagePixels>> { self.snapshot().storage.pixels().cloned() }
    pub fn pixel_size(&self) -> i32 { self.snapshot().pixel_size }
    pub fn file(&self) -> Option<PathBuf> {
        match self.snapshot().loaded_from() { Some(ImageOrigin::File(p)) => Some(p.clone()), _ => None }
    }
    pub fn resource(&self) -> Option<String> {
        match self.snapshot().loaded_from() { Some(ImageOrigin::Resource(r)) => Some(r.clone()), _ => None }
    }
    pub fn clear(&self) -> Result<(), ImageError> { self.replace_content(ImageStorage::Empty, None, None) }
    pub fn set_from_surface(&self, surface: CpuSurface, profile: RgbProfile) -> Result<(), ImageError> {
        self.replace_content(ImageStorage::Pixels(Arc::new(ImagePixels::new(surface, profile))), Some(ImageOrigin::Surface), None)
    }
    pub fn set_from_pixels(&self, pixels: Option<Arc<ImagePixels>>) -> Result<(), ImageError> {
        match pixels { Some(p) => self.replace_content(ImageStorage::Pixels(p), Some(ImageOrigin::Pixels), None), None => self.clear() }
    }

    pub fn set_from_dmabuf(&self, frame: Option<crate::dmabuf::DmabufFrame>) -> Result<(), ImageError> {
        if self.inner.widget.is_destroyed() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"));
        }
        let Some(frame) = frame else {
            self.inner.dmabuf.replace(None);
            return self.clear();
        };
        self.replace_content(ImageStorage::Empty, None, None)?;
        self.inner.dmabuf.replace(Some(frame));
        self.widget().queue_resize()
    }

    pub fn dmabuf(&self) -> Option<crate::dmabuf::DmabufFrame> { self.inner.dmabuf.borrow().clone() }
    pub fn set_from_png(&self, bytes: &[u8], options: PngDecodeOptions) -> Result<(), ImageError> {
        self.replace_content(ImageStorage::Pixels(Arc::new(ImagePixels::from_png(bytes, options)?)), Some(ImageOrigin::Png), None)
    }
    pub fn set_from_file(&self, path: Option<&Path>, options: PngDecodeOptions) -> Result<(), ImageError> {
        let Some(path) = path else { return self.clear() };
        match decode_file_image(path, options) {
            Ok(image) => self.set_loaded(image, ImageOrigin::File(path.to_path_buf())),
            Err(_) => self.set_missing_image(),
        }
    }
    pub fn set_from_resource(&self, resource: Option<&str>, provider: &impl ImageResourceProvider, options: PngDecodeOptions) -> Result<(), ImageError> {
        let Some(resource) = resource else { return self.clear() };
        match load_image_resource(resource, provider, options) {
            Ok(image) => self.set_loaded(image, ImageOrigin::Resource(resource.to_owned())),
            Err(_) => self.set_missing_image(),
        }
    }

    fn set_loaded(&self, image: DecodedImage, origin: ImageOrigin) -> Result<(), ImageError> {
        let animation = match image {
            DecodedImage::Static(pixels) => return self.replace_content(ImageStorage::Pixels(pixels), Some(origin), None),
            DecodedImage::Animated(animation) => animation,
        };
        let pixels = animation.frames.first().map(|f| f.pixels.clone());
        self.edit(ImageChangeKind::Content, None, Some(animation), |s| {
            s.storage = pixels.map_or(ImageStorage::Empty, ImageStorage::Pixels);
            s.origin = Some(ImageOrigin::Animation);
            s.icon_size = IconSize::INVALID;
            s.animation_source = Some(origin);
        })
    }

    fn set_missing_image(&self) -> Result<(), ImageError> {
        self.set_icon(ImageIcon::Name(Arc::from(crate::icon_theme::MISSING_IMAGE_ICON)), MISSING_IMAGE_SIZE)
    }

    pub fn set_pixel_size(&self, pixel_size: i32) -> Result<(), ImageError> { self.change_icon_policy(Some(pixel_size), None, None) }
    pub fn set_alignment(&self, horizontal: ImageAlign, vertical: ImageAlign) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Layout, None, None, |s| { s.horizontal_alignment = horizontal; s.vertical_alignment = vertical; })
    }
    pub fn set_padding(&self, horizontal: u32, vertical: u32) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Layout, None, None, |s| { s.horizontal_padding = horizontal; s.vertical_padding = vertical; })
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

    fn prepare_snapshot_for_scale(
        &self,
        scale: ScaleFactor,
        follow_widget: bool,
    ) -> Result<Rc<ImageSnapshot>, ImageError> {
        let before = self.snapshot();
        let Some(ImageOrigin::Icon(icon)) = &before.origin else {
            return Ok(before);
        };
        if before.pixel_size == 0 {
            return Ok(before);
        }
        let base = self.resolve_icon(icon, &before)?;
        let logical = base.dimensions();
        let pixels = if scale == ScaleFactor::default() {
            base
        } else {
            self.resolve_icon_for_scale(icon, &before, logical, scale)?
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

    fn replace_content(
        &self,
        storage: ImageStorage,
        origin: Option<ImageOrigin>,
        expected: Option<&Rc<ImageSnapshot>>,
    ) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Content, expected, None, |next| {
            next.storage = storage;
            next.origin = origin;
            next.icon_size = IconSize::INVALID;
        })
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
        let mut after = (*before).clone();
        if kind == ImageChangeKind::Content {
            after.animation_source = None;
            after.logical_dimensions = None;
        }
        edit(&mut after);
        if kind == ImageChangeKind::Content {
            after.pending_icon_dimensions = self.pending_icon_dimensions(&after)?;
        }
        after.measure()?;
        if kind != ImageChangeKind::Content && after == *before {
            return Ok(());
        }
        let after = Rc::new(after);
        self.inner.snapshot.replace(after.clone());
        if let Some(anim) = animation {
            self.inner.animation.replace(Some(anim));
        } else if kind == ImageChangeKind::Content {
            self.inner.animation.replace(None);
            self.inner.dmabuf.replace(None);
        }
        let notifications = self.changed_properties(kind, &before, &after);
        if !matches!(kind, ImageChangeKind::Capture | ImageChangeKind::AnimationFrame) {
            let _ = self.widget().queue_resize();
        }
        if kind != ImageChangeKind::Capture {
            let _ = self.widget().queue_draw();
        }
        if kind == ImageChangeKind::Content {
            let _ = self.synchronize_animation();
        }
        {
            let _freeze = self.widget().freeze_notify();
            for prop in &notifications { self.widget().notify_property(prop.name()); }
        }
        for prop in notifications { self.inner.properties.emit(&prop); }
        Ok(())
    }

    pub fn icon_sizes(&self) -> IconSizes { self.inner.icon_sizes.clone() }
    pub fn set_icon_provider(&self, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ImageError> {
        self.inner.icon_provider.replace(provider);
        self.widget().queue_draw()
    }
    pub fn icon_provider(&self) -> Option<Rc<dyn ImageIconProvider>> { self.inner.icon_provider.borrow().clone() }

    fn icon_dimensions(&self, snapshot: &ImageSnapshot) -> Result<(u32, u32), ImageError> {
        if snapshot.pixel_size >= 0 {
            let size = (snapshot.pixel_size as u32).max(1);
            PixelDimensions::new(size, size)?;
            return Ok((size, size));
        }
        let (w, h) = self
            .inner
            .icon_sizes
            .lookup(snapshot.icon_size)
            .ok_or_else(|| img_err(ErrorKind::InvalidArgument, "image: invalid source"))?;
        let dims = icon_dimensions(w, h)?;
        Ok((dims.width(), dims.height()))
    }

    fn pending_icon_dimensions(&self, snapshot: &ImageSnapshot) -> Result<Option<PixelDimensions>, ImageError> {
        if !matches!(snapshot.origin, Some(ImageOrigin::Icon(_))) {
            return Ok(None);
        }
        if snapshot.pixel_size < 0 && self.inner.icon_sizes.lookup(snapshot.icon_size).is_none() {
            return Ok(None);
        }
        let (w, h) = self.icon_dimensions(snapshot)?;
        Ok(Some(PixelDimensions::new(w, h)?))
    }

    fn resolve_icon(&self, icon: &ImageIcon, policy: &ImageSnapshot) -> Result<Arc<ImagePixels>, ImageError> {
        let (width, height) = self.icon_dimensions(policy)?;
        let provider = self.effective_icon_provider()?;
        let request = ImageIconRequest {
            icon: icon.clone(),
            semantic_size: policy.icon_size,
            width,
            height,
            use_fallback: policy.use_fallback,
            force_size: policy.pixel_size >= 0,
            symbolic: self.symbolic_colors(),
        };
        let pixels = self.load_icon_or_missing(provider.as_ref(), &request, ScaleFactor::default())?;
        if request.force_size { fit_icon_pixels(pixels, width.min(height), false) } else { Ok(pixels) }
    }

    fn resolve_icon_for_scale(
        &self,
        icon: &ImageIcon,
        policy: &ImageSnapshot,
        logical: PixelDimensions,
        scale: ScaleFactor,
    ) -> Result<Arc<ImagePixels>, ImageError> {
        let provider = self.effective_icon_provider()?;
        let request = ImageIconRequest {
            icon: icon.clone(),
            semantic_size: policy.icon_size,
            width: logical.width(),
            height: logical.height(),
            use_fallback: policy.use_fallback,
            force_size: true,
            symbolic: self.symbolic_colors(),
        };
        let pixels = self.load_icon_or_missing(provider.as_ref(), &request, scale)?;
        let dims = scaled_icon_dimensions(logical, scale)?;
        scale_icon_pixels(pixels, dims.width(), dims.height())
    }

    fn load_icon_or_missing(
        &self,
        provider: &dyn ImageIconProvider,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Arc<ImagePixels>, ImageError> {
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
        if let Some(provider) = self.icon_provider() {
            return Ok(provider);
        }
        let window = self
            .widget()
            .containing_window()?
            .ok_or_else(|| img_err(ErrorKind::NotFound, "image: missing icon provider"))?;
        Ok(Rc::new(window.environment().icon_theme()))
    }

    fn symbolic_colors(&self) -> Option<crate::icon_theme::IconSymbolicColors> {
        let ctx = self.widget().get_style_context().ok()?;
        let foreground = ctx.get_color(ctx.get_state()).ok()?;
        Some(crate::icon_theme::IconSymbolicColors { foreground, success: None, warning: None, error: None })
    }

    fn load_icon_request(
        &self,
        provider: &dyn ImageIconProvider,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Gicon(gicon) = &request.icon else {
            return self.resolve_named_icon(provider, request.clone(), scale);
        };
        if let Some(pixels) = provider.load_for_scale(request, scale)? {
            return Ok(Some(pixels));
        }
        let pixels = match gicon.as_ref() {
            ImageGicon::Custom(_) => return Ok(None),
            ImageGicon::Themed(names) => {
                for name in names.iter() {
                    let named = ImageIconRequest { icon: ImageIcon::Name(name.clone()), ..request.clone() };
                    if let Some(pixels) = self.resolve_named_icon(provider, named, scale)? {
                        return Ok(Some(pixels));
                    }
                }
                return Ok(None);
            }
            ImageGicon::File(path) => load_icon_file_pixels(path)?,
            ImageGicon::Bytes { bytes, .. } => decode_icon_bytes(bytes)?,
        };
        let dims = scaled_icon_dimensions(PixelDimensions::new(request.width, request.height)?, scale)?;
        fit_icon_pixels(pixels, dims.width().min(dims.height()), !request.force_size).map(Some)
    }

    fn resolve_named_icon(
        &self,
        provider: &dyn ImageIconProvider,
        mut request: ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        loop {
            if let Some(pixels) = provider.load_for_scale(&request, scale)? {
                return Ok(Some(pixels));
            }
            let shorter = match &request.icon {
                ImageIcon::Name(name) if request.use_fallback => {
                    name.rfind('-').filter(|i| *i > 0).map(|i| Arc::from(&name[..i]))
                }
                _ => None,
            };
            let Some(shorter) = shorter else { return Ok(None) };
            request.icon = ImageIcon::Name(shorter);
        }
    }

    pub fn new_from_icon_name(
        name: Option<&str>,
        size: IconSize,
        provider: Rc<dyn ImageIconProvider>,
    ) -> Result<Self, ImageError> {
        Self::built(Some(provider), |image| image.set_from_icon_name(name, size))
    }

    pub fn new_from_gicon(
        icon: Option<Arc<ImageGicon>>,
        size: IconSize,
        provider: Option<Rc<dyn ImageIconProvider>>,
    ) -> Result<Self, ImageError> {
        Self::built(provider, |image| image.set_from_gicon(icon, size))
    }

    pub fn get_icon_name(&self) -> (Option<Arc<str>>, IconSize) {
        let snap = self.snapshot();
        let name = match &snap.origin {
            Some(ImageOrigin::Icon(ImageIcon::Name(n))) => Some(n.clone()),
            _ => None,
        };
        (name, snap.icon_size)
    }

    pub fn get_gicon(&self) -> (Option<Arc<ImageGicon>>, IconSize) {
        let snap = self.snapshot();
        let icon = match &snap.origin {
            Some(ImageOrigin::Icon(ImageIcon::Gicon(g))) => Some(g.clone()),
            _ => None,
        };
        (icon, snap.icon_size)
    }

    pub fn get_pixbuf(&self) -> Option<Arc<ImagePixels>> {
        (self.storage_type() == ImageStorageType::Pixels).then(|| self.pixels()).flatten()
    }

    pub fn set_from_pixbuf(&self, pixels: Option<Arc<ImagePixels>>) -> Result<(), ImageError> {
        if pixels.is_none() {
            return self.clear_from(&[ImageProperty::Pixels]);
        }
        self.set_from_pixels(pixels)
    }

    fn clear_from(&self, setter: &'static [ImageProperty]) -> Result<(), ImageError> {
        self.inner.null_setter.set(setter);
        let result = self.clear();
        self.inner.null_setter.set(&[]);
        result
    }

    pub fn new_from_pixbuf(pixels: Option<Arc<ImagePixels>>) -> Self {
        match pixels {
            Some(pixels) => Self::new_from_pixels(pixels),
            None => {
                let image = Self::new();
                let _ = image.set_from_pixbuf(None);
                image
            }
        }
    }

    pub fn set_from_icon_name(&self, name: Option<&str>, size: IconSize) -> Result<(), ImageError> {
        match name {
            None => self.clear_from(&[ImageProperty::IconName, ImageProperty::IconSize]),
            Some("") => self.set_empty_icon(size, &[ImageProperty::IconName, ImageProperty::IconSize]),
            Some(name) => {
                validate_image_icon_name(name)?;
                self.set_icon(ImageIcon::Name(Arc::from(name)), size)
            }
        }
    }

    pub fn set_from_gicon(&self, icon: Option<Arc<ImageGicon>>, size: IconSize) -> Result<(), ImageError> {
        let Some(icon) = icon else {
            return self.clear_from(&[ImageProperty::Gicon, ImageProperty::IconSize]);
        };
        if let ImageGicon::Themed(names) = icon.as_ref() {
            for name in names.iter() {
                validate_image_icon_name(name)?;
            }
        }
        self.set_icon(ImageIcon::Gicon(icon), size)
    }

    fn set_empty_icon(&self, size: IconSize, setter: &'static [ImageProperty]) -> Result<(), ImageError> {
        self.inner.null_setter.set(setter);
        let result = self.edit(ImageChangeKind::Content, None, None, |s| {
            s.storage = ImageStorage::Empty;
            s.origin = None;
            s.icon_size = size;
        });
        self.inner.null_setter.set(&[]);
        result
    }

    fn set_icon(&self, icon: ImageIcon, size: IconSize) -> Result<(), ImageError> {
        self.edit(ImageChangeKind::Content, None, None, |s| {
            s.storage = ImageStorage::Empty;
            s.origin = Some(ImageOrigin::Icon(icon));
            s.icon_size = size;
        })
    }

    pub fn set_icon_size(&self, size: IconSize) -> Result<(), ImageError> {
        self.change_icon_policy(None, Some(size), None)
    }

    pub fn set_use_fallback(&self, value: bool) -> Result<(), ImageError> {
        self.change_icon_policy(None, None, Some(value))
    }

    fn change_icon_policy(
        &self,
        pixel_size: Option<i32>,
        size: Option<IconSize>,
        fallback: Option<bool>,
    ) -> Result<(), ImageError> {
        if size.is_some_and(|s| s.0 < 0) || pixel_size.is_some_and(|s| s < IMAGE_DEFAULT_PIXEL_SIZE) {
            return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source"));
        }
        let before = self.snapshot();
        let mut policy = (*before).clone();
        policy.pixel_size = pixel_size.unwrap_or(policy.pixel_size);
        policy.icon_size = size.unwrap_or(policy.icon_size);
        policy.use_fallback = fallback.unwrap_or(policy.use_fallback);
        if policy == *before {
            return Ok(());
        }
        let pending = self.pending_icon_dimensions(&policy)?;
        self.edit(ImageChangeKind::Layout, Some(&before), None, |s| {
            s.pixel_size = policy.pixel_size;
            s.icon_size = policy.icon_size;
            s.use_fallback = policy.use_fallback;
            s.pending_icon_dimensions = pending;
            s.logical_dimensions = None;
            if matches!(s.origin, Some(ImageOrigin::Icon(_))) {
                s.storage = ImageStorage::Empty;
            }
        })
    }

    pub fn new_from_animation(animation: Arc<ImageAnimation>) -> Result<Self, ImageError> {
        Self::built(None, |image| image.set_from_animation(Some(animation)))
    }

    pub fn get_animation(&self) -> Option<Arc<ImageAnimation>> {
        (self.snapshot().origin == Some(ImageOrigin::Animation))
            .then(|| self.inner.animation.borrow().clone())
            .flatten()
    }

    pub fn set_from_animation(&self, animation: Option<Arc<ImageAnimation>>) -> Result<(), ImageError> {
        let Some(animation) = animation else {
            return self.clear_from(&[ImageProperty::Animation]);
        };
        let pixels = animation.frames.first().map(|f| f.pixels.clone());
        self.edit(ImageChangeKind::Content, None, Some(animation), |s| {
            s.storage = pixels.map_or(ImageStorage::Empty, ImageStorage::Pixels);
            s.origin = Some(ImageOrigin::Animation);
            s.icon_size = IconSize::INVALID;
        })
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

    fn synchronize_animation(&self) -> Result<(), ImageError> {
        if let Some(tick) = self.inner.animation_tick.take() {
            self.widget().remove_tick_callback(tick);
        }
        self.inner.animation_start.set(None);
        let Some(animation) = self.get_animation().filter(|a| a.frames.len() > 1) else {
            return Ok(());
        };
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
        let Ok(now) = frame.clock.get_frame_time() else {
            self.inner.animation_tick.set(None);
            return false;
        };
        let start = self.inner.animation_start.get().filter(|s| *s <= now).unwrap_or(now);
        self.inner.animation_start.set(Some(start));
        let Some(elapsed) = (now.saturating_sub(start) as u64).checked_mul(NANOSECONDS_PER_MICROSECOND) else {
            self.inner.animation_tick.set(None);
            return false;
        };
        if self.advance_animation(elapsed).is_err() {
            self.inner.animation_tick.set(None);
            return false;
        }
        let keep = animation.repeat || elapsed < animation.duration_ns;
        if !keep { self.inner.animation_tick.set(None); }
        keep
    }

    crate::signal_methods! {
        pub connect connect_property_notify(&ImageProperty) => [inner.properties];
        pub disconnect disconnect_property_notify => [inner.properties];
    }

    fn changed_properties(
        &self,
        kind: ImageChangeKind,
        before: &ImageSnapshot,
        after: &ImageSnapshot,
    ) -> Vec<ImageProperty> {
        use ImageProperty as P;
        let mut queue = Vec::new();
        if kind == ImageChangeKind::Content {
            if before.storage_type() != ImageStorageType::Empty {
                queue.push(P::StorageType);
            }
            queue.push(P::IconSize);
            queue.extend(match before.storage_type() {
                ImageStorageType::Pixels => Some(P::Pixels),
                ImageStorageType::Animation => Some(P::Animation),
                ImageStorageType::IconName => Some(P::IconName),
                ImageStorageType::Gicon => Some(P::Gicon),
                ImageStorageType::Surface | ImageStorageType::Empty => None,
            });
            match before.loaded_from() {
                Some(ImageOrigin::File(_)) => queue.push(P::File),
                Some(ImageOrigin::Resource(_)) => queue.push(P::Resource),
                _ => {}
            }
            let setter: &[ImageProperty] = match &after.origin {
                Some(ImageOrigin::Icon(ImageIcon::Name(_))) => &[P::IconName, P::IconSize],
                Some(ImageOrigin::Icon(ImageIcon::Gicon(_))) => &[P::Gicon, P::IconSize],
                Some(ImageOrigin::Animation) => &[P::Animation],
                Some(ImageOrigin::Surface) => &[P::Surface],
                Some(_) => &[P::Pixels],
                None => self.inner.null_setter.get(),
            };
            queue.extend_from_slice(setter);
        } else {
            if before.icon_size != after.icon_size {
                queue.push(P::IconSize);
            }
            if before.pixel_size != after.pixel_size {
                queue.push(P::PixelSize);
            }
            if before.use_fallback != after.use_fallback {
                queue.push(P::UseFallback);
            }
        }
        let mut props = Vec::new();
        for prop in queue {
            if !props.contains(&prop) {
                props.push(prop);
            }
        }
        props
    }
}

fn style_err(error: impl Into<ToolkitError>) -> ImageError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::Style, format!("image: style: {:?}", Box::new(error.into())))
}

fn icon_dimensions(width: i32, height: i32) -> Result<PixelDimensions, ImageError> {
    let side = |v: i32| u32::try_from(v).map_err(|_| img_err(ErrorKind::Overflow, "image: size overflow"));
    PixelDimensions::new(side(width)?, side(height)?)
}

fn validate_image_icon_name(name: &str) -> Result<(), ImageError> {
    if name.is_empty() || name.contains('\0') {
        Err(img_err(ErrorKind::InvalidArgument, "image: invalid source"))
    } else {
        Ok(())
    }
}

pub(crate) fn scaled_icon_dimensions(logical: PixelDimensions, scale: ScaleFactor) -> Result<PixelDimensions, ImageError> {
    let physical = scale
        .damage_rect(logical.bounds())
        .map_err(|_| img_err(ErrorKind::Overflow, "image: size overflow"))?;
    PixelDimensions::new(physical.width(), physical.height())
}

fn fit_icon_pixels(pixels: Arc<ImagePixels>, side: u32, cap: bool) -> Result<Arc<ImagePixels>, ImageError> {
    let dims = pixels.dimensions();
    let longest = dims.width().max(dims.height());
    if longest == side || (cap && longest < side) {
        return Ok(pixels);
    }
    let fit = |v: u32| (u64::from(v) * u64::from(side) / u64::from(longest)).max(1) as u32;
    scale_icon_pixels(pixels, fit(dims.width()), fit(dims.height()))
}

pub(crate) fn scale_icon_pixels(pixels: Arc<ImagePixels>, width: u32, height: u32) -> Result<Arc<ImagePixels>, ImageError> {
    let dims = PixelDimensions::new(width, height)?;
    let src = pixels.dimensions();
    if src == dims {
        return Ok(pixels);
    }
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
                let a = if rgba { f64::from(p.alpha) } else { 255.0 };
                let wa = w * a;
                slot[0] += f64::from(p.red) * wa;
                slot[1] += f64::from(p.green) * wa;
                slot[2] += f64::from(p.blue) * wa;
                slot[3] += wa;
            });
        }
    }
    let mut surface = CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?;
    for dy in 0..dh {
        for dx in 0..dw {
            let mut acc = [0.0_f64; 4];
            axis_taps(sh, dh, dy, |sy, w| {
                let s = tmp[(sy as usize) * (dw as usize) + (dx as usize)];
                for i in 0..4 { acc[i] += s[i] * w; }
            });
            let (r, g, b) = if acc[3] > 0.0 {
                let inv = 1.0 / acc[3];
                let ch = |v: f64| (v * inv).round().clamp(0.0, 255.0) as u8;
                (ch(acc[0]), ch(acc[1]), ch(acc[2]))
            } else {
                (0, 0, 0)
            };
            let a = if rgba { acc[3].round().clamp(0.0, 255.0) as u8 } else { u8::MAX };
            surface.set_pixel(dx, dy, RgbaPixel::new(r, g, b, a))?;
        }
    }
    Ok(Arc::new(ImagePixels::new_with_channels(surface, pixels.profile(), pixels.channels())?))
}

pub(crate) fn load_icon_file_pixels(path: &Path) -> Result<Arc<ImagePixels>, ImageError> {
    load_image_file_pixels(path, PngDecodeOptions::pixbuf())
}

pub fn load_image_file_pixels(path: &Path, options: PngDecodeOptions) -> Result<Arc<ImagePixels>, ImageError> {
    Ok(decode_file_image(path, options)?.first_frame())
}

fn decode_file_image(path: &Path, options: PngDecodeOptions) -> Result<DecodedImage, ImageError> {
    let bytes = read_image_bytes(File::open(path)?, options)?;
    decode_image(&bytes, options)
}

#[derive(Clone, Debug)]
pub enum DecodedImage {
    Static(Arc<ImagePixels>),
    Animated(Arc<ImageAnimation>),
}

impl DecodedImage {
    pub fn first_frame(&self) -> Arc<ImagePixels> {
        match self {
            Self::Static(pixels) => pixels.clone(),
            Self::Animated(animation) => animation.frames[0].pixels.clone(),
        }
    }
}

pub fn decode_image_bytes(bytes: &[u8], options: PngDecodeOptions) -> Result<DecodedImage, ImageError> {
    decode_image(bytes, options)
}

pub(crate) fn decode_image(bytes: &[u8], options: PngDecodeOptions) -> Result<DecodedImage, ImageError> {
    let pixels = if bytes.starts_with(&PNG_SIGNATURE_BYTES) {
        ImagePixels::from_png(bytes, options)?
    } else if crate::jpeg::is_jpeg(bytes) {
        crate::jpeg::decode_jpeg(bytes, options.max_decoded_bytes)?
    } else if crate::svg::is_svg(bytes) {
        let doc = crate::svg::SvgDocument::parse(bytes)?;
        let (w, h) = doc.intrinsic_size();
        let side = |v: f64| ((v + SVG_PIXEL_ROUNDING).floor() as u32).max(1);
        doc.render(side(w), side(h), None)?
    } else {
        return Err(img_err(ErrorKind::Unsupported, "image: unknown format"));
    };
    Ok(DecodedImage::Static(Arc::new(pixels)))
}

pub(crate) fn decode_icon_bytes(bytes: &[u8]) -> Result<Arc<ImagePixels>, ImageError> {
    Ok(decode_image(bytes, PngDecodeOptions::pixbuf())?.first_frame())
}

pub fn load_image_resource_pixels(
    resource: &str,
    provider: &(impl ImageResourceProvider + ?Sized),
    options: PngDecodeOptions,
) -> Result<Arc<ImagePixels>, ImageError> {
    Ok(load_image_resource(resource, provider, options)?.first_frame())
}

fn load_image_resource(
    resource: &str,
    provider: &(impl ImageResourceProvider + ?Sized),
    options: PngDecodeOptions,
) -> Result<DecodedImage, ImageError> {
    if !resource.starts_with('/') || resource.contains('\0') {
        return Err(img_err(ErrorKind::InvalidArgument, "image: invalid source"));
    }
    let bytes = read_image_bytes(provider.open(resource)?, options)?;
    decode_image(&bytes, options)
}

fn image_request(pixels: u32, padding: u32) -> Result<u32, ImageError> {
    padding
        .checked_mul(IMAGE_PADDING_EDGES)
        .and_then(|p| p.checked_add(pixels))
        .filter(|r| *r <= MAX_PIXEL_COUNT)
        .ok_or_else(|| img_err(ErrorKind::Overflow, "image: size overflow"))
}

fn image_position(origin: i64, allocation: u32, pixels: u32, padding: u32, alignment: ImageAlign) -> Result<i64, ImageError> {
    let available = i64::from(allocation) - i64::from(padding) * i64::from(IMAGE_PADDING_EDGES);
    let spare = available - i64::from(pixels);
    let offset = match alignment {
        ImageAlign::Start => 0,
        ImageAlign::Center => spare.div_euclid(i64::from(IMAGE_PADDING_EDGES)),
        ImageAlign::End => spare,
        ImageAlign::Fractional(f) => (spare as f64 * f64::from(f.value())).floor() as i64,
    };
    origin
        .checked_add(i64::from(padding))
        .and_then(|p| p.checked_add(offset))
        .ok_or_else(|| img_err(ErrorKind::Overflow, "image: size overflow"))
}

fn read_image_bytes(reader: impl Read, options: PngDecodeOptions) -> Result<Vec<u8>, ImageError> {
    let mut bytes = Vec::new();
    reader.take((options.max_bytes as u64).saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() > options.max_bytes {
        return Err(img_err(ErrorKind::Overflow, "image: byte limit"));
    }
    Ok(bytes)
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
            for y in 0..radius.ceil() as u32 {
                for x in 0..radius.ceil() as u32 {
                    let distance = (radius - f64::from(x) - 0.5).hypot(radius - f64::from(y) - 0.5);
                    let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                    if coverage == 1.0 { continue; }
                    for (cx, cy) in [(x, y), (w-1-x, y), (x, h-1-y), (w-1-x, h-1-y)] {
                        let mut pixel = surface.pixel(cx, cy).ok_or_else(bounds_err)?;
                        pixel.alpha = (f64::from(pixel.alpha) * coverage).round() as u8;
                        surface.set_pixel(cx, cy, pixel)?;
                    }
                }
            }
            Arc::new(ImagePixels::new(surface, profile))
        } else { scaled };
        Ok(Self { source: Arc::downgrade(source), pixels, radius })
    }
}

struct ImageWidgetClass(RefCell<Weak<ImageInner>>, RefCell<Option<Box<Thumbnail>>>);

impl ImageWidgetClass {
    fn image(&self) -> Option<Image> {
        self.0.borrow().upgrade().map(|inner| Image { inner })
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
        let mut cache = self.1.borrow_mut();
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

    fn request(&self, horizontal: bool) -> crate::widget_layout::WidgetAxisSize {
        if let Some(image) = self.image() && let Some(frame) = image.dmabuf() {
            let crop = frame.effective_crop();
            let snap = image.snapshot();
            let extent = if horizontal {
                crop.width().saturating_add(snap.horizontal_padding.saturating_mul(2))
            } else {
                crop.height().saturating_add(snap.vertical_padding.saturating_mul(2))
            } as i32;
            return crate::widget_layout::WidgetAxisSize { minimum: extent, natural: extent };
        }
        let size = self.image().and_then(|image| {
            image.measure().ok().map(|size| if horizontal { size.horizontal } else { size.vertical })
        });
        crate::widget_layout::WidgetAxisSize {
            minimum: size.map_or(0, |a| a.minimum() as i32),
            natural: size.map_or(0, |a| a.natural() as i32),
        }
    }
}

impl WidgetClass for ImageWidgetClass {
    fn can_draw_directly(&self) -> bool { true }
    fn get_preferred_width(&self, _: &WidgetState) -> crate::widget_layout::WidgetAxisSize { self.request(true) }
    fn get_preferred_height(&self, _: &WidgetState) -> crate::widget_layout::WidgetAxisSize { self.request(false) }

    fn draw(&self, draw: &WidgetDraw) -> bool {
        let Some(image) = self.image() else { return false };
        let alloc = draw.widget.allocation();
        if alloc.width <= 0 || alloc.height <= 0 { return false; }
        let Ok(bounds) = PixelRect::new(i64::from(alloc.x), i64::from(alloc.y), alloc.width as u32, alloc.height as u32) else { return false };
        if let Some(frame) = image.dmabuf() {
            if let Some((dst, vis)) = crate::dmabuf::compute_content_fit(crate::dmabuf::DmabufContentFit::Contain, frame.effective_crop(), bounds) {
                let _ = draw.context.paint_dmabuf(&frame.with_crop(Some(vis)), dst, true);
            }
        } else if let Ok(snapshot) = image.prepare_snapshot() {
            if let Some(pixels) = snapshot.storage.pixels()
                && draw.widget.get_style_context().is_ok_and(|s| s.has_class("thumbnail")) {
                let _ = self.draw_thumbnail(draw, bounds, pixels);
            } else {
                self.1.take();
                let _ = draw.context.paint_image(&snapshot, bounds);
            }
        }
        false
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
        if self == Self::Png { return ImagePixels::from_png(bytes, options); }
        let sniffed = match self { Self::Jpeg => crate::jpeg::is_jpeg(bytes), Self::Svg => crate::svg::is_svg(bytes), _ => false };
        if !sniffed { return Err(img_err(ErrorKind::NotFound, "image: unknown format")); }
        let pixels = decode_image_bytes(bytes, options)?.first_frame();
        Arc::try_unwrap(pixels).or_else(|shared| {
            let surface = CpuSurface::from_pixels(shared.dimensions(), shared.surface().pixels().to_vec())?;
            Ok(ImagePixels::new_with_channels(surface, shared.profile(), shared.channels())?)
        })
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
