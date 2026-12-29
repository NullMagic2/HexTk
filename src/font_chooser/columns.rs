//! Three native lists backed by the chooser's filtered face indices.
use super::*;
use crate::label_decoration::{LabelDecoration, SectionHeading};

const POINTS: &[i32] = &[
    6, 8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 32, 36, 48, 60, 72, 96,
];

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Family,
    Style,
    Size,
}

pub(super) struct Column {
    pub body: WidgetBox,
    title: SectionHeading,
    pub view: TreeView,
}

impl Column {
    fn new(field: Field) -> Result<Self, ToolkitError> {
        let (caption, width) = match field {
            Field::Family => ("Family", 200),
            Field::Style => ("Style", 176),
            Field::Size => ("Size (pt)", 116),
        };
        let view = TreeView::new()?;
        let col = TreeViewColumn::new()?;
        col.set_sizing(TreeColumnSizing::Fixed)?;
        if field == Field::Family {
            let sample = CellRendererText::new().renderer();
            sample.set_padding(8, 0)?;
            sample.set_fixed_size(48, 32)?;
            col.pack_start(&sample, false)?;
            col.add_attribute(&sample, "text", 2)?;
            col.add_attribute(&sample, "font", 1)?;
        }
        let text = CellRendererText::new().renderer();
        text.set_padding(if field == Field::Family { 3 } else { 12 }, 0)?;
        text.set_fixed_size(-1, if field == Field::Size { 28 } else { 32 })?;
        col.pack_start(&text, true)?;
        col.add_attribute(&text, "text", 0)?;
        if field == Field::Style {
            col.add_attribute(&text, "font", 1)?;
        }
        view.append_column(&col)?;
        view.set_headers_visible(false)?;
        view.set_show_expanders(false)?;
        view.set_fixed_height_mode(true)?;
        view.set_enable_search(false);
        let scroll = ScrolledWindow::new()?;
        scroll.set_shadow_type(FrameShadowType::In)?;
        for widget in [scroll.widget(), view.widget()] {
            widget
                .get_style_context()?
                .add_class("rounded-list")
                .map_err(body_err)?;
        }
        scroll.set_policies(ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::Never,
            vertical: ScrolledWindowPolicy::Automatic,
        })?;
        scroll
            .widget()
            .set_size_request(width, if field == Field::Size { 90 } else { 144 });
        scroll.set_child(Some(OwnedWidget::new(view.clone())))?;
        let title = SectionHeading::new(caption);
        title.set_decoration(LabelDecoration::None);
        title.set_mnemonic_widget(Some(&view.widget()))?;
        let body = WidgetBox::new(BoxOrientation::Vertical, 8);
        body.pack_start(OwnedWidget::new(title.clone()), false, true, 0)?;
        body.pack_start(OwnedWidget::new(scroll), true, true, 0)?;
        body.widget().show_all()?;
        Ok(Self { body, title, view })
    }

    fn select(&self, index: Option<usize>) -> Result<(), ToolkitError> {
        let Some(i) = index else {
            return self.view.get_selection().unselect_all();
        };
        let path = TreePath::from_indices(&[i as i32])?;
        if !self.view.get_selection().path_is_selected(&path)? {
            self.view.set_cursor(&path, None, false)?;
            self.view
                .scroll_to_cell(Some(&path), None, Some((0.5, 0.)))?;
        }
        Ok(())
    }
}

pub(super) struct Columns {
    pub families: Column,
    pub styles: Column,
    pub sizes: Column,
    pub size_input: SpinButton,
    pub row: WidgetBox,
    pub empty: Label,
}

fn string(s: &str) -> ColumnValue {
    ColumnValue::String(Some(s.to_owned()))
}

