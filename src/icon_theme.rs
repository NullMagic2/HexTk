//! Module: hex_toolkit.icon_theme
//! Purpose: Resolve owned icon themes and load immutable raster assets.
//! Architecture: IconTheme owns XDG search paths, resource paths, and current theme name.
//! Themes load lazily into ordered directory tables (custom or Classic, Adwaita, gnome, hicolor with
//! inherits, then unthemed icons) and rescan after five seconds when directory times change.
//! IconInfo freezes a match and loads PNG/JPEG/GIF/XPM/SVG, scaling and recoloring symbolic icons.

use crate::color::{ProfiledColor, RgbProfile};
use crate::context::MainContext;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::GdkScreen;
use crate::image::{
    ImageError, ImageGicon, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels,
    ImageResourceProvider,
};
use crate::signal::Signal;
use crate::surface::{CpuSurface, MAX_COLOR_CHANNEL, RgbaPixel};
use crate::svg::{SvgDocument, SvgSymbolicPalette};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant, SystemTime};

const MAX_ICON_THEME_INDEX_BYTES: usize = 1_048_576;
const MAX_ICON_THEME_SOURCE_BYTES: usize = 67_108_864;
const DEFAULT_ICON_RESOURCE_PATH: &str = "/org/gtk/libgtk/icons/";
pub const ICON_THEME_NAME_SETTING: &str = "gtk-icon-theme-name";
pub const MISSING_IMAGE_ICON: &str = "image-missing";
const DEFAULT_ICON_THRESHOLD: u32 = 2;
const DEFAULT_ICON_SCALE: u32 = 1;
const FALLBACK_THEME: &str = "hicolor";
const DEFAULT_THEME: &str = "Adwaita";
const GNOME_THEME: &str = "gnome";
const SYMBOLIC_SUFFIX: &str = "-symbolic";
const SYMBOLIC_PNG_SUFFIX: &str = ".symbolic.png";
const MAX_THEME_COUNT: usize = 256;
const RESCAN_INTERVAL: Duration = Duration::from_secs(5);
const ROUNDING_HALF: f64 = 0.5;
const SYMBOLIC_SUCCESS: [f64; 3] = [0.3046921492332342, 0.6015716792553597, 0.023437857633325704];
const SYMBOLIC_WARNING: [f64; 3] = [0.9570458533607996, 0.47266346227206835, 0.2421911955443656];
const SYMBOLIC_ERROR: [f64; 3] = [0.796887159533074, 0.0, 0.0];

const BUILTIN_HICOLOR_INDEX: &str = "[Icon Theme]\nName=Hicolor\nHidden=True\n\
Directories=16x16/actions,16x16/status,22x22/actions,24x24/actions,24x24/status,32x32/actions,\
32x32/status,48x48/status,64x64/actions\n\
[16x16/actions]\nSize=16\nType=Threshold\n[16x16/status]\nSize=16\nType=Threshold\n\
[22x22/actions]\nSize=22\nType=Threshold\n[24x24/actions]\nSize=24\nType=Threshold\n\
[24x24/status]\nSize=24\nType=Threshold\n[32x32/actions]\nSize=32\nType=Threshold\n\
[32x32/status]\nSize=32\nType=Threshold\n[48x48/status]\nSize=48\nType=Threshold\n\
[64x64/actions]\nSize=64\nType=Threshold\n";

const LIBRARY_MISSING_IMAGE_DIRS: [(&str, u32); 4] = [
    ("16x16/status", 16),
    ("24x24/status", 24),
    ("32x32/status", 32),
    ("48x48/status", 48),
];
const MISSING_IMAGE_BORDER: RgbaPixel = RgbaPixel::new(136, 138, 133, 255);
const MISSING_IMAGE_PAPER: RgbaPixel = RgbaPixel::new(238, 238, 236, 255);
const MISSING_IMAGE_CROSS: RgbaPixel = RgbaPixel::new(204, 0, 0, 255);

pub type IconThemeError = ToolkitError;

fn err(kind: ErrorKind, msg: &'static str) -> IconThemeError { ToolkitError::new(ErrorDomain::Style, kind, msg) }

fn validate_name(value: &str) -> Result<(), IconThemeError> {
    if value.is_empty() || value.contains(['\0', '/', '\\']) || matches!(value, "." | "..") {
        Err(err(ErrorKind::InvalidText, "icon theme: invalid name"))
    } else { Ok(()) }
}

fn validate_path(value: &Path) -> Result<(), IconThemeError> {
    if value.as_os_str().is_empty() { Err(err(ErrorKind::InvalidText, "icon theme: invalid name")) } else { Ok(()) }
}

fn validate_size_scale(size: u32, scale: u32) -> Result<(), IconThemeError> {
    if size == 0 || scale == 0 || size.checked_mul(scale).is_none() {
        Err(err(ErrorKind::InvalidGeometry, "icon theme: invalid size"))
    } else { Ok(()) }
}

fn directory_time(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).ok().filter(|m| m.is_dir()).and_then(|m| m.modified().ok())
}

