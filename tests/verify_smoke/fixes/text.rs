//! Module: hex_toolkit.tests.verify_smoke.fixes.text
//! Purpose: Regression tests for the text group: widgets with no bound font services measure
//! with the default font map (Label, Entry, a Menu popup), font-attributed cell text uses the
//! owning widget's text context, Toolbar derives its homogeneous limit from its font, and an
//! Entry measures a font attribute over part of its text from its tallest run.
//! Created: 2026-11-17
//! Architecture: Unbound scenarios use a bare OffscreenWindow (or an Xvfb toplevel) and assert
//! non-zero, self-consistent sizes, since installed fonts vary; bound scenarios use the fixture's
//! one-face map, so exact comparisons between two widgets of that face stay deterministic.

use crate::fixes::{Request, assert_allocated_inside};
use crate::fixture::{
    OffscreenHost, bind_text_services, on_scenario_stack, open_runtime_display, pump_until,
};
use hex_toolkit::Window;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::entry::Entry;
use hex_toolkit::gdk_window::GdkGravity;
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem};
use hex_toolkit::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextFontDescription, TextFontDescriptionValue, TextTagStyle,
    TextTagValue,
};
use hex_toolkit::tool_item::{
    ToolButton, ToolEnvironment, Toolbar, ToolbarFontMetrics, ToolbarStyle,
};
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::TreeViewColumn;
use hex_toolkit::widget::{Button, Label, LabelAttribute, LabelAttributes};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;
use std::rc::Rc;

const SHORT_TEXT: &str = "Text";
const LONG_TEXT: &str = "Text measured with the default font map";
/// Families the default map must resolve: the CSS initial family, the generic aliases and a
/// family no installation has, which substitutes sans-serif as fontconfig does.
const GENERIC_FAMILIES: [&str; 4] = ["Sans", "sans-serif", "serif", "monospace"];
const UNKNOWN_FAMILY: &str = "No Such Family Installed";
/// Row font attributes for the TreeView text cells: the same face at two sizes.
const SMALL_ROW_FONT: &str = "Sans 8";
const LARGE_ROW_FONT: &str = "Sans Bold 30";
const TITLE_COLUMN: usize = 0;
const FONT_COLUMN: usize = 1;
/// Toolbar items with labels of different widths, both narrower than GTK's 13-character limit.
const NARROW_ITEM: &str = "A";
const WIDE_ITEM: &str = "Longer";
/// A partially attributed Entry: the attribute covers PARTIAL_START.. of ENTRY_TEXT.
const ENTRY_TEXT: &str = "small LARGE";
const PARTIAL_START: usize = 6;
const LARGE_POINTS: i32 = 24;
const BOLD_WEIGHT: i32 = 700;
const WINDOW_SIZE: (i32, i32) = (320, 200);

/// An offscreen host with nothing bound: text resolves through the default services only.
fn unbound_host() -> OffscreenWindow {
    let host = OffscreenWindow::new().expect("offscreen window");
    let widget = host.widget();
    assert!(
        widget.get_font_map().is_none(),
        "the host binds no font map"
    );
    assert!(
        widget.get_label_render_services().is_none(),
        "the host binds no text services"
    );
    host
}

fn map_in(host: &OffscreenWindow, child: &OwnedWidget) {
    let widget = child.widget_state();
    host.set_child(Some(child)).expect("host takes child");
    widget.show().expect("child shows");
    host.render().expect("host shows and renders");
    assert!(widget.get_mapped(), "child maps in the host");
}

fn shown_label(text: &str) -> Label {
    let label = Label::new(text);
    label.widget().show().unwrap();
    label
}