impl Columns {
    pub fn new(spin: &Adjustment) -> Result<Self, ToolkitError> {
        let families = Column::new(Field::Family)?;
        let styles = Column::new(Field::Style)?;
        let sizes = Column::new(Field::Size)?;
        let model = ColumnListStore::new(&[ColumnType::String])?;
        for pt in POINTS {
            model.insert_with_values(-1, &[(0, string(&pt.to_string()))])?;
        }
        sizes.view.set_model(Some(model.model()))?;
        let size_input = SpinButton::new(Some(spin.clone()), 0., 0)?;
        size_input.entry().set_width_chars(4);
        size_input.entry().set_max_width_chars(6);
        size_input.widget().show()?;
        sizes
            .body
            .pack_end(OwnedWidget::new(size_input.clone()), false, true, 0)?;
        let row = WidgetBox::new(BoxOrientation::Horizontal, 12);
        for (column, expand) in [(&families, true), (&styles, false), (&sizes, false)] {
            row.pack_start(OwnedWidget::new(column.body.clone()), expand, true, 0)?;
        }
        let empty = Label::new("No fonts found");
        empty.widget().set_size_request(-1, 190);
        Ok(Self {
            families,
            styles,
            sizes,
            size_input,
            row,
            empty,
        })
    }
}

impl FontChooser {
    pub fn family_list(&self) -> TreeView {
        self.0.columns.families.view.clone()
    }
    pub fn style_list(&self) -> TreeView {
        self.0.columns.styles.view.clone()
    }
    pub fn size_list(&self) -> TreeView {
        self.0.columns.sizes.view.clone()
    }
    pub fn size_input(&self) -> SpinButton {
        self.0.columns.size_input.clone()
    }
    pub fn preview_entry(&self) -> Entry {
        self.0.preview_entry.clone()
    }

    pub(super) fn connect_columns(&self) {
        for (field, view) in [
            (Field::Family, self.family_list()),
            (Field::Style, self.style_list()),
            (Field::Size, self.size_list()),
        ] {
            let weak = self.downgrade();
            view.get_selection().connect_changed(move |ch| {
                let Some(c) = weak.upgrade().filter(|c| !c.0.syncing.get()) else {
                    return;
                };
                if let Some(row) = ch.selected.first().and_then(|p| p.indices().first()) {
                    let _ = c.choose_row(field, *row as usize);
                }
            });
            let weak = self.downgrade();
            view.connect_row_activated(move |_| {
                if let Some(c) = weak.upgrade() {
                    let _ = c.activate_font();
                }
            });
        }
    }

    fn choose_row(&self, field: Field, row: usize) -> Result<(), ToolkitError> {
        if field == Field::Size {
            return self.size_changed(f64::from(*POINTS.get(row).ok_or_else(err_no_font)?));
        }
        let map = self.effective_map();
        let index = {
            let st = self.0.state.borrow();
            if field == Field::Style {
                st.styles.get(row).copied()
            } else {
                st.families.get(row).and_then(|&i| {
                    let fam = map.faces()[i].family();
                    st.visible
                        .iter()
                        .copied()
                        .filter(|&j| map.faces()[j].family() == fam)
                        .min_by_key(|&j| map.faces()[j].style_distance(&st.description.description))
                })
            }
        }
        .ok_or_else(err_no_font)?;
        self.apply_description(map.faces()[index].desc_val()?, false, true)
    }