fn is_symbolic_name(name: &str) -> bool { name.ends_with(SYMBOLIC_SUFFIX) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IconLookupFlags {
    pub force_size: bool,
    pub allow_builtin: bool,
    pub no_svg: bool,
    pub force_svg: bool,
    pub generic_fallback: bool,
    pub force_regular: bool,
    pub force_symbolic: bool,
    pub direction: Option<crate::icon_set::IconDirection>,
}

impl IconLookupFlags {
    fn validate(self) -> Result<(), IconThemeError> {
        if self.no_svg && self.force_svg || self.force_regular && self.force_symbolic {
            return Err(err(ErrorKind::InvalidArgument, "icon theme: invalid flags"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IconDirectoryType {
    Fixed,
    Scalable,
    Threshold,
    Unthemed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct IconDirectory {
    size: u32,
    scale: u32,
    minimum: u32,
    maximum: u32,
    threshold: u32,
    kind: IconDirectoryType,
}

impl IconDirectory {
    fn unthemed(size: u32) -> Self {
        Self {
            size,
            scale: DEFAULT_ICON_SCALE,
            minimum: size,
            maximum: size,
            threshold: DEFAULT_ICON_THRESHOLD,
            kind: IconDirectoryType::Unthemed,
        }
    }

    fn is_larger_than(&self, size: u32, scale: u32) -> bool {
        let target = u64::from(size) * u64::from(scale);
        let scaled = |v: u32| u64::from(v) * u64::from(self.scale);
        match self.kind {
            IconDirectoryType::Fixed | IconDirectoryType::Unthemed => size < self.size,
            IconDirectoryType::Scalable => target < scaled(self.minimum),
            IconDirectoryType::Threshold => {
                target < scaled(self.size).saturating_sub(scaled(self.threshold))
            }
        }
    }

    fn size_difference(&self, size: u32, scale: u32) -> u64 {
        let target = i64::from(size) * i64::from(scale);
        let scaled = |v: u32| i64::from(v) * i64::from(self.scale);
        let outside = |min: i64, max: i64| {
            if target < min {
                (min - target) as u64
            } else if target > max {
                (target - max) as u64
            } else {
                0
            }
        };
        match self.kind {
            IconDirectoryType::Fixed | IconDirectoryType::Unthemed => {
                target.abs_diff(scaled(self.size))
            }
            IconDirectoryType::Scalable => outside(scaled(self.minimum), scaled(self.maximum)),
            IconDirectoryType::Threshold => outside(
                scaled(self.size) - scaled(self.threshold),
                scaled(self.size) + scaled(self.threshold),
            ),
        }
    }
}

#[derive(Clone)]
enum IconAssetSource {
    Pixels(Arc<ImagePixels>),
    File(PathBuf),
    Resource(String),
    Bytes(Arc<[u8]>),
}

impl IconAssetSource {
    fn is_svg(&self) -> bool {
        match self {
            Self::File(file) => file.to_str().is_some_and(|f| f.ends_with(".svg")),
            Self::Resource(res) => res.ends_with(".svg"),
            Self::Bytes(bytes) => crate::svg::is_svg(bytes),
            Self::Pixels(_) => false,
        }
    }

    fn has_suffix(&self, suffix: &str) -> bool {
        match self {
            Self::File(file) => file.to_str().is_some_and(|f| f.ends_with(suffix)),
            Self::Resource(res) => res.ends_with(suffix),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct IconSymbolicColors {
    pub foreground: ProfiledColor,
    pub success: Option<ProfiledColor>,
    pub warning: Option<ProfiledColor>,
    pub error: Option<ProfiledColor>,
}

impl IconSymbolicColors {
    fn palette(&self) -> [ProfiledColor; 4] {
        let fallback = |color: Option<ProfiledColor>, default: [f64; 3]| {
            color.unwrap_or_else(|| {
                ProfiledColor::new(default, 1.0, RgbProfile::Srgb)
                    .expect("default symbolic palette color is in range")
            })
        };
        [
            self.foreground,
            fallback(self.success, SYMBOLIC_SUCCESS),
            fallback(self.warning, SYMBOLIC_WARNING),
            fallback(self.error, SYMBOLIC_ERROR),
        ]
    }

    pub(crate) fn svg_palette(&self) -> SvgSymbolicPalette {
        let rgba = |color: ProfiledColor| {
            let c = color.convert(RgbProfile::Srgb).color;
            let [r, g, b] = c.channels();
            [r, g, b, c.alpha()]
        };
        let [foreground, success, warning, error] = self.palette().map(rgba);
        SvgSymbolicPalette { foreground, success, warning, error }
    }
}

/// Symbolic PNG RGB encodes success/warning/error weights; the rest is foreground, alpha is coverage.
pub(crate) fn recolor_symbolic_pixels(
    pixels: &ImagePixels,
    colors: &IconSymbolicColors,
) -> Result<ImagePixels, ImageError> {
    let output_profile = colors.foreground.profile();
    let encoded = colors.palette().map(|color| {
        color
            .convert(output_profile)
            .color
            .channels()
            .map(|v| (v * f64::from(MAX_COLOR_CHANNEL)) as u32)
    });
    let alpha = (colors.foreground.alpha() * f64::from(MAX_COLOR_CHANNEL)) as u32;
    let mut surface = CpuSurface::new(pixels.dimensions(), RgbaPixel::TRANSPARENT)?;
    for y in 0..pixels.dimensions().height() {
        for x in 0..pixels.dimensions().width() {
            let src = pixels.surface().pixel(x, y).ok_or_else(|| {
                ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds")
            })?;
            if src.alpha == 0 {
                continue;
            }
            let sem = [u32::from(src.red), u32::from(src.green), u32::from(src.blue)];
            let sum: u32 = sem.into_iter().sum();
            if sum > MAX_COLOR_CHANNEL {
                return Err(ToolkitError::new(
                    ErrorDomain::Render,
                    ErrorKind::InvalidArgument,
                    "image: invalid source",
                ));
            }
            let weights = [MAX_COLOR_CHANNEL - sum, sem[0], sem[1], sem[2]];
            let ch: [u8; 3] = std::array::from_fn(|c| {
                (weights.into_iter().zip(encoded).map(|(w, col)| w * col[c]).sum::<u32>()
                    / MAX_COLOR_CHANNEL) as u8
            });
            surface.set_pixel(
                x,
                y,
                RgbaPixel::new(ch[0], ch[1], ch[2], (u32::from(src.alpha) * alpha / MAX_COLOR_CHANNEL) as u8),
            )?;
        }
    }
    Ok(ImagePixels::new(surface, output_profile))
}

fn read_limited(reader: impl Read, maximum: usize) -> Result<Vec<u8>, IconThemeError> {
    let mut bytes = Vec::new();
    reader.take((maximum as u64) + 1).read_to_end(&mut bytes)?;
    if bytes.len() > maximum { Err(err(ErrorKind::Io, "icon theme: file too large")) } else { Ok(bytes) }
}

fn read_bounded(filename: &Path, maximum: usize) -> Result<Vec<u8>, IconThemeError> {
    read_limited(std::fs::File::open(filename)?, maximum)
}

fn read_resource(provider: Option<&Rc<dyn ImageResourceProvider>>, resource: &str) -> Result<Vec<u8>, IconThemeError> {
    let provider = provider.ok_or_else(|| err(ErrorKind::NotFound, "icon theme: missing icon"))?;
    read_limited(provider.open(resource)?, MAX_ICON_THEME_SOURCE_BYTES)
}

#[derive(Clone, Default)]
struct IconFiles {
    symbolic_png: Option<IconAssetSource>,
    png: Option<IconAssetSource>,
    svg: Option<IconAssetSource>,
    xpm: Option<IconAssetSource>,
}

impl IconFiles {
    fn best(&self, allow_svg: bool) -> Option<&IconAssetSource> {
        self.symbolic_png
            .as_ref()
            .or(self.png.as_ref())
            .or(self.svg.as_ref().filter(|_| allow_svg))
            .or(self.xpm.as_ref())
    }

    fn has_any(&self) -> bool {
        self.best(true).is_some()
    }

    fn insert(&mut self, file: &str, source: IconAssetSource) -> bool {
        let slot = if file.ends_with(SYMBOLIC_PNG_SUFFIX) {
            &mut self.symbolic_png
        } else if file.ends_with(".png") {
            &mut self.png
        } else if file.ends_with(".svg") {
            &mut self.svg
        } else if file.ends_with(".xpm") {
            &mut self.xpm
        } else {
            return false;
        };
        slot.get_or_insert(source);
        true
    }
}

fn icon_base_name(file: &str) -> Option<&str> {
    if let Some(base) = file.strip_suffix(SYMBOLIC_PNG_SUFFIX) {
        return Some(base);
    }
    let base = file.rsplit_once('.')?.0;
    (!base.is_empty()).then_some(base)
}

struct ThemeDir {
    directory: IconDirectory,
    icons: BTreeMap<String, IconFiles>,
}

struct LoadedTheme {
    name: String,
    dirs: Vec<ThemeDir>,
}

#[derive(Default)]
struct UnthemedIcon {
    svg: Option<IconAssetSource>,
    other: Option<IconAssetSource>,
}

struct LoadedThemes {
    classic_dark: Option<bool>,
    // Reusing decoded cell icons avoids reopening a file to paint a selection.
    named: RefCell<Vec<(ImageIconRequest, Arc<ImagePixels>)>>,
    themes: Vec<LoadedTheme>,
    unthemed: BTreeMap<String, UnthemedIcon>,
    watched: Vec<(PathBuf, Option<SystemTime>)>,
    last_stat: Cell<Instant>,
}

impl LoadedThemes {
    fn changed(&self) -> bool {
        self.watched.iter().any(|(dir, time)| directory_time(dir) != *time)
    }
}

struct ThemeState {
    revision: u64,
    current_theme: Option<String>,
    screen: Option<GdkScreen>,
    paths: Vec<PathBuf>,
    resources: Vec<String>,
    resource_provider: Option<Rc<dyn ImageResourceProvider>>,
    loaded: Option<Rc<LoadedThemes>>,
}

struct ThemeInner {
    state: RefCell<ThemeState>,
    changed: Signal<u64>,
    emitting: Cell<bool>,
}

#[derive(Clone)]
pub struct IconTheme(Rc<ThemeInner>);

impl Default for IconTheme {
    fn default() -> Self {
        Self::new()
    }
}

struct Candidate {
    directory: IconDirectory,
    source: IconAssetSource,
}

impl IconTheme {
    pub fn new() -> Self {
        let paths = crate::settings::SettingsDirectories::from_environment().icon_search_path();
        Self(Rc::new(ThemeInner {
            state: RefCell::new(ThemeState {
                revision: 0,
                current_theme: None,
                screen: None,
                paths,
                resources: vec![DEFAULT_ICON_RESOURCE_PATH.to_owned()],
                resource_provider: None,
                loaded: None,
            }),
            changed: Signal::new(),
            emitting: Cell::new(false),
        }))
    }

    pub fn revision(&self) -> u64 { self.0.state.borrow().revision }
    pub(crate) fn same_theme(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    fn update(&self, mutate: impl FnOnce(&mut ThemeState)) -> Result<(), IconThemeError> {
        let (revision, was_loaded) = {
            let mut state = self.0.state.borrow_mut();
            mutate(&mut state);
            state.revision = state.revision.wrapping_add(1);
            (state.revision, state.loaded.take().is_some())
        };
        if was_loaded && !self.0.emitting.replace(true) {
            self.0.changed.emit(&revision);
            self.0.emitting.set(false);
        }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_changed(&u64) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
    }

    pub fn set_custom_theme(&self, theme: Option<&str>) -> Result<(), IconThemeError> {
        if let Some(theme) = theme { validate_name(theme)?; }
        if self.0.state.borrow().current_theme.as_deref() == theme { return Ok(()); }
        self.update(|state| state.current_theme = theme.map(str::to_owned))
    }

    pub fn current_theme(&self) -> Option<String> { self.0.state.borrow().current_theme.clone() }
    pub fn set_screen(&self, screen: Option<&GdkScreen>) -> Result<(), IconThemeError> {
        self.0.state.borrow_mut().screen = screen.cloned();
        Ok(())
    }
    pub fn screen(&self) -> Option<GdkScreen> { self.0.state.borrow().screen.clone() }
    pub fn get_search_path(&self) -> Vec<PathBuf> { self.0.state.borrow().paths.clone() }

    pub fn set_search_path(&self, paths: &[PathBuf]) -> Result<(), IconThemeError> {
        for value in paths { validate_path(value)?; }
        if self.0.state.borrow().paths == paths { return Ok(()); }
        self.update(|state| state.paths = paths.to_vec())
    }

    pub fn append_search_path(&self, value: &Path) -> Result<(), IconThemeError> {
        let mut paths = self.get_search_path();
        paths.push(value.to_owned());
        self.set_search_path(&paths)
    }

    pub fn add_resource_path(&self, value: &str) -> Result<(), IconThemeError> {
        if !value.starts_with('/') || value.contains('\0') {
            return Err(err(ErrorKind::InvalidText, "icon theme: invalid name"));
        }
        self.update(|state| state.resources.push(value.to_owned()))
    }

    pub fn resource_paths(&self) -> Vec<String> { self.0.state.borrow().resources.clone() }
    pub fn set_resource_provider(&self, provider: Option<Rc<dyn ImageResourceProvider>>) -> Result<(), IconThemeError> {
        self.update(|state| state.resource_provider = provider)
    }

    fn themes(&self) -> Rc<LoadedThemes> {
        let state = self.0.state.borrow();
        let classic_dark = state.current_theme.is_none().then(crate::theme::classic_dark);
        let current = state.loaded.clone();
        drop(state);
        if let Some(loaded) = &current && loaded.classic_dark == classic_dark {
            if loaded.last_stat.get().elapsed() <= RESCAN_INTERVAL {
                return loaded.clone();
            }
            if !loaded.changed() {
                loaded.last_stat.set(Instant::now());
                return loaded.clone();
            }
        }
        let loaded = Rc::new(load_themes(&self.0.state.borrow(), classic_dark));
        self.0.state.borrow_mut().loaded = Some(loaded.clone());
        if current.is_some() && !self.0.emitting.replace(true) {
            let revision = {
                let mut state = self.0.state.borrow_mut();
                state.revision = state.revision.wrapping_add(1);
                state.revision
            };
            self.0.changed.emit(&revision);
            self.0.emitting.set(false);
        }
        loaded
    }

    pub fn rescan_if_needed(&self) -> Result<bool, IconThemeError> {
        let Some(loaded) = self.0.state.borrow().loaded.clone() else {
            return Ok(false);
        };
        if !loaded.changed() {
            loaded.last_stat.set(Instant::now());
            return Ok(false);
        }
        self.update(|_| {})?;
        Ok(true)
    }

    fn theme_lookup(
        theme: &LoadedTheme,
        icon: &str,
        size: u32,
        scale: u32,
        allow_svg: bool,
    ) -> Option<Candidate> {
        let mut minimum = u64::MAX;
        let mut chosen: Option<Candidate> = None;
        let mut matched = false;
        let mut has_larger = false;
        for dir in &theme.dirs {
            let Some(source) = dir.icons.get(icon).and_then(|files| files.best(allow_svg)) else {
                continue;
            };
            let candidate = Candidate { directory: dir.directory, source: source.clone() };
            let difference = candidate.directory.size_difference(size, scale);
            if difference == 0 {
                if candidate.directory.kind == IconDirectoryType::Scalable {
                    if !matched {
                        return Some(candidate);
                    }
                } else {
                    let nominal = (u64::from(size) * u64::from(scale)).abs_diff(
                        u64::from(candidate.directory.size) * u64::from(candidate.directory.scale),
                    );
                    if !matched || nominal < minimum {
                        matched = true;
                        minimum = nominal;
                        chosen = Some(candidate);
                    }
                    if nominal == 0 {
                        return chosen;
                    }
                }
                continue;
            }
            if matched {
                continue;
            }
            let larger = candidate.directory.is_larger_than(size, scale);
            let better = if has_larger {
                difference < minimum && larger
            } else {
                difference < minimum || larger
            };
            if better {
                minimum = difference;
                chosen = Some(candidate);
                has_larger = has_larger || larger;
            }
        }
        chosen
    }

    fn real_choose(
        &self,
        names: &[String],
        size: u32,
        scale: u32,
        flags: IconLookupFlags,
    ) -> Option<IconInfo> {
        let loaded = self.themes();
        let allow_svg = !flags.no_svg;
        let mut found = names
            .first()
            .filter(|n| is_symbolic_name(n))
            .and_then(|first| {
                loaded.themes.iter().find_map(|t| Self::theme_lookup(t, first, size, scale, allow_svg))
            });
        if found.is_none() {
            found = loaded.themes.iter().find_map(|t| {
                names.iter().find_map(|icon| Self::theme_lookup(t, icon, size, scale, allow_svg))
            });
        }
        if found.is_none() {
            found = names.iter().find_map(|icon| {
                let unthemed = loaded.unthemed.get(icon)?;
                let other_is_xpm = unthemed.other.as_ref().is_none_or(|s| s.has_suffix(".xpm"));
                let source = match (&unthemed.svg, &unthemed.other) {
                    (Some(svg), _) if allow_svg && other_is_xpm => svg.clone(),
                    (_, Some(other)) => other.clone(),
                    _ => return None,
                };
                Some(Candidate { directory: IconDirectory::unthemed(size), source })
            });
        }
        let candidate = found?;
        let mut info = InfoData::new(candidate, size, scale, flags.force_size, self);
        if scale != DEFAULT_ICON_SCALE
            && !flags.force_size
            && info.directory.kind != IconDirectoryType::Scalable
        {
            if let Some(unscaled) = self.real_choose(names, size, DEFAULT_ICON_SCALE, flags) {
                info.unscaled_scale = f64::from(unscaled.0.directory.size) * f64::from(scale)
                    / (f64::from(info.directory.size) * f64::from(info.directory.scale));
            }
        }
        Some(IconInfo(Rc::new(info)))
    }

    fn choose_for_scale(
        &self,
        names: &[&str],
        size: u32,
        scale: u32,
        flags: IconLookupFlags,
    ) -> Result<Option<IconInfo>, IconThemeError> {
        validate_size_scale(size, scale)?;
        flags.validate()?;
        for value in names {
            validate_name(value)?;
        }
        let suffix = match flags.direction {
            Some(crate::icon_set::IconDirection::LeftToRight) => Some("-ltr"),
            Some(crate::icon_set::IconDirection::RightToLeft) => Some("-rtl"),
            _ => None,
        };
        let add = |list: &mut Vec<String>, value: String| {
            if let Some(suffix) = suffix {
                list.push(format!("{value}{suffix}"));
            }
            list.push(value);
        };
        let has_symbolic = names.iter().any(|n| is_symbolic_name(n));
        let has_regular = names.iter().any(|n| !is_symbolic_name(n));
        let mut expanded = Vec::new();
        if flags.force_regular && has_symbolic {
            for value in names {
                add(&mut expanded, value.strip_suffix(SYMBOLIC_SUFFIX).unwrap_or(value).to_owned());
            }
            for value in names.iter().filter(|n| is_symbolic_name(n)) {
                add(&mut expanded, (*value).to_owned());
            }
        } else if flags.force_symbolic && has_regular {
            for value in names {
                if is_symbolic_name(value) {
                    add(&mut expanded, (*value).to_owned());
                } else {
                    add(&mut expanded, format!("{value}{SYMBOLIC_SUFFIX}"));
                }
            }
            for value in names.iter().filter(|n| !is_symbolic_name(n)) {
                add(&mut expanded, (*value).to_owned());
            }
        } else {
            for value in names {
                add(&mut expanded, (*value).to_owned());
            }
        }
        let flags = IconLookupFlags { force_regular: false, force_symbolic: false, ..flags };
        Ok(self.real_choose(&expanded, size, scale, flags))
    }

    pub fn lookup_icon_for_scale(
        &self,
        icon_name: &str,
        size: u32,
        scale: u32,
        flags: IconLookupFlags,
    ) -> Result<Option<IconInfo>, IconThemeError> {
        validate_name(icon_name)?;
        if !flags.generic_fallback {
            return self.choose_for_scale(&[icon_name], size, scale, flags);
        }
        let symbolic = is_symbolic_name(icon_name);
        let base = icon_name.strip_suffix(SYMBOLIC_SUFFIX).unwrap_or(icon_name);
        let mut regular = vec![base.to_owned()];
        let mut shorter = base;
        while let Some((head, _)) = shorter.rsplit_once('-') {
            regular.push(head.to_owned());
            shorter = head;
        }
        let mut names = Vec::new();
        if symbolic {
            names.extend(regular.iter().map(|n| format!("{n}{SYMBOLIC_SUFFIX}")));
        }
        names.extend(regular);
        let refs: Vec<&str> = names.iter().map(String::as_str).filter(|n| !n.is_empty()).collect();
        self.choose_for_scale(&refs, size, scale, flags)
    }

    pub fn lookup_icon(
        &self,
        icon_name: &str,
        size: u32,
        flags: IconLookupFlags,
    ) -> Result<Option<IconInfo>, IconThemeError> {
        self.lookup_icon_for_scale(icon_name, size, DEFAULT_ICON_SCALE, flags)
    }

    fn lookup_gicon_for_scale(
        &self,
        icon: &ImageGicon,
        size: u32,
        scale: u32,
        flags: IconLookupFlags,
    ) -> Result<Option<IconInfo>, IconThemeError> {
        validate_size_scale(size, scale)?;
        flags.validate()?;
        let source = match icon {
            ImageGicon::Themed(names) => {
                let refs: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
                return self.choose_for_scale(&refs, size, scale, flags);
            }
            ImageGicon::File(file) => {
                validate_path(file)?;
                IconAssetSource::File(file.clone())
            }
            ImageGicon::Bytes { bytes, .. } => IconAssetSource::Bytes(bytes.clone()),
            ImageGicon::Custom(_) => {
                return Err(err(ErrorKind::Unsupported, "icon theme: unsupported format"));
            }
        };
        let candidate = Candidate { directory: IconDirectory::unthemed(size), source };
        Ok(Some(IconInfo(Rc::new(InfoData::new(candidate, size, scale, flags.force_size, self)))))
    }

    pub fn lookup_by_gicon(
        &self,
        icon: &ImageGicon,
        size: u32,
        flags: IconLookupFlags,
    ) -> Result<Option<IconInfo>, IconThemeError> {
        self.lookup_gicon_for_scale(icon, size, DEFAULT_ICON_SCALE, flags)
    }

    pub fn load_icon_for_scale(
        &self,
        icon_name: &str,
        size: u32,
        scale: u32,
        flags: IconLookupFlags,
    ) -> Result<Arc<ImagePixels>, IconThemeError> {
        let flags = IconLookupFlags { allow_builtin: true, ..flags };
        self.lookup_icon_for_scale(icon_name, size, scale, flags)?
            .ok_or_else(|| err(ErrorKind::NotFound, "icon theme: missing icon"))?
            .load_icon()
    }

    pub fn load_icon(
        &self,
        icon_name: &str,
        size: u32,
        flags: IconLookupFlags,
    ) -> Result<Arc<ImagePixels>, IconThemeError> {
        self.load_icon_for_scale(icon_name, size, DEFAULT_ICON_SCALE, flags)
    }

    pub fn has_icon(&self, icon_name: &str) -> bool {
        let loaded = self.themes();
        loaded.themes.iter().any(|theme| {
            theme.dirs.iter().any(|dir| dir.icons.get(icon_name).is_some_and(IconFiles::has_any))
        }) || loaded.unthemed.contains_key(icon_name)
    }

    pub fn get_icon_sizes(&self, icon_name: &str) -> Vec<i32> {
        let loaded = self.themes();
        let mut sizes = BTreeSet::new();
        for theme in &loaded.themes {
            for dir in &theme.dirs {
                if let Some(source) = dir.icons.get(icon_name).and_then(|files| files.best(true)) {
                    let size = if source.is_svg() { Some(-1) } else { i32::try_from(dir.directory.size).ok() };
                    sizes.extend(size);
                }
            }
        }
        sizes.into_iter().collect()
    }
}

fn load_themes(state: &ThemeState, classic_dark: Option<bool>) -> LoadedThemes {
    let mut loaded = LoadedThemes {
        classic_dark,
        named: RefCell::default(),
        themes: Vec::new(),
        unthemed: BTreeMap::new(),
        watched: Vec::new(),
        last_stat: Cell::new(Instant::now()),
    };
    let roots = [
        state.current_theme.as_deref(),
        (classic_dark == Some(true)).then_some("Yaru-dark"),
        classic_dark.map(|_| crate::settings::DEFAULT_ICON_THEME_NAME),
        Some(DEFAULT_THEME),
    ]
        .into_iter()
        .flatten()
        .chain([GNOME_THEME, FALLBACK_THEME]);
    for theme in roots {
        insert_theme(state, &mut loaded, theme);
    }
    for root in &state.paths {
        loaded.watched.push((root.clone(), directory_time(root)));
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        let mut files: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
            .collect();
        files.sort();
        for (file, full) in files {
            add_unthemed(&mut loaded.unthemed, &file, IconAssetSource::File(full));
        }
    }
    for resource in &state.resources {
        for file in resource_children(state, resource) {
            let full = format!("{}/{file}", resource.trim_end_matches('/'));
            add_unthemed(&mut loaded.unthemed, &file, IconAssetSource::Resource(full));
        }
    }
    loaded
}

fn add_unthemed(unthemed: &mut BTreeMap<String, UnthemedIcon>, file: &str, source: IconAssetSource) {
    let mut files = IconFiles::default();
    if !files.insert(file, source.clone()) {
        return;
    }
    let Some(base) = icon_base_name(file).filter(|b| validate_name(b).is_ok()) else {
        return;
    };
    let entry = unthemed.entry(base.to_owned()).or_default();
    if files.svg.is_some() {
        entry.svg.get_or_insert(source);
    } else if entry
        .other
        .as_ref()
        .is_none_or(|old| old.has_suffix(".xpm") && !file.ends_with(".xpm"))
    {
        entry.other = Some(source);
    }
}

fn resource_children(state: &ThemeState, resource: &str) -> Vec<String> {
    let Some(provider) = &state.resource_provider else {
        return Vec::new();
    };
    let mut children = provider.enumerate_children(resource.trim_end_matches('/')).unwrap_or_default();
    children.retain(|child| !child.ends_with('/') && validate_name(child).is_ok());
    children
}

fn insert_theme(state: &ThemeState, loaded: &mut LoadedThemes, theme: &str) {
    if loaded.themes.len() >= MAX_THEME_COUNT
        || loaded.themes.iter().any(|old| old.name == theme)
        || validate_name(theme).is_err()
    {
        return;
    }
    for root in &state.paths {
        let base = root.join(theme);
        loaded.watched.push((base.clone(), directory_time(&base)));
    }
    let index = state.paths.iter().find_map(|root| {
        let bytes = read_bounded(&root.join(theme).join("index.theme"), MAX_ICON_THEME_INDEX_BYTES);
        String::from_utf8(bytes.ok()?).ok()
    });
    let index = match index {
        Some(index) => index,
        None if theme == FALLBACK_THEME => BUILTIN_HICOLOR_INDEX.to_owned(),
        None => return,
    };
    let groups = parse_index(&index);
    let header = groups.get("Icon Theme");
    let list = |key: &str| {
        header
            .and_then(|h| h.get(key))
            .map(|v| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let mut dirs = Vec::new();
    for subdir in list("Directories").into_iter().chain(list("ScaledDirectories")) {
        theme_subdir_load(state, theme, &groups, &subdir, &mut dirs);
    }
    loaded.themes.push(LoadedTheme { name: theme.to_owned(), dirs });
    for parent in list("Inherits") {
        insert_theme(state, loaded, &parent);
    }
}

fn theme_subdir_load(
    state: &ThemeState,
    theme: &str,
    groups: &BTreeMap<String, BTreeMap<String, String>>,
    subdir: &str,
    dirs: &mut Vec<ThemeDir>,
) {
    if Path::new(subdir).components().any(|part| !matches!(part, Component::Normal(_))) {
        return;
    }
    let Some(directory) = groups.get(subdir).and_then(parse_directory) else {
        return;
    };
    for root in &state.paths {
        let Ok(entries) = std::fs::read_dir(root.join(theme).join(subdir)) else { continue };
        let mut icons = BTreeMap::new();
        for entry in entries.filter_map(Result::ok) {
            if let Ok(file) = entry.file_name().into_string() {
                add_theme_file(&mut icons, &file, IconAssetSource::File(entry.path()));
            }
        }
        dirs.push(ThemeDir { directory, icons });
    }
    if theme != FALLBACK_THEME {
        return;
    }
    for resource in &state.resources {
        let full = format!("{}/{subdir}", resource.trim_end_matches('/'));
        let mut icons = BTreeMap::new();
        for file in resource_children(state, &full) {
            add_theme_file(&mut icons, &file, IconAssetSource::Resource(format!("{full}/{file}")));
        }
        if resource == DEFAULT_ICON_RESOURCE_PATH {
            if let Some((_, size)) = LIBRARY_MISSING_IMAGE_DIRS.iter().find(|(lib, _)| *lib == subdir) {
                if let Ok(pixels) = missing_image_pixels(*size) {
                    icons.entry(MISSING_IMAGE_ICON.to_owned()).or_default().png.get_or_insert(IconAssetSource::Pixels(pixels));
                }
            }
        }
        dirs.push(ThemeDir { directory, icons });
    }
}

fn add_theme_file(icons: &mut BTreeMap<String, IconFiles>, file: &str, source: IconAssetSource) {
    let Some(base) = icon_base_name(file).filter(|b| validate_name(b).is_ok()) else {
        return;
    };
    let mut files = icons.remove(base).unwrap_or_default();
    files.insert(file, source);
    if files.has_any() {
        icons.insert(base.to_owned(), files);
    }
}

fn parse_directory(group: &BTreeMap<String, String>) -> Option<IconDirectory> {
    let number = |key: &str, default: Option<u32>| match group.get(key) {
        Some(value) => value.parse().ok(),
        None => default,
    };
    let size = number("Size", None).filter(|s| *s > 0)?;
    let dir = IconDirectory {
        size,
        scale: number("Scale", Some(DEFAULT_ICON_SCALE))?.max(DEFAULT_ICON_SCALE),
        minimum: number("MinSize", Some(size))?,
        maximum: number("MaxSize", Some(size))?,
        threshold: number("Threshold", Some(DEFAULT_ICON_THRESHOLD))?,
        kind: match group.get("Type").map(String::as_str) {
            Some("Fixed") => IconDirectoryType::Fixed,
            Some("Scalable") => IconDirectoryType::Scalable,
            _ => IconDirectoryType::Threshold,
        },
    };
    if dir.size == 0 || dir.scale == 0 || dir.minimum > dir.maximum || dir.size.checked_mul(dir.scale).is_none() {
        None
    } else {
        Some(dir)
    }
}

fn missing_image_pixels(side: u32) -> Result<Arc<ImagePixels>, IconThemeError> {
    let dimensions = crate::geometry::PixelDimensions::new(side, side)?;
    let mut surface = CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT)?;
    let stroke = (side / 8).max(1);
    let inset = side / 4;
    for y in 0..side {
        for x in 0..side {
            let border = x < stroke || y < stroke || x >= side - stroke || y >= side - stroke;
            let inside = x >= inset && y >= inset && x < side - inset && y < side - inset;
            let diagonal = x.abs_diff(y) < stroke || (x + y).abs_diff(side - 1) < stroke;
            let pixel = if inside && diagonal {
                MISSING_IMAGE_CROSS
            } else if border {
                MISSING_IMAGE_BORDER
            } else {
                MISSING_IMAGE_PAPER
            };
            surface.set_pixel(x, y, pixel)?;
        }
    }
    Ok(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)))
}

fn theme_error(error: IconThemeError) -> ImageError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::Style, format!("image: theme: {:?}", Box::new(error)))
}

impl IconTheme {
    fn load_request(&self, request: &ImageIconRequest, scale: u32, force_size: bool) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let side = request.width.min(request.height);
        let flags = IconLookupFlags { force_size, allow_builtin: true, generic_fallback: request.use_fallback, ..Default::default() };
        let info = match &request.icon {
            ImageIcon::Name(name) => self.lookup_icon_for_scale(name, side, scale, flags),
            ImageIcon::Gicon(icon) => self.lookup_gicon_for_scale(icon, side, scale, flags),
        }.map_err(theme_error)?;
        let Some(info) = info else { return Ok(None) };
        let pixels = match &request.symbolic {
            Some(colors) => info.load_symbolic(colors).map(|(p, _)| p),
            None => info.load_icon(),
        };
        pixels.map(Some).map_err(theme_error)
    }
}

impl ImageIconProvider for IconTheme {
    fn available_icon_sizes(&self, name: &str) -> Result<Vec<i32>, ImageError> { Ok(self.get_icon_sizes(name)) }

    fn load_icon_names(&self, request: &crate::icon_set::IconNameRequest<'_>) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let flags = IconLookupFlags { allow_builtin: request.allow_builtin, ..Default::default() };
        let info = self.choose_for_scale(request.names, request.logical_size, request.scale, flags).map_err(theme_error)?;
        info.map(|info| info.load_icon().map_err(theme_error)).transpose()
    }

    fn load_for_scale(&self, request: &ImageIconRequest, scale: crate::scaling::ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if scale == crate::scaling::ScaleFactor::default() { return self.load(request); }
        let integer = scale.numerator().div_ceil(scale.denominator()).max(1);
        let Some(pixels) = self.load_request(request, integer, true)? else { return Ok(None) };
        let dims = crate::image::scaled_icon_dimensions(crate::geometry::PixelDimensions::new(request.width, request.height)?, scale)?;
        crate::image::scale_icon_pixels(pixels, dims.width(), dims.height()).map(Some)
    }

    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if !matches!(request.icon, ImageIcon::Name(_)) || request.width.max(request.height) > 192 {
            return self.load_request(request, DEFAULT_ICON_SCALE, request.force_size);
        }
        // The cache belongs to this directory snapshot. A theme change or
        // directory rescan retires it together with the lookup tables.
        let loaded = self.themes();
        if let Some((_, icon)) = loaded.named.borrow().iter().find(|(key, _)| key == request) {
            return Ok(Some(icon.clone()));
        }
        let icon = self.load_request(request, DEFAULT_ICON_SCALE, request.force_size)?;
        if let Some(pixels) = &icon && pixels.dimensions().width().max(pixels.dimensions().height()) <= 192 {
            let mut cache = loaded.named.borrow_mut();
            if cache.len() == 32 { cache.remove(0); }
            cache.push((request.clone(), pixels.clone()));
        }
        Ok(icon)
    }
}

#[derive(Clone, Copy)]
enum LoadPlan {
    Svg { side: u32 },
    Raster { scale: Option<f64>, target: u32, clamp: bool },
}

enum LoadSource {
    Pixels(Arc<ImagePixels>),
    File(PathBuf),
    Bytes(Arc<[u8]>),
}

struct LoadJob {
    source: LoadSource,
    plan: LoadPlan,
    symbolic: Option<IconSymbolicColors>,
}

fn fit_square(width: f64, height: f64, side: u32) -> (u32, u32) {
    let natural = |v: f64| ((v + ROUNDING_HALF).floor() as u32).max(1);
    let (w, h, s) = (f64::from(natural(width)), f64::from(natural(height)), f64::from(side));
    let (fw, fh) = if h * s > w * s {
        (ROUNDING_HALF + w * s / h, s)
    } else {
        (s, ROUNDING_HALF + h * s / w)
    };
    ((fw as u32).max(1), (fh as u32).max(1))
}

impl LoadJob {
    fn bytes(&self) -> Result<Arc<[u8]>, IconThemeError> {
        match &self.source {
            LoadSource::Bytes(bytes) => Ok(bytes.clone()),
            LoadSource::File(file) => read_bounded(file, MAX_ICON_THEME_SOURCE_BYTES).map(Arc::from),
            LoadSource::Pixels(_) => Err(err(ErrorKind::InvalidGeometry, "icon theme: invalid size")),
        }
    }

    fn run(self) -> Result<Arc<ImagePixels>, IconThemeError> {
        if let LoadPlan::Svg { side } = self.plan {
            if !matches!(self.source, LoadSource::Pixels(_)) {
                let bytes = self.bytes()?;
                let doc = SvgDocument::parse(&bytes)?;
                let (w, h) = doc.intrinsic_size();
                let (w, h) = fit_square(w, h, side);
                let palette = self.symbolic.as_ref().map(IconSymbolicColors::svg_palette);
                return Ok(Arc::new(doc.render(w, h, palette.as_ref())?));
            }
        }
        let pixels = match &self.source {
            LoadSource::Pixels(pixels) => pixels.clone(),
            _ => crate::image::decode_image_bytes(&self.bytes()?, crate::png::PngDecodeOptions::pixbuf()).map_err(IconThemeError::from)?,
        };
        let pixels = scale_planned(pixels, self.plan)?;
        match &self.symbolic {
            Some(colors) => recolor_symbolic_pixels(&pixels, colors)
                .map(Arc::new)
                .map_err(|_| err(ErrorKind::Unsupported, "icon theme: unsupported symbolic")),
            None => Ok(pixels),
        }
    }
}

fn scale_planned(pixels: Arc<ImagePixels>, plan: LoadPlan) -> Result<Arc<ImagePixels>, IconThemeError> {
    let LoadPlan::Raster { scale, target, clamp } = plan else { return Ok(pixels) };
    let dims = pixels.dimensions();
    let factor = scale.unwrap_or_else(|| {
        let factor = f64::from(target) / f64::from(dims.width().max(dims.height()));
        if clamp { factor.min(1.0) } else { factor }
    });
    if factor == 1.0 {
        return Ok(pixels);
    }
    let side = |v: u32| ((ROUNDING_HALF + factor * f64::from(v)) as u32).max(1);
    crate::image::scale_icon_pixels(pixels, side(dims.width()), side(dims.height()))
        .map_err(|_| err(ErrorKind::InvalidGeometry, "icon theme: invalid size"))
}

struct InfoData {
    source: IconAssetSource,
    svg: bool,
    directory: IconDirectory,
    desired_size: u32,
    desired_scale: u32,
    forced_size: bool,
    unscaled_scale: f64,
    resources: Option<Rc<dyn ImageResourceProvider>>,
    loaded: RefCell<Option<Arc<ImagePixels>>>,
}

impl InfoData {
    fn new(candidate: Candidate, size: u32, scale: u32, forced_size: bool, theme: &IconTheme) -> Self {
        Self {
            svg: candidate.source.is_svg(),
            source: candidate.source,
            directory: candidate.directory,
            desired_size: size,
            desired_scale: scale,
            forced_size,
            unscaled_scale: 1.0,
            resources: theme.0.state.borrow().resource_provider.clone(),
            loaded: RefCell::new(None),
        }
    }

    fn plan(&self) -> LoadPlan {
        let target = self.desired_size.saturating_mul(self.desired_scale);
        let dir = &self.directory;
        let scale = if self.forced_size || dir.kind == IconDirectoryType::Unthemed {
            None
        } else if dir.kind == IconDirectoryType::Scalable {
            let s = if self.svg { self.desired_scale } else { dir.scale };
            Some(if target < dir.minimum.saturating_mul(s) {
                f64::from(dir.minimum) / f64::from(dir.size)
            } else if target > dir.maximum.saturating_mul(s) {
                f64::from(dir.maximum) / f64::from(dir.size)
            } else {
                f64::from(target) / (f64::from(dir.size) * f64::from(s))
            })
        } else {
            Some(self.unscaled_scale)
        };
        if self.svg {
            let side = match scale {
                None => target,
                Some(factor) => {
                    let s = if dir.kind == IconDirectoryType::Scalable { self.desired_scale } else { dir.scale };
                    (f64::from(dir.size) * f64::from(s) * factor) as u32
                }
            };
            return LoadPlan::Svg { side: side.max(1) };
        }
        LoadPlan::Raster { scale, target, clamp: dir.kind == IconDirectoryType::Unthemed && !self.forced_size }
    }

    fn job(&self, symbolic: Option<&IconSymbolicColors>) -> Result<LoadJob, IconThemeError> {
        let source = match &self.source {
            IconAssetSource::Pixels(p) => LoadSource::Pixels(p.clone()),
            IconAssetSource::File(f) => LoadSource::File(f.clone()),
            IconAssetSource::Bytes(b) => LoadSource::Bytes(b.clone()),
            IconAssetSource::Resource(r) => LoadSource::Bytes(Arc::from(read_resource(self.resources.as_ref(), r)?)),
        };
        Ok(LoadJob { source, plan: self.plan(), symbolic: symbolic.cloned() })
    }

    fn load(&self, symbolic: Option<&IconSymbolicColors>) -> Result<Arc<ImagePixels>, IconThemeError> {
        if symbolic.is_none() {
            if let Some(pixels) = self.loaded.borrow().clone() {
                return Ok(pixels);
            }
        }
        let pixels = self.job(symbolic)?.run()?;
        if symbolic.is_none() {
            self.loaded.replace(Some(pixels.clone()));
        }
        Ok(pixels)
    }
}

#[derive(Clone)]
pub struct IconInfo(Rc<InfoData>);

impl IconInfo {
    pub fn get_base_size(&self) -> u32 { self.0.directory.size }
    pub fn get_base_scale(&self) -> u32 { self.0.directory.scale }
    pub fn get_filename(&self) -> Option<PathBuf> {
        match &self.0.source {
            IconAssetSource::File(path) => Some(path.clone()),
            IconAssetSource::Resource(resource) => Some(PathBuf::from(resource)),
            _ => None,
        }
    }

    pub fn is_symbolic(&self) -> bool {
        let name = match &self.0.source {
            IconAssetSource::File(file) => file.file_name().and_then(|n| n.to_str()),
            IconAssetSource::Resource(res) => res.rsplit('/').next(),
            _ => None,
        };
        name.is_some_and(|n| ["-symbolic.svg", "-symbolic-ltr.svg", "-symbolic-rtl.svg", SYMBOLIC_PNG_SUFFIX].iter().any(|s| n.ends_with(s)))
    }

    pub fn load_icon(&self) -> Result<Arc<ImagePixels>, IconThemeError> { self.0.load(None) }
    pub fn load_symbolic(&self, colors: &IconSymbolicColors) -> Result<(Arc<ImagePixels>, bool), IconThemeError> {
        let symbolic = self.is_symbolic();
        Ok((self.0.load(symbolic.then_some(colors))?, symbolic))
    }

    pub fn load_icon_async(&self, context: &MainContext) -> IconLoadFuture {
        let state = Arc::new(Mutex::new(AsyncResult::default()));
        if let Some(pixels) = self.0.loaded.borrow().clone() {
            let dest = state.clone();
            context.post(move || complete(&dest, Ok(pixels)));
            return IconLoadFuture { info: self.clone(), state, was_symbolic: false };
        }
        match self.0.job(None) {
            Ok(job) => {
                let dest = state.clone();
                if crate::concurrency::submit_io(move || complete(&dest, job.run())).is_err() {
                    let info = self.clone();
                    let dest = state.clone();
                    context.post(move || complete(&dest, info.0.load(None)));
                }
            }
            Err(error) => complete(&state, Err(error)),
        }
        IconLoadFuture { info: self.clone(), state, was_symbolic: false }
    }
}

#[derive(Default)]
struct AsyncResult {
    outcome: Option<Result<Arc<ImagePixels>, IconThemeError>>,
    waker: Option<Waker>,
}

fn complete(state: &Mutex<AsyncResult>, outcome: Result<Arc<ImagePixels>, IconThemeError>) {
    let waker = {
        let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
        guard.outcome = Some(outcome);
        guard.waker.take()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
}

pub struct IconLoadFuture {
    info: IconInfo,
    state: Arc<Mutex<AsyncResult>>,
    was_symbolic: bool,
}

impl IconLoadFuture {
    pub fn take_result(&mut self) -> Option<Result<(Arc<ImagePixels>, bool), IconThemeError>> {
        let result = self.state.lock().unwrap_or_else(|p| p.into_inner()).outcome.take()?;
        Some(result.map(|pixels| {
            if !self.was_symbolic {
                self.info.0.loaded.replace(Some(pixels.clone()));
            }
            (pixels, self.was_symbolic)
        }))
    }
}

impl Future for IconLoadFuture {
    type Output = Result<(Arc<ImagePixels>, bool), IconThemeError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).waker = Some(context.waker().clone());
        match self.take_result() {
            Some(result) => Poll::Ready(result),
            None => Poll::Pending,
        }
    }
}

fn parse_index(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut groups = BTreeMap::<String, BTreeMap<String, String>>::new();
    let mut current: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(group) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            groups.entry(group.to_owned()).or_default();
            current = Some(group.to_owned());
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            if let Some(group) = current.as_ref().and_then(|g| groups.get_mut(g)) {
                group.entry(key.trim().to_owned()).or_insert_with(|| value.trim().to_owned());
            }
        }
    }
    groups
}
