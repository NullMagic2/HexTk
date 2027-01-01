//! A row of native ColorSwatches with a custom color action.
use super::*;
use crate::image::ImageSnapshot;
use crate::theme::{ThemeColor, current_theme};
use crate::widget::{ButtonClass, WidgetDrawContext};
use crate::widget_layout::WidgetLayoutDirection;
use std::sync::Arc;

/// Physical side of the preset colors occupied by the custom color button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlusPosition {
    Left,
    #[default]
    Right,
}

#[derive(Clone)]
pub struct ColorPalette(Rc<PaletteInner>);
struct PaletteInner {
    body: WidgetBox,
    plus: WidgetBoxChildId,
    plus_position: Cell<PlusPosition>,
    colors: Vec<ColorSwatch>,
    selected: Cell<usize>,
    add: Button,
    add_face: Rc<AddFace>,
    dialog: RefCell<Option<ColorChooserDialog>>,
}

impl WidgetObject for ColorPalette {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.0.body.show_all_children()
    }
}

impl ColorPalette {
    pub fn new(colors: &[(&str, GdkRgba)]) -> Result<Self, ToolkitError> {
        Self::with_swatch_size(colors, 40)
    }

    /// Use the same hit area for the preset colors and the + button.
    pub fn with_swatch_size(colors: &[(&str, GdkRgba)], size: u32) -> Result<Self, ToolkitError> {
        if colors.is_empty() {
            return Err(err_color());
        }
        let body = WidgetBox::new(BoxOrientation::Horizontal, SWATCH_GAP);
        let mut swatches = Vec::with_capacity(colors.len());
        for &(name, c) in colors {
            let sw = ColorSwatch::with_size(c, size)?;
            set_a11y_name(&sw.widget(), name)?;
            sw.widget().set_tooltip_text(Some(name))?;
            body.pack_start(OwnedWidget::new(sw.clone()), false, true, 0)?;
            swatches.push(sw);
        }
        let (add, add_face) = Self::add_button("Choose color", size)?;
        let plus = body.pack_start(OwnedWidget::new(add.clone()), false, true, 0)?;
        swatches[0].set_selected(true)?;
        let palette = Self(Rc::new(PaletteInner {
            body,
            plus,
            plus_position: Cell::default(),
            colors: swatches,
            selected: Cell::new(0),
            add,
            add_face,
            dialog: RefCell::default(),
        }));
        for (i, sw) in palette.0.colors.iter().enumerate() {
            let weak = Rc::downgrade(&palette.0);
            sw.connect_selected(move |_| {
                if let Some(p) = weak.upgrade() {
                    let _ = ColorPalette(p).select(i);
                }
            });
            let weak = Rc::downgrade(&palette.0);
            sw.widget()
                .connect_specific_event(WidgetEventKind::KeyPress, move |ev| {
                    let Some(p) = weak.upgrade() else {
                        return false;
                    };
                    let rtl = p.body.widget().direction() == WidgetLayoutDirection::RightToLeft;
                    let forward = match key_name(&ev.event).as_deref() {
                        Some("Left" | "KP_Left") => rtl,
                        Some("Right" | "KP_Right") => !rtl,
                        _ => return false,
                    };
                    let step = if forward { 1 } else { -1 };
                    let next = (i as isize + step).rem_euclid(p.colors.len() as isize) as usize;
                    let _ = p.colors[next].widget().grab_focus();
                    ColorPalette(p).select(next).is_ok()
                })?;
        }
        let weak = Rc::downgrade(&palette.0);
        palette.0.add.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                let _ = ColorPalette(p).open_editor();
            }
        })?;
        let weak = Rc::downgrade(&palette.0);
        palette.widget().connect_direction_changed(move |_| {
            if let Some(p) = weak.upgrade() {
                let _ = ColorPalette(p).place_plus();
            }
        })?;
        palette.place_plus()?;
        Ok(palette)
    }

    pub fn widget(&self) -> WidgetState {
        self.0.body.widget()
    }
    pub fn shape(&self) -> SwatchShape {
        self.0.add_face.shape.get()
    }

    /// Preserve the selection and layout when switching outlines.
    pub fn set_shape(&self, shape: SwatchShape) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.add_face.shape.replace(shape) != shape {
            for sw in &self.0.colors {
                sw.set_group_shape(shape);
            }
            self.widget().queue_draw()?;
        }
        Ok(())
    }

    pub fn plus_position(&self) -> PlusPosition {
        self.0.plus_position.get()
    }

    /// Move the existing button without changing preset indices or the selected color.
    pub fn set_plus_position(&self, position: PlusPosition) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.plus_position.replace(position) != position {
            self.place_plus()?;
        }
        Ok(())
    }

    fn place_plus(&self) -> Result<(), ToolkitError> {
        // WidgetBox indexes follow the reading direction. Left and right are physical.
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let first = (self.plus_position() == PlusPosition::Left) != rtl;
        let index = if first { 0 } else { self.0.colors.len() as i32 };
        self.0.body.reorder_child(self.0.plus, index)
    }

    pub fn is_default(&self) -> bool {
        self.0.selected.get() == 0
    }
    pub fn get_rgba(&self) -> GdkRgba {
        self.0
            .colors
            .get(self.0.selected.get())
            .map(ColorSwatch::get_rgba)
            .or(self.0.add_face.custom.get())
            .expect("palette has a selection")
    }
    pub fn select(&self, i: usize) -> Result<(), ToolkitError> {
        let next = self.0.colors.get(i).ok_or_else(err_color)?;
        let prev = self.0.selected.replace(i);
        if prev == i {
            return Ok(());
        }
        if let Some(old) = self.0.colors.get(prev) {
            old.set_selected(false)?;
        } else {
            self.0.add_face.custom.set(None);
            self.0.add.widget().queue_draw()?;
        }
        next.set_selected(true)
    }
    /// Keep a stable row width. The plus button displays the selected custom color.
    pub fn set_rgba(&self, c: GdkRgba) -> Result<(), ToolkitError> {
        let c = clamped(c)?;
        if let Some(i) = self.0.colors.iter().position(|sw| sw.get_rgba() == c) {
            return self.select(i);
        }
        if self.0.add_face.custom.replace(Some(c)) == Some(c) {
            return Ok(());
        }
        if let Some(old) = self
            .0
            .colors
            .get(self.0.selected.replace(self.0.colors.len()))
        {
            old.set_selected(false)?;
        }
        self.0.add.widget().queue_draw()
    }

    pub(super) fn add_button(name: &str, size: u32) -> Result<(Button, Rc<AddFace>), ToolkitError> {
        let add = Button::new_empty();
        let face = Rc::new(AddFace {
            size,
            shape: Cell::default(),
            custom: Cell::default(),
        });
        add.set_class(Some(face.clone()))?;
        add.widget().set_size_request(size as i32, size as i32);
        add.widget().set_name(Some("add-color-button"))?;
        set_a11y_name(&add.widget(), name)?;
        add.widget().set_tooltip_text(Some(name))?;
        add.widget().show()?;
        Ok((add, face))
    }

    pub fn open_editor(&self) -> Result<ColorChooserDialog, ToolkitError> {
        if let Some(d) = self.0.dialog.borrow().as_ref() {
            return Ok(d.clone());
        }
        let parent = self.widget().containing_window()?;
        let dialog = ColorChooserDialog::new(Some("Choose a color"), parent.as_ref())?;
        dialog.set_shape(self.shape())?;
        dialog.set_use_alpha(false)?;
        dialog.set_rgba(self.get_rgba())?;
        dialog.window().set_modal(true)?;
        dialog.window().set_destroy_with_parent(true);
        let weak = Rc::downgrade(&self.0);
        dialog.window().widget().connect_changed(move |change| {
            if matches!(change, WidgetChange::Destroyed)
                && let Some(p) = weak.upgrade()
            {
                p.dialog.take();
            }
        })?;
        let weak = Rc::downgrade(&self.0);
        dialog.dialog().connect_response(move |(d, response)| {
            if let Some(p) = weak.upgrade() {
                let old = p.dialog.take();
                if *response == ResponseId::OK
                    && let Some(dialog) = old
                {
                    let _ = ColorPalette(p).set_rgba(dialog.get_rgba());
                }
            }
            d.window().widget().destroy();
        });
        self.0.dialog.replace(Some(dialog.clone()));
        dialog.window().widget().show_all()?;
        Ok(dialog)
    }
}

