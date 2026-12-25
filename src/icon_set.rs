//! Module: hex_toolkit.icon_set
//! Purpose: Semantic icon sizes, named lookup requests, and CSS pixel icon effects.
//! Created: 2026-10-25
//! Architecture: Explicit size registries replace ambient GTK globals; CSS icon effects
//! follow pixman 0.44.2 byte-premultiplied color-dodge and dim blending (Red Hat, Inc.,
//! Soren Sandmann Pedersen and SuSE; notices in reference/pixman-icon-effects-LICENSE.txt).

use crate::css::CssIconEffect;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::image::{ImageError, ImagePixels};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

const ICON_NATURAL_SIZE: i32 = -1;
const ICON_DIM_OPACITY: f64 = 0.5;
const ICON_HIGHLIGHT_GRAY: f64 = 0.1;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct IconSize(pub i32);

impl IconSize {
    pub const NATURAL: Self = Self(ICON_NATURAL_SIZE);
    pub const INVALID: Self = Self(0);
    pub const MENU: Self = Self(1);
    pub const SMALL_TOOLBAR: Self = Self(2);
    pub const LARGE_TOOLBAR: Self = Self(3);
    pub const BUTTON: Self = Self(4);
    pub const DRAG_AND_DROP: Self = Self(5);
    pub const DND: Self = Self(5);
    pub const DIALOG: Self = Self(6);
}

#[derive(Clone, Debug)]
struct RegisteredSize {
    name: String,
    width: i32,
    height: i32,
}

/// IDs retain insertion order. Aliases resolve to the same ID; primary names and
/// dimensions remain stable. Per-desktop size overrides require a separate policy.
#[derive(Clone)]
pub struct IconSizes(Rc<RefCell<SizeRegistry>>);

struct SizeRegistry {
    sizes: Vec<RegisteredSize>,
    names: BTreeMap<String, IconSize>,
}

impl Default for IconSizes {
    fn default() -> Self {
        Self::new()
    }
}

impl IconSizes {
    pub fn new() -> Self {
        let sizes = Self(Rc::new(RefCell::new(SizeRegistry {
            sizes: Vec::new(),
            names: BTreeMap::new(),
        })));
        for (name, side) in [
            ("gtk-menu", 16),
            ("gtk-small-toolbar", 16),
            ("gtk-large-toolbar", 24),
            ("gtk-button", 16),
            ("gtk-dnd", 32),
            ("gtk-dialog", 48),
        ] {
            sizes.register(name, side, side).expect("builtin icon size");
        }
        sizes
    }

    fn entry<R>(&self, size: IconSize, read: impl FnOnce(&RegisteredSize) -> R) -> Option<R> {
        let index = usize::try_from(size.0.checked_sub(1)?).ok()?;
        self.0.borrow().sizes.get(index).map(read)
    }

    pub fn from_name(&self, name: &str) -> IconSize {
        let registry = self.0.borrow();
        registry
            .names
            .get(name)
            .copied()
            .unwrap_or(IconSize::INVALID)
    }

    pub fn get_name(&self, size: IconSize) -> Option<String> {
        self.entry(size, |size| size.name.clone())
    }

    pub fn lookup(&self, size: IconSize) -> Option<(i32, i32)> {
        self.entry(size, |size| (size.width, size.height))
    }

    pub fn lookup_for_settings(&self, size: IconSize) -> Option<(i32, i32)> {
        self.lookup(size)
    }

    pub fn register(&self, name: &str, width: i32, height: i32) -> Result<IconSize, ToolkitError> {
        validate_name(name)?;
        if width <= 0 || height <= 0 {
            return Err(ToolkitError::new(
                ErrorDomain::Style,
                ErrorKind::InvalidGeometry,
                "icon data: invalid size",
            ));
        }
        let mut registry = self.0.borrow_mut();
        if registry.names.contains_key(name) {
            return Err(ToolkitError::new(
                ErrorDomain::Style,
                ErrorKind::AlreadyAttached,
                "icon data: duplicate name",
            ));
        }
        let size = IconSize(registry.sizes.len() as i32 + 1);
        registry.sizes.push(RegisteredSize {
            name: name.to_owned(),
            width,
            height,
        });
        registry.names.insert(name.to_owned(), size);
        Ok(size)
    }

    pub fn register_alias(&self, alias: &str, size: IconSize) -> Result<(), ToolkitError> {
        validate_name(alias)?;
        if self.lookup(size).is_none() {
            return Err(ToolkitError::new(
                ErrorDomain::Style,
                ErrorKind::NotFound,
                "icon data: unknown size",
            ));
        }
        let mut registry = self.0.borrow_mut();
        match registry.names.get(alias) {
            Some(known) if *known == size => Ok(()),
            Some(_) => Err(ToolkitError::new(
                ErrorDomain::Style,
                ErrorKind::AlreadyAttached,
                "icon data: duplicate name",
            )),
            None => {
                registry.names.insert(alias.to_owned(), size);
                Ok(())
            }
        }
    }

