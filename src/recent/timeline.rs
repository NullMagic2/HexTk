//! Timeline presentation for the recent-file tree. Headings are separators, so
//! navigation, activation and drag targets always refer to actual files.
use super::*;
use crate::cell_renderer::{CellRenderContext, CellRendererFlags};
use crate::file_chooser::{decode_preview, raster_image, spawn_worker};
use crate::geometry::PixelRect;
use crate::image::{ImageIcon, ImageIconRequest, ImageSnapshot};
use crate::local_time::{CivilDate, LocalTimeZone};
use crate::theme::ThemeColor;
use crate::widget::WidgetDrawContext;

const ICON: u32 = 32;
const INSET: u32 = 6;
const ICON_X: i32 = INSET as i32 + 10;

impl RecentChooserWidget {
    pub(super) fn populate(&self, store: &ColumnListStore) -> Result<Vec<RecentChooserRow>, ToolkitError> {
        let zone = LocalTimeZone::local();
        let now = unix_now();
        let today = (now + i64::from(zone.offset_at(now))).div_euclid(86400);
        let mut previous = None;
        let query = self.search_entry().get_text()?.trim().to_lowercase();
        let mut rows = Vec::new();
        for info in self.0.chooser.get_items()? {
            let name = info.get_display_name();
            let location = info.uri_display();
            if !query.is_empty()
                && !name.to_lowercase().contains(&query)
                && !location.as_deref().is_some_and(|p| p.to_lowercase().contains(&query))
            {
                continue;
            }
            let stamp = info.metadata().modified;
            let day = stamp.saturating_add(i64::from(zone.offset_at(stamp))).div_euclid(86400);
            if previous.replace(day) != Some(day) {
                let title = match today - day {
                    0 => "Today".into(),
                    1 => "Yesterday".into(),
                    _ => {
                        let d = CivilDate::from_days_since_epoch(day);
                        format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)
                    }
                };
                store.insert_with_values(-1, &[(0, ColumnValue::String(Some(title)))])?;
            }
            let folder = location.as_deref().and_then(|p| p.rsplit_once('/')).map(|(parent, _)| {
                if parent.is_empty() {
                    return "/".to_owned();
                }
                let mut parts = parent.rsplit('/').filter(|s| !s.is_empty()).take(2).collect::<Vec<_>>();
                parts.reverse();
                parts.join(" / ")
            });
            let uri = info.get_uri().to_owned();
            let icon = info.get_gicon(&self.0.chooser.0.mime).map(Arc::new);
            let it = store.insert_with_values(
                -1,
                &[
                    (0, ColumnValue::String(Some(name))),
                    (1, ColumnValue::String(Some(uri.clone()))),
                    (2, ColumnValue::String(location)),
                    (
                        3,
                        ColumnValue::Object {
                            type_: Some(TypeId::of::<Arc<ImageGicon>>()),
                            value: icon.map(ColumnObject::new),
                        },
                    ),
                    (4, ColumnValue::String(folder)),
                ],
            )?;
            rows.push(RecentChooserRow { uri, info, path: Rc::new(store.model().get_path(&it)?) });
        }
        if rows.is_empty() {
            let message = if query.is_empty() { "No recent files" } else { "No matching files" };
            store.insert_with_values(-1, &[(0, ColumnValue::String(Some(message.into())))])?;
        }
        Ok(rows)
    }
}

pub(super) struct Timeline {
    pub(super) provider: RefCell<Option<Rc<dyn ImageIconProvider>>>,
    context: MainContext,
    thumbnails: Cell<bool>,
    pending: RefCell<BTreeMap<String, TaskId>>,
    images: RefCell<BTreeMap<String, Option<Arc<ImagePixels>>>>,
    text: CellRendererText,
}

impl Timeline {
    pub(super) fn new(context: MainContext) -> Result<Self, ToolkitError> {
        let text = CellRendererText::new();
        text.renderer().set_padding(0, 0)?;
        text.renderer().set_property("ellipsize", CellValue::I32(3))?;
        Ok(Self {
            provider: RefCell::default(),
            context,
            thumbnails: Cell::new(true),
            pending: RefCell::default(),
            images: RefCell::default(),
            text,
        })
    }
    pub(super) fn reset(&self) {
        for (_, task) in std::mem::take(&mut *self.pending.borrow_mut()) {
            self.context.cancel(task);
        }
        self.images.borrow_mut().clear();
    }