#[test]
fn label_without_bound_services_measures_with_the_default_font_map() {
    on_scenario_stack(|| {
        let host = unbound_host();
        let boxed = WidgetBox::new(BoxOrientation::Vertical, 0);
        let short = shown_label(SHORT_TEXT);
        let long = shown_label(LONG_TEXT);
        for label in [&short, &long] {
            boxed
                .pack_start(OwnedWidget::new(label.clone()), false, false, 0)
                .unwrap();
        }
        map_in(&host, &OwnedWidget::new(boxed.clone()));
        let short_request = Request::of(&short.widget());
        let long_request = Request::of(&long.widget());
        assert!(short_request.is_non_zero(), "{short_request:?}");
        assert!(long_request.width.minimum > short_request.width.minimum);
        assert_eq!(
            long_request.height, short_request.height,
            "one line, one font"
        );
        assert_allocated_inside(&long.widget(), &host.widget());

        // Nothing got bound; both labels share the one default map and services.
        let widget = short.widget();
        assert!(widget.get_font_map().is_none());
        let map = widget.effective_font_map().unwrap().expect("default map");
        let other = long.widget().effective_font_map().unwrap().unwrap();
        assert!(map.same_map(&other), "the default map is shared");
        let services = widget.effective_text_render_services().unwrap().unwrap();
        let again = long
            .widget()
            .effective_text_render_services()
            .unwrap()
            .unwrap();
        assert!(
            Rc::ptr_eq(&services, &again),
            "the default services are shared"
        );
        assert_eq!(
            Request::of(&short.widget()),
            short_request,
            "stable request"
        );
        host.widget().destroy();
    });
}

#[test]
fn default_font_map_resolves_generic_and_unknown_families() {
    on_scenario_stack(|| {
        let host = unbound_host();
        let map = host.widget().effective_font_map().unwrap().unwrap();
        for family in GENERIC_FAMILIES {
            let description = TextFontDescription {
                family: Some(family.to_owned()),
                ..TextFontDescription::default()
            };
            assert!(map.resolve(&description).is_ok(), "{family} resolves");
        }
        let resolve = |family: &str| {
            map.resolve(&TextFontDescription {
                family: Some(family.to_owned()),
                ..TextFontDescription::default()
            })
            .unwrap()
            .font()
        };
        assert!(
            std::sync::Arc::ptr_eq(&resolve(UNKNOWN_FAMILY), &resolve("sans-serif")),
            "an unknown family substitutes the default sans face"
        );
        host.widget().destroy();
    });
}

#[test]
fn explicit_text_services_take_precedence_over_the_default() {
    on_scenario_stack(|| {
        let host = OffscreenWindow::new().unwrap();
        bind_text_services(&host.widget());
        let label = shown_label(SHORT_TEXT);
        map_in(&host, &OwnedWidget::new(label.clone()));
        let bound_map = host.widget().get_font_map().unwrap();
        let effective = label.widget().effective_font_map().unwrap().unwrap();
        assert!(effective.same_map(&bound_map), "the bound map wins");
        assert_eq!(effective.faces().len(), bound_map.faces().len());
        let bound = host.widget().get_label_render_services().unwrap();
        let services = label
            .widget()
            .effective_text_render_services()
            .unwrap()
            .unwrap();
        assert!(Rc::ptr_eq(&services, &bound), "the bound services win");
        assert!(Request::of(&label.widget()).is_non_zero());

        // Unbinding falls back to the default map, and measuring still works.
        host.widget().set_font_map(None).unwrap();
        host.widget().set_text_render_services(None).unwrap();
        let fallback = label.widget().effective_font_map().unwrap().unwrap();
        assert!(!fallback.same_map(&bound_map));
        assert!(Request::of(&label.widget()).is_non_zero());
        host.widget().destroy();
    });
}

#[test]
fn entry_without_bound_services_measures_and_maps() {
    on_scenario_stack(|| {
        let host = unbound_host();
        let entry = Entry::new(LONG_TEXT).unwrap();
        map_in(&host, &OwnedWidget::new(entry.clone()));
        let request = Request::of(&entry.widget());
        assert!(request.is_non_zero(), "{request:?}");
        assert!(entry.get_layout().is_ok(), "the entry lays its text out");
        assert!(entry.take_render_error().is_none());
        assert_allocated_inside(&entry.widget(), &host.widget());
        host.widget().destroy();
    });
}

fn shown_window(runtime: &hex_toolkit::application::ApplicationRuntime) -> (Window, Button) {
    let window = Window::with_environment(&runtime.window_environment()).unwrap();
    window
        .set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
        .unwrap();
    let anchor = Button::new("Anchor");
    anchor.widget().show().unwrap();
    window
        .set_child(Some(&OwnedWidget::new(anchor.clone())))
        .unwrap();
    window.widget().show().unwrap();
    (window, anchor)
}