    pub(super) fn refresh_columns(
        &self,
        map: &FontMap,
        level: FontChooserLevel,
        desc: &TextFontDescription,
    ) -> Result<bool, ToolkitError> {
        let cols = &self.0.columns;
        let filter = self.0.filter.borrow().clone();
        let query = self.0.search.entry().editable().text().to_lowercase();
        let mut visible = Vec::new();
        for (i, face) in map.faces().iter().enumerate() {
            if filter.as_ref().is_some_and(|f| !f(face.family(), face)) {
                continue;
            }
            if !query.is_empty() {
                let title = Self::row_title(face, level).to_lowercase();
                if !query.split_whitespace().all(|word| title.contains(word)) {
                    continue;
                }
            }
            visible.push(i);
        }
        let rebuild = {
            let st = self.0.state.borrow();
            !st.listed.as_ref().is_some_and(|m| m.same_map(map)) || st.visible != visible
        };
        if rebuild {
            let mut by_family = std::collections::BTreeMap::new();
            for &i in &visible {
                let face = &map.faces()[i];
                let entry = by_family
                    .entry(face.family().name().to_lowercase())
                    .or_insert(i);
                let normal = TextFontDescription::default();
                if face.style_distance(&normal) < map.faces()[*entry].style_distance(&normal) {
                    *entry = i;
                }
            }
            let families: Vec<_> = by_family.into_values().collect();
            let model = ColumnListStore::new(&[
                ColumnType::String,
                ColumnType::String,
                ColumnType::String,
            ])?;
            for &i in &families {
                let face = &map.faces()[i];
                let style = format!("{} 14", face.desc_val()?.to_description_string());
                model.insert_with_values(
                    -1,
                    &[
                        (0, string(face.family().name())),
                        (1, string(&style)),
                        (2, string("Aa")),
                    ],
                )?;
            }
            cols.families.view.set_model(Some(model.model()))?;
            let mut st = self.0.state.borrow_mut();
            st.families = families;
            st.visible = visible;
            st.listed = Some(map.clone());
        }
        let (sel, family_row, mut styles, changed) = {
            let mut st = self.0.state.borrow_mut();
            let sel = st.font_iter.filter(|i| st.visible.contains(i));
            let changed = st.selected != sel;
            st.selected = sel;
            let family = sel.map(|i| map.faces()[i].family());
            let matches = |&i: &usize| Some(map.faces()[i].family()) == family;
            (
                sel,
                st.families.iter().position(matches),
                st.visible
                    .iter()
                    .filter(|i| matches(i))
                    .copied()
                    .collect::<Vec<_>>(),
                changed,
            )
        };
        styles.sort_by_key(|&i| {
            let d = &map.faces()[i].description;
            (
                d.stretch.raw() != TextFontStretch::Normal.raw(),
                !matches!(d.weight, 400 | 700),
                d.weight,
                d.style.raw(),
            )
        });
        if rebuild || styles != self.0.state.borrow().styles {
            let model = ColumnListStore::new(&[ColumnType::String, ColumnType::String])?;
            for &i in &styles {
                let face = &map.faces()[i];
                model.insert_with_values(
                    -1,
                    &[
                        (0, string(face.name())),
                        (1, string(&face.desc_val()?.to_description_string())),
                    ],
                )?;
            }
            cols.styles.view.set_model(Some(model.model()))?;
            self.0.state.borrow_mut().styles = styles;
        }
        let style_row = self
            .0
            .state
            .borrow()
            .styles
            .iter()
            .position(|&i| Some(i) == sel);
        cols.families.select(family_row)?;
        cols.styles.select(style_row)?;
        cols.sizes.select(
            POINTS
                .iter()
                .position(|&p| p * TEXT_FONT_SCALE == desc.size),
        )?;
        cols.sizes.title.set_text(if desc.absolute_size {
            "Size (px)"
        } else {
            "Size (pt)"
        })?;
        let empty = self.0.state.borrow().visible.is_empty();
        for (widget, show) in [
            (cols.row.widget(), !empty),
            (cols.empty.widget().clone(), empty),
            (
                cols.styles.body.widget(),
                level.contains(FontChooserLevel::STYLE),
            ),
            (
                cols.sizes.body.widget(),
                level.contains(FontChooserLevel::SIZE),
            ),
        ] {
            widget.set_no_show_all(!show)?;
            widget.set_visible(show)?;
        }
        if rebuild {
            for w in [
                cols.families.view.widget(),
                cols.styles.view.widget(),
                self.0.preview_entry.widget(),
            ] {
                w.set_font_map((!map.faces().is_empty()).then_some(map))?;
            }
        }
        Ok(changed)
    }
}