    fn file_icon(
        &self,
        ctx: &CellRenderContext,
        model: &ColumnModel,
        it: &ColumnIter,
    ) -> Option<Arc<ImagePixels>> {
        let mut icon = match model.get_value(it, 3).ok()? {
            ColumnValue::Object { value: Some(o), .. } => {
                ImageIcon::Gicon(o.downcast_ref::<Arc<ImageGicon>>()?.clone())
            }
            _ => ImageIcon::Name("text-x-generic".into()),
        };
        if self.provider.borrow().is_none()
            && let ImageIcon::Gicon(g) = &icon
            && let ImageGicon::Themed(names) = g.as_ref()
            && let Some(first) = names.first()
        {
            // Named lookups share the theme's cache across animation frames.
            icon = ImageIcon::Name(first.clone());
        }
        let provider = self.provider.borrow().clone().or_else(|| {
            ctx.widget
                .containing_window()
                .ok()?
                .map(|w| Rc::new(w.environment().icon_theme()) as Rc<dyn ImageIconProvider>)
        })?;
        let mut req = ImageIconRequest {
            icon,
            semantic_size: IconSize::BUTTON,
            width: ICON,
            height: ICON,
            use_fallback: true,
            force_size: true,
            symbolic: None,
        };
        provider.load(&req).ok().flatten().or_else(|| {
            req.icon = ImageIcon::Name("text-x-generic".into());
            provider.load(&req).ok().flatten()
        })
    }

    fn label(
        &self,
        ctx: &CellRenderContext,
        draw: &WidgetDrawContext,
        area: PixelRect,
        value: &str,
        weight: i32,
        scale: f64,
    ) -> Result<(), ToolkitError> {
        if area.intersection(draw.clip).is_none() {
            return Ok(());
        }
        self.text.set_text(Some(value))?;
        let r = self.text.renderer();
        r.set_property("weight", CellValue::I32(weight))?;
        r.set_property("scale", CellValue::F64(scale))?;
        let paint = r.render(ctx, area, area, CellRendererFlags::default())?;
        draw.paint_vector_paints(&paint.clipped_fills)
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        self.reset();
    }
}

impl RecentChooserWidget {
    /// Whether local image previews replace their file-type icons. Defaults to true.
    pub fn show_thumbnails(&self) -> bool {
        self.0.timeline.thumbnails.get()
    }

    /// Toggle local PNG and JPEG previews. Returns the new setting.
    pub fn toggle_thumbnails(&self) -> bool {
        self.set_show_thumbnails(!self.show_thumbnails());
        self.show_thumbnails()
    }

    /// Change image previews without rebuilding the list or changing selection.
    /// Disabled or unavailable previews use the standard file icon.
    pub fn set_show_thumbnails(&self, show: bool) {
        let t = &self.0.timeline;
        if t.thumbnails.replace(show) == show {
            return;
        }
        if self.0.chooser.settings().show_icons
            && let Ok(Some((a, b))) = self.0.tree.get_visible_range()
        {
            for row in self
                .0
                .rows
                .borrow()
                .iter()
                .filter(|r| r.path.indices() >= a.indices() && r.path.indices() <= b.indices())
            {
                if show {
                    self.thumbnail(&row.uri, &row.path);
                } else if t.images.borrow().get(&row.uri).is_some_and(Option::is_some) {
                    self.redraw_image(&row.path);
                }
            }
        }
        if !show {
            t.reset();
        }
        self.widget().notify_property("show-thumbnails");
    }

    fn redraw_image(&self, path: &TreePath) {
        let tree = &self.0.tree;
        if let Ok(r) = tree.get_cell_area(Some(path), None) {
            let _ = tree.widget().queue_draw_area(
                ICON_X,
                r.y + (r.height - ICON as i32) / 2,
                ICON as i32,
                ICON as i32,
            );
        }
    }

    pub(super) fn wire_timeline(&self) {
        let weak = Rc::downgrade(&self.0);
        self.0.tree.set_row_painter(
            40,
            Box::new(move |ctx, draw, model, it, area, selected| {
                if let Some(inner) = weak.upgrade() {
                    Self(inner).paint_row(ctx, draw, model, it, area, selected)?;
                }
                Ok(())
            }),
        );
        let refresh = self.weak_cb(Self::refresh);
        self.search_entry().editable().connect_change(move |ev| {
            if ev.before.text != ev.after.text {
                refresh();
            }
        });
        let weak = Rc::downgrade(&self.0);
        self.search_entry().connect_activate(move |_| {
            if let Some(inner) = weak.upgrade() {
                let view = Self(inner);
                let path = view.0.rows.borrow().first().map(|r| r.path.clone());
                if let Some(path) = path {
                    let _ = view.0.tree.set_cursor(&path, Some(&view.0.meta_col), false);
                    let _ = view.0.tree.row_activated(&path, Some(&view.0.meta_col));
                }
            }
        });
    }