#[test]
fn menu_popup_without_bound_services_maps_measured_items() {
    on_scenario_stack(|| {
        let (runtime, _init) = open_runtime_display("verify_smoke_fix_text");
        let context = runtime.context();
        let (window, anchor) = shown_window(&runtime);
        assert!(pump_until(&context, || window.widget().get_mapped()));
        let environment = MenuEnvironment::default();
        environment.set_window_environment(&runtime.window_environment());
        let menu = Menu::new(&environment).unwrap();
        let items = [
            MenuItem::new_with_label("First").unwrap(),
            MenuItem::new_with_label("A longer second item").unwrap(),
        ];
        for item in &items {
            item.widget().set_visible(true).unwrap();
            menu.shell().append(item).unwrap();
        }
        let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
        for widget in [window.widget(), menu.widget(), toplevel.widget()] {
            assert!(widget.get_font_map().is_none());
            assert!(widget.get_label_render_services().is_none());
        }
        menu.popup_at_widget(
            &anchor.widget(),
            GdkGravity::SouthWest,
            GdkGravity::NorthWest,
        )
        .unwrap();
        assert!(
            pump_until(&context, || toplevel.widget().get_mapped()
                && items.iter().all(|item| item.widget().get_mapped())),
            "popup maps: {:?}",
            menu.shell().take_class_error()
        );
        let first = Request::of(&items[0].widget());
        let second = Request::of(&items[1].widget());
        assert!(first.is_non_zero(), "{first:?}");
        assert!(second.width.minimum > first.width.minimum, "longer caption");
        for item in &items {
            assert_allocated_inside(&item.widget(), &menu.widget());
        }
        menu.popdown().unwrap();
        assert!(pump_until(&context, || !toplevel.widget().get_mapped()));
        menu.widget().destroy();
        window.widget().destroy();
    });
}

/// One row whose text cell takes its font from the model, as the font chooser's list does.
fn font_row_view(font: &str) -> TreeView {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String]).unwrap();
    store
        .insert_with_values(
            -1,
            &[
                (TITLE_COLUMN, ColumnValue::String(Some(font.to_owned()))),
                (FONT_COLUMN, ColumnValue::String(Some(font.to_owned()))),
            ],
        )
        .unwrap();
    let view = TreeView::new_with_model(store.model()).unwrap();
    let renderer = CellRendererText::new();
    let column = TreeViewColumn::new_with_attributes(
        "Font",
        &renderer.renderer(),
        &[("text", TITLE_COLUMN), ("font", FONT_COLUMN)],
    )
    .unwrap();
    view.append_column(&column).unwrap();
    view.widget().show().unwrap();
    view
}

fn font_row_request(bound: bool, font: &str) -> Request {
    let host = OffscreenWindow::new().unwrap();
    if bound {
        bind_text_services(&host.widget());
    }
    let view = font_row_view(font);
    map_in(&host, &OwnedWidget::new(view.clone()));
    let request = Request::of(&view.widget());
    assert_allocated_inside(&view.widget(), &host.widget());
    host.widget().destroy();
    request
}

#[test]
fn tree_view_font_attributed_text_cell_uses_the_widget_text_context() {
    on_scenario_stack(|| {
        for bound in [true, false] {
            let small = font_row_request(bound, SMALL_ROW_FONT);
            let large = font_row_request(bound, LARGE_ROW_FONT);
            assert!(small.is_non_zero(), "bound {bound}: {small:?}");
            assert!(
                large.height.minimum > small.height.minimum,
                "bound {bound}: the row follows its font size ({small:?} vs {large:?})"
            );
            assert!(large.width.minimum > small.width.minimum, "bound {bound}");
        }
    });
}

/// A text-style toolbar of two homogeneous buttons; explicit metrics when given.
fn toolbar_item_widths(bound: bool, metrics: Option<ToolbarFontMetrics>) -> [i32; 2] {
    let host = OffscreenWindow::new().unwrap();
    if bound {
        bind_text_services(&host.widget());
    }
    let environment = ToolEnvironment::default();
    let toolbar = Toolbar::new(&environment);
    toolbar.set_style(ToolbarStyle::Text).unwrap();
    toolbar.set_show_arrow(false).unwrap();
    toolbar.set_font_metrics(metrics).unwrap();
    let items = [NARROW_ITEM, WIDE_ITEM]
        .map(|label| ToolButton::new(&environment, None, Some(label)).unwrap());
    for item in &items {
        assert!(
            item.item().get_homogeneous(),
            "tool buttons are homogeneous"
        );
        item.item().widget().show().unwrap();
        toolbar.insert(item.item(), -1).unwrap();
    }
    map_in(&host, &OwnedWidget::new(toolbar.clone()));
    assert!(Request::of(&toolbar.widget()).is_non_zero());
    let widths = items.each_ref().map(|item| {
        assert_allocated_inside(&item.item().widget(), &toolbar.widget());
        item.item().widget().allocation().width
    });
    host.widget().destroy();
    widths
}