    pub fn all_sizes(&self) -> Vec<IconSize> {
        (1..=self.0.borrow().sizes.len())
            .map(|index| IconSize(index as i32))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum IconDirection {
    #[default]
    None,
    LeftToRight,
    RightToLeft,
}

#[derive(Clone, Copy, Debug)]
pub struct IconNameRequest<'a> {
    pub names: &'a [&'a str],
    pub semantic_size: IconSize,
    pub logical_size: u32,
    pub scale: u32,
    pub allow_builtin: bool,
}

// GTK effects use byte-premultiplied Cairo storage. Highlight follows pixman0.44.2's
// single-precision color-dodge path; solid gray keeps Cairo's 16-bit quantization.
pub(crate) fn apply_icon_effect(
    pixels: Arc<ImagePixels>,
    effect: CssIconEffect,
) -> Result<Arc<ImagePixels>, ToolkitError> {
    if effect == CssIconEffect::None {
        return Ok(pixels);
    }
    let mut surface = pixels.surface().clone();
    let dimensions = surface.dimensions();
    let rgba = pixels.has_alpha();
    let gray = (ICON_HIGHLIGHT_GRAY * f64::from(u16::MAX) + 0.5) as u16;
    let gray = f32::from(gray) * (1.0 / f32::from(u16::MAX));
    let dim_mask = (ICON_DIM_OPACITY * f64::from(u16::MAX) + 0.5) as u16;
    let dim_keep = u8::MAX - (dim_mask >> u8::BITS) as u8;
    for y in 0..dimensions.height() {
        for x in 0..dimensions.width() {
            let pixel = surface.pixel(x, y).ok_or(ToolkitError::new(
                ErrorDomain::Style,
                ErrorKind::InvalidGeometry,
                "icon render: invalid size",
            ))?;
            let premultiplied = [pixel.red, pixel.green, pixel.blue]
                .map(|channel| crate::gdk_cairo::premultiplied_channel(channel, pixel.alpha) as u8);
            let (channels, alpha) = match effect {
                CssIconEffect::None => unreachable!("effect-free sources return before copying"),
                CssIconEffect::Dim => (
                    premultiplied.map(|channel| {
                        crate::gdk_cairo::premultiplied_channel(channel, dim_keep) as u8
                    }),
                    if rgba {
                        crate::gdk_cairo::premultiplied_channel(pixel.alpha, dim_keep) as u8
                    } else {
                        u8::MAX
                    },
                ),
                CssIconEffect::Highlight => {
                    let da = f32::from(pixel.alpha) * (1.0 / f32::from(u8::MAX));
                    let sa = da;
                    let s = gray * sa;
                    let channels = premultiplied.map(|channel| {
                        let d = f32::from(channel) * (1.0 / f32::from(u8::MAX));
                        let outside = (1.0 - sa) * d + (1.0 - da) * s;
                        let blended = if d.abs() < f32::MIN_POSITIVE {
                            0.0
                        } else if d * sa >= sa * da - s * da || (sa - s).abs() < f32::MIN_POSITIVE {
                            sa * da
                        } else {
                            sa * sa * d / (sa - s)
                        };
                        icon_effect_float_byte(outside + blended)
                    });
                    let alpha = if rgba {
                        icon_effect_float_byte(da + sa - da * sa)
                    } else {
                        u8::MAX
                    };
                    (channels, alpha)
                }
            };
            let channels =
                channels.map(|channel| crate::gdk_cairo::unpremultiplied_channel(channel, alpha));
            surface
                .set_pixel(
                    x,
                    y,
                    crate::surface::RgbaPixel::new(channels[0], channels[1], channels[2], alpha),
                )
                .map_err(ImageError::from)
                .map_err(|err| {
                    ToolkitError::message(
                        ErrorDomain::Style,
                        ErrorKind::Render,
                        format!("icon render: image: {err:?}"),
                    )
                })?;
        }
    }
    let result = ImagePixels::new_with_channels(surface, pixels.profile(), pixels.channels())
        .map_err(ImageError::from)
        .map_err(|err| {
            ToolkitError::message(
                ErrorDomain::Style,
                ErrorKind::Render,
                format!("icon render: image: {err:?}"),
            )
        })?;
    Ok(Arc::new(result))
}

fn icon_effect_float_byte(value: f32) -> u8 {
    let value = (value.clamp(0.0, 1.0) * (u32::from(u8::MAX) + 1) as f32) as u32;
    (value - (value >> u8::BITS)) as u8
}

fn validate_name(name: &str) -> Result<(), ToolkitError> {
    if name.contains('\0') {
        return Err(ToolkitError::new(
            ErrorDomain::Style,
            ErrorKind::InvalidText,
            "icon data: invalid name",
        ));
    }
    Ok(())
}