    // Only painted image slots request work. File access and decoding stay off the UI thread.
    fn thumbnail(&self, uri: &str, path: &TreePath) -> Option<Arc<ImagePixels>> {
        let t = &self.0.timeline;
        if !t.thumbnails.get() {
            return None;
        }
        if let Some(result) = t.images.borrow().get(uri) {
            return result.clone();
        }
        if t.pending.borrow().contains_key(uri) {
            return None;
        }
        if let Some(host) = uri.get(5..)?.strip_prefix("//").and_then(|s| s.split('/').next())
            && !host.is_empty()
            && !host.eq_ignore_ascii_case("localhost")
        {
            return None;
        }
        if !raster_image(Path::new(uri)) {
            return None;
        }
        let rows = self.0.rows.borrow();
        let file = rows.iter().find(|r| r.uri == uri)?.info.local_path().ok()?;
        if !raster_image(&file) {
            return None;
        }
        let worker =
            spawn_worker(move || crate::image::fit_icon_pixels(decode_preview(&file)?, ICON, false).ok()).ok()?;
        let weak = Rc::downgrade(&self.0);
        let key = uri.to_owned();
        let path = path.clone();
        let task = t.context.spawn_local(async move {
            let pixels = worker.await;
            if let Some(inner) = weak.upgrade() {
                inner.timeline.pending.borrow_mut().remove(&key);
                let loaded = pixels.is_some();
                inner.timeline.images.borrow_mut().insert(key, pixels);
                if loaded && !inner.root.widget().is_destroyed() {
                    Self(inner).redraw_image(&path);
                }
            }
        });
        t.pending.borrow_mut().insert(uri.to_owned(), task);
        None
    }

    fn paint_row(
        &self,
        ctx: &CellRenderContext,
        draw: &WidgetDrawContext,
        model: &ColumnModel,
        it: &ColumnIter,
        area: PixelRect,
        selected: bool,
    ) -> Result<(), ToolkitError> {
        let t = &self.0.timeline;
        let x = area.x();
        let y = area.y();
        let h = area.height();
        let mid = y + i64::from(h / 2);
        let width = area.width();
        if h < 10 || width < 100 {
            return Ok(());
        }
        let name = model_str(model, it, 0)?.unwrap_or_default();
        let Some(uri) = model_str(model, it, 1)? else {
            let label = PixelRect::new(x + 12, y, width - 24, h)?;
            if self.0.rows.borrow().is_empty() {
                return t.label(ctx, draw, label, &name, 400, 1.);
            }
            t.label(ctx, draw, label, &name, 700, 1.08)?;
            let left = 24 + t.text.renderer().get_preferred_width(ctx)?.natural;
            if width > left + 12 {
                let line = ThemeColor(ctx.style.normal.text.to_pixel()).with_alpha(100).pixel();
                draw.fill(PixelRect::new(x + i64::from(left), mid, width - left - 12, 1)?, line)?;
            }
            return Ok(());
        };
        let card = PixelRect::new(x + i64::from(INSET), y + 2, width - 2 * INSET, h - 4)?;
        let mut text_ctx = ctx.clone();
        if selected && !ctx.widget.paint_object_selection(draw, card)? {
            draw.fill_rounded_box(
                card,
                7.,
                ctx.style.active.background.to_pixel(),
                0,
                ThemeColor::TRANSPARENT.pixel(),
            )?;
            text_ctx.style.normal = ctx.style.active;
        }
        let mut left = ICON_X as u32;
        if self.0.chooser.settings().show_icons {
            let slot = PixelRect::new(x + i64::from(ICON_X), mid - i64::from(ICON / 2), ICON, ICON)?;
            if slot.intersection(draw.clip).is_some() {
                let pixels = self.thumbnail(&uri, &model.get_path(it)?).or_else(|| t.file_icon(ctx, model, it));
                if let Some(pixels) = pixels {
                    draw.paint_image(&ImageSnapshot::from_pixels(pixels), slot)?;
                }
            }
            left += ICON + 12;
        }
        let w = width.saturating_sub(left + 14);
        let text = x + i64::from(left);
        t.label(&text_ctx, draw, PixelRect::new(text, mid - 21, w, 22)?, &name, 700, 1.)?;
        let mut secondary = text_ctx;
        let fg = secondary.style.normal.text;
        secondary.style.normal.text =
            crate::color::ProfiledColor::new(fg.channels(), 0.74, fg.profile()).map_err(err_wd)?;
        t.label(
            &secondary,
            draw,
            PixelRect::new(text, mid, w, 20)?,
            &model_str(model, it, 4)?.unwrap_or_default(),
            400,
            0.92,
        )
    }
}