#[test]
fn toolbar_without_font_metrics_derives_its_homogeneous_limit_from_the_font() {
    on_scenario_stack(|| {
        for bound in [true, false] {
            let [narrow, wide] = toolbar_item_widths(bound, None);
            assert_eq!(
                narrow, wide,
                "bound {bound}: homogeneous items share the widest"
            );
        }
        // A zero character width makes no item homogeneous, so the widths differ.
        let zero = Some(ToolbarFontMetrics::new(0).unwrap());
        let [narrow, wide] = toolbar_item_widths(true, zero);
        assert!(narrow < wide, "explicit metrics still win");
    });
}

fn size_and_weight_style(points: i32) -> TextTagStyle {
    let description = TextFontDescription {
        size: points * TEXT_FONT_SCALE,
        weight: BOLD_WEIGHT,
        ..TextFontDescription::default()
    };
    let value = TextFontDescriptionValue::new(
        description,
        &[TextAttributeKey::Size, TextAttributeKey::Weight],
    )
    .unwrap();
    let mut style = TextTagStyle::default();
    style
        .set_property("font-desc", TextTagValue::FontDescription(Some(value)))
        .unwrap();
    style
}

fn attributed_entry(start: usize) -> Entry {
    let entry = Entry::new(ENTRY_TEXT).unwrap();
    let attributes = LabelAttributes::new(&[LabelAttribute {
        start_byte: start,
        end_byte: usize::MAX,
        style: size_and_weight_style(LARGE_POINTS),
    }]);
    entry.set_attributes(Some(&attributes)).unwrap();
    entry.widget().show().unwrap();
    entry
}

fn entry_height(entry: &Entry) -> i32 {
    let request = Request::of(&entry.widget());
    assert!(
        request.is_non_zero(),
        "{request:?}: {:?}",
        entry.take_render_error()
    );
    request.height.minimum
}

#[test]
fn entry_with_a_partial_font_attribute_measures_from_its_tallest_run() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let plain = Entry::new(ENTRY_TEXT).unwrap();
        let whole = attributed_entry(0);
        let partial = attributed_entry(PARTIAL_START);
        let boxed = WidgetBox::new(BoxOrientation::Vertical, 0);
        for entry in [&plain, &whole, &partial] {
            entry.widget().show().unwrap();
            boxed
                .pack_start(OwnedWidget::new(entry.clone()), false, false, 0)
                .unwrap();
        }
        let boxed = OwnedWidget::new(boxed);
        host.map(&boxed);
        let plain_height = entry_height(&plain);
        let whole_height = entry_height(&whole);
        let partial_height = entry_height(&partial);
        assert!(whole_height > plain_height, "the larger font is taller");
        assert_eq!(
            partial_height, whole_height,
            "the line takes the tallest run's height"
        );
        let baselines = |entry: &Entry| {
            entry
                .widget()
                .get_preferred_height_and_baseline_for_width(-1)
                .unwrap()
                .1
        };
        assert_eq!(baselines(&partial), baselines(&whole), "and its ascent");
        assert_eq!(
            Request::of(&partial.widget()).width,
            Request::of(&plain.widget()).width,
            "width requests follow width-chars, not the text"
        );
        assert_allocated_inside(&partial.widget(), &boxed.widget_state());
        host.unmap_and_destroy(&boxed);
    });
}

#[test]
fn entry_with_a_partial_font_attribute_paints() {
    on_scenario_stack(|| {
        let host = OffscreenHost::new();
        let entry = attributed_entry(PARTIAL_START);
        host.map(&OwnedWidget::new(entry.clone()));
        assert!(
            entry.get_layout().is_ok(),
            "{:?}",
            entry.take_render_error()
        );
        assert!(entry.take_render_error().is_none());
    });
}
