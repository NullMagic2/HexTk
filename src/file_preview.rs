//! A file browser's resizable image and caption, composed from standard widgets.
use crate::{
    Image, Label, OwnedWidget, Paned, TreeView,
    box_layout::BoxOrientation,
    container::draw_container_children,
    error::ToolkitError,
    geometry::{GdkRectangle, PixelDimensions},
    image::ImagePixels,
    text_layout::TextEllipsizeMode,
    widget::{WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture, WidgetState},
    widget_box::WidgetBox,
    widget_layout::{WidgetAxisSize, WidgetLayoutAxis},
    widget_object::WidgetObject,
};
use std::{rc::Rc, sync::Arc};

#[derive(Clone)]
pub struct FilePreview {
    body: WidgetBox,
    image: Image,
    caption: Label,
}

impl FilePreview {
    pub fn new() -> Result<Self, ToolkitError> {
        let image = Image::new();
        image.widget().get_style_context()?.add_class("thumbnail")?;
        let caption = Label::new("");
        caption.set_ellipsize(TextEllipsizeMode::End)?;
        caption
            .widget()
            .get_style_context()?
            .add_class("dim-label")?;
        let layout = PreviewLayout {
            image: image.clone(),
            caption: caption.clone(),
        };
        let body = WidgetBox::with_internal_class_wrapper(BoxOrientation::Vertical, 0, |_| {
            Rc::new(layout)
        });
        body.widget()
            .get_style_context()?
            .add_class("file-preview")?;
        body.pack_start(OwnedWidget::new(image.clone()), true, true, 0)?;
        body.pack_start(OwnedWidget::new(caption.clone()), false, true, 0)?;
        image.widget().show()?;
        caption.widget().show()?;
        Ok(Self {
            body,
            image,
            caption,
        })
    }

    pub fn widget(&self) -> WidgetState {
        self.body.widget()
    }

    /// The caption always describes the original source, independent of display scale.
    pub fn set_pixels(&self, pixels: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        let text = pixels
            .as_ref()
            .map(|p| {
                let d = p.dimensions();
                format!("{} × {} px", d.width(), d.height())
            })
            .unwrap_or_default();
        self.image.set_from_pixels(pixels)?;
        self.caption.set_text(text)?;
        self.widget().queue_allocate()?;
        self.widget().queue_draw()
    }

    pub fn pixels(&self) -> Option<Arc<ImagePixels>> {
        self.image.pixels()
    }

    /// The left child can be the list itself or its scrolling container.
    pub fn split(
        &self,
        tree: &TreeView,
        list: OwnedWidget,
        position: i32,
    ) -> Result<Paned, ToolkitError> {
        let pane = Paned::new(WidgetLayoutAxis::Horizontal);
        pane.widget()
            .get_style_context()?
            .add_class("file-browser")?;
        tree.widget()
            .get_style_context()?
            .add_class("preview-list")?;
        pane.add_first(list)?;
        pane.add_second(OwnedWidget::new(self.clone()))?;
        pane.set_position(position);
        Ok(pane)
    }
}

impl WidgetObject for FilePreview {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.body.show_all_children()
    }
}

struct PreviewLayout {
    image: Image,
    caption: Label,
}

fn fit(
    bounds: GdkRectangle,
    source: PixelDimensions,
    caption: i32,
) -> (GdkRectangle, GdkRectangle) {
    let width = bounds.width.max(1);
    let height = bounds.height.max(1);
    let caption = caption.clamp(0, height.saturating_sub(1));
    let gap = 10.min((height - caption) / 4);
    let available = height - caption - gap;
    let pad = 26.min(width / 8).min(available / 8);
    let scale = (f64::from(width - 2 * pad) / f64::from(source.width()))
        .min(f64::from(available - 2 * pad) / f64::from(source.height()))
        .min(1.0);
    let w = ((f64::from(source.width()) * scale).round() as i32).max(1);
    let h = ((f64::from(source.height()) * scale).round() as i32).max(1);
    let y = bounds.y + (available - h) / 2;
    (
        GdkRectangle {
            x: bounds.x + (width - w) / 2,
            y,
            width: w,
            height: h,
        },
        GdkRectangle {
            x: bounds.x + pad,
            y: y + h + gap,
            width: width - 2 * pad,
            height: caption,
        },
    )
}

impl WidgetClass for PreviewLayout {
    fn can_draw_directly(&self) -> bool {
        true
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(w.map_container_default())
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(w.unmap_container_default())
    }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize {
        WidgetAxisSize {
            minimum: 0,
            natural: 340,
        }
    }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize {
        WidgetAxisSize {
            minimum: 0,
            natural: 240,
        }
    }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(a)?;
        let (picture, label) = if let Some(p) = self.image.pixels() {
            fit(
                a,
                p.dimensions(),
                self.caption.widget().get_preferred_height()?.natural,
            )
        } else {
            (a, a)
        };
        self.image.widget().size_allocate(picture)?;
        self.caption.widget().size_allocate(label)
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        draw_container_children(draw)
    }
}