// The custom color action is a real Button, separate from the color samples.
pub(super) struct AddFace {
    size: u32,
    pub(super) shape: Cell<SwatchShape>,
    custom: Cell<Option<GdkRgba>>,
}

impl ButtonClass for AddFace {
    fn draw_face(
        &self,
        button: &Button,
        ctx: &WidgetDrawContext,
        _: PixelRect,
    ) -> Result<bool, ToolkitError> {
        let custom = self.custom.get();
        paint_chip(
            &button.widget(),
            ctx,
            self.shape.get(),
            self.size,
            custom,
            custom.is_some(),
        )?;
        Ok(true)
    }
}

pub(super) fn paint_chip(
    widget: &WidgetState,
    ctx: &WidgetDrawContext,
    shape: SwatchShape,
    size: u32,
    color: Option<GdkRgba>,
    selected: bool,
) -> Result<(), ToolkitError> {
    let a = widget.allocation();
    let side = a.width.min(a.height).min(size as i32);
    let rect = PixelRect::new(
        (a.x + (a.width - side) / 2).into(),
        (a.y + (a.height - side) / 2).into(),
        side as u32,
        side as u32,
    )?;
    let device = ctx.device_scale().snap_rect(rect)?;
    if device.is_empty() || rect.intersection(ctx.clip).is_none() {
        return Ok(());
    }
    let (w, h) = (device.width(), device.height());
    let scale = f64::from(w.min(h)) / 40.;
    let mut surface = blank_surface(w, h)?;
    let pal = current_theme().palette;
    let flags = widget.get_state_flags();
    let disabled = flags.contains(WidgetStateFlags::INSENSITIVE);
    let hover = flags.contains(WidgetStateFlags::PRELIGHT) && !disabled;
    let add = color.is_none();
    let translucent = color.filter(|c| c.alpha < 1.);
    let face = color
        .map(|c| ThemeColor::from_pixel(opaque_px(rgb_of(c))))
        .unwrap_or(pal.surfaces.elevated);
    let accent = if add { pal.borders.focus_ring } else { face };
    let accent = if accent.contrast_ratio(pal.surfaces.popup) < 1.5 {
        accent.mix(pal.text.primary, 0.35)
    } else {
        accent
    };
    let ring = if widget.has_visible_focus()? {
        pal.borders.focus_ring
    } else if selected {
        accent
    } else if hover {
        pal.borders.default.mix(accent, 0.7)
    } else {
        pal.borders.default
    };
    let visible = translucent.map_or(face, |c| ThemeColor::rgb(127, 127, 127).mix(face, c.alpha));
    let mark = if add {
        pal.text.primary
    } else if visible.relative_luminance() > 0.24 {
        ThemeColor::BLACK
    } else {
        ThemeColor::WHITE
    };
    let thickness = if selected {
        2.
    } else if hover {
        1.5
    } else {
        1.1
    };
    let opacity = if disabled { 115. } else { 255. };
    let cover = |d: f64| (0.5 + d * scale).clamp(0., 1.);
    let radius = if selected { 19.5 } else { 18. };
    for (i, px) in surface.pixels_mut().iter_mut().enumerate() {
        let x = (f64::from(i as u32 % w) + 0.5 - f64::from(w) / 2.) / scale;
        let y = (f64::from(i as u32 / w) + 0.5 - f64::from(h) / 2.) / scale;
        // Use concentric contours for the color, separator and selection ring.
        let r = match shape {
            SwatchShape::Round => x.hypot(y),
            SwatchShape::Square => {
                let dx = (x.abs() - 10.).max(0.);
                let dy = (y.abs() - 10.).max(0.);
                10. + dx.hypot(dy)
            }
        };
        let coverage = cover(radius - r);
        if coverage == 0. {
            continue;
        }
        let d = if selected {
            seg_dist([x, y], [-6., 0.], [-2., 4.]).min(seg_dist([x, y], [-2., 4.], [6., -4.]))
        } else if add {
            seg_dist([x, y], [-6., 0.], [6., 0.]).min(seg_dist([x, y], [0., -6.], [0., 6.]))
        } else {
            100.
        };
        let fill = if let Some(c) = translucent {
            let tx = ((x + 20.) * 1.5) as u32;
            let ty = ((y + 20.) * 1.5) as u32;
            ThemeColor::from_pixel(opaque_px(over_checker(rgb_of(c), c.alpha, tx, ty)))
        } else {
            face
        };
        *px = fill
            .mix(mark, cover(1.5 - d))
            .mix(pal.surfaces.popup, cover(r - 14.8))
            .mix(ring, cover(r - radius + thickness))
            .with_alpha((coverage * opacity).round() as u8)
            .pixel();
    }
    let image = ImageSnapshot::from_pixels(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)));
    ctx.paint_physical_image(&image, rect)
}
