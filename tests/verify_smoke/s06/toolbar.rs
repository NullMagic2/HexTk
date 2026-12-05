//! Module: hex_toolkit.tests.verify_smoke.s06.toolbar
//! Purpose: Smoke the toolbar family: ToolItem, ToolButton, ToggleToolButton, RadioToolButton,
//! MenuToolButton, SeparatorToolItem, Toolbar, the ToolShell queries, ToolItemGroup and
//! ToolPalette.
//! Created: 2026-11-16
//! Architecture: Items share one ToolEnvironment and report widget notify; class overrides
//! count virtual calls, and a custom ToolbarClass answers the ToolShell queries of its items.
//! Groups and palettes report property names through their changed signals. Every widget runs
//! the shared offscreen host lifecycle.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem};
use hex_toolkit::progress_bar::ProgressBarEllipsize;
use hex_toolkit::selection_data::{SelectionData, SelectionTarget};
use hex_toolkit::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::tool_item::{
    DEFAULT_TOOL_PALETTE_ICON_SIZE, DEFAULT_TOOL_PALETTE_STYLE, MenuToolButton, RadioToolButton,
    SeparatorToolItem, ToggleToolButton, ToolButton, ToolButtonProperty, ToolButtonValue,
    ToolEnvironment, ToolError, ToolItem, ToolItemClass, ToolItemGroup, ToolPalette,
    ToolPaletteDragTargets, Toolbar, ToolbarClass, ToolbarFontMetrics, ToolbarProperty,
    ToolbarPropertyValue, ToolbarStyle,
};
use hex_toolkit::widget::{ButtonRelief, Label, WidgetDragDefaults};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const STOCK_OPEN: &str = "gtk-open";
const STOCK_OK: &str = "gtk-ok";
const ICON_NAME: &str = "document-save";
const SHELL_ALIGNMENT: f32 = 0.0;
/// Seven pixels in Pango units (1024 per pixel).
const CHARACTER_WIDTH_PANGO: i32 = 7 * 1024;

fn shown_label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn changed_log(connect: impl FnOnce(Box<dyn Fn(&&'static str)>)) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    connect(Box::new(move |name| sink.push(name)));
    log
}

/// Counts every ToolItemClass virtual call by name.
#[derive(Default)]
struct CountingItemClass(RefCell<Vec<&'static str>>);

impl CountingItemClass {
    fn count(&self, name: &str) -> usize {
        self.0.borrow().iter().filter(|seen| **seen == name).count()
    }
}

impl ToolItemClass for CountingItemClass {
    fn create_menu_proxy(&self, item: &ToolItem) -> Result<bool, ToolError> {
        self.0.borrow_mut().push("create-menu-proxy");
        item.create_menu_proxy_default()
    }

    fn toolbar_reconfigured(&self, item: &ToolItem) -> Result<(), ToolError> {
        self.0.borrow_mut().push("toolbar-reconfigured");
        item.reconfigured_default()
    }

    fn clicked(&self, _item: &ToolButton) -> Result<(), ToolError> {
        self.0.borrow_mut().push("clicked");
        Ok(())
    }

    fn toggled(&self, _item: &ToggleToolButton) -> Result<(), ToolError> {
        self.0.borrow_mut().push("toggled");
        Ok(())
    }

    fn show_menu(&self, _item: &MenuToolButton) -> Result<(), ToolError> {
        self.0.borrow_mut().push("show-menu");
        Ok(())
    }
}

/// A tool shell whose answers differ from every toolbar default.
struct CustomShell {
    text_group: SizeGroup,
    rebuilt: Cell<u32>,
}

impl ToolbarClass for CustomShell {
    fn get_icon_size(&self, _toolbar: &Toolbar) -> IconSize {
        IconSize::DIALOG
    }

    fn get_orientation(&self, _toolbar: &Toolbar) -> BoxOrientation {
        BoxOrientation::Vertical
    }

    fn get_style(&self, _toolbar: &Toolbar) -> ToolbarStyle {
        ToolbarStyle::Text
    }

    fn get_relief_style(&self, _toolbar: &Toolbar) -> ButtonRelief {
        ButtonRelief::Normal
    }

    fn get_text_orientation(&self, _toolbar: &Toolbar) -> BoxOrientation {
        BoxOrientation::Vertical
    }

    fn get_text_alignment(&self, _toolbar: &Toolbar) -> f32 {
        SHELL_ALIGNMENT
    }

    fn get_ellipsize_mode(&self, _toolbar: &Toolbar) -> ProgressBarEllipsize {
        ProgressBarEllipsize::End
    }

    fn get_text_size_group(&self, _toolbar: &Toolbar) -> Option<SizeGroup> {
        Some(self.text_group.clone())
    }

    fn rebuild_menu(&self, toolbar: &Toolbar) -> Result<(), ToolError> {
        self.rebuilt.set(self.rebuilt.get() + 1);
        toolbar.rebuild_menu_default()
    }
}

#[test]
fn tool_item_defaults_round_trips_proxy_and_lifecycle() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let class = Rc::new(CountingItemClass::default());
        let item = ToolItem::with_class(&environment, class.clone()).unwrap();
        assert!(!item.get_expand() && !item.get_homogeneous() && !item.get_is_important());
        assert!(item.get_visible_horizontal() && item.get_visible_vertical());
        assert!(!item.get_use_drag_window());
        assert_eq!(item.get_orientation(), BoxOrientation::Horizontal);
        assert_eq!(item.get_toolbar_style(), ToolbarStyle::Icons);
        assert_eq!(item.get_icon_size(), IconSize::LARGE_TOOLBAR);
        assert_eq!(item.get_relief_style(), ButtonRelief::None);
        assert_eq!(item.get_text_orientation(), BoxOrientation::Horizontal);
        assert_eq!(item.get_text_alignment(), 0.5);
        assert_eq!(item.get_ellipsize_mode(), ProgressBarEllipsize::None);
        assert!(item.get_text_size_group().is_none());
        assert_eq!(&*item.widget().get_name(), "GtkToolItem");

        let notify = NameLog::watch_widget(&item.widget());
        for _ in 0..2 {
            item.set_is_important(true).unwrap();
            item.set_visible_horizontal(false).unwrap();
            item.set_visible_vertical(false).unwrap();
            item.set_expand(true).unwrap();
            item.set_homogeneous(true).unwrap();
            item.set_use_drag_window(true).unwrap();
        }
        assert!(item.get_is_important() && item.get_expand() && item.get_homogeneous());
        assert!(!item.get_visible_horizontal() && !item.get_visible_vertical());
        assert!(item.get_use_drag_window());
        for name in ["is-important", "visible-horizontal", "visible-vertical"] {
            assert_eq!(notify.count(name), 1, "{name}");
        }
        item.set_use_drag_window(false).unwrap();
        assert!(!item.get_use_drag_window());

        item.set_tooltip_text(Some("Tip")).unwrap();
        assert_eq!(item.tooltip(), Some(("Tip".to_owned(), false)));
        item.set_tooltip_markup(Some("<b>Tip</b>")).unwrap();
        assert_eq!(item.tooltip(), Some(("<b>Tip</b>".to_owned(), true)));
        item.set_tooltip_text(None).unwrap();
        assert!(item.tooltip().is_none());

        assert!(item.get_proxy_menu_item("smoke-proxy").is_none());
        let proxy = MenuItem::new_with_label("Proxy").unwrap();
        item.set_proxy_menu_item("smoke-proxy", Some(&proxy))
            .unwrap();
        assert!(item.get_proxy_menu_item("smoke-proxy").is_some());
        assert!(
            item.get_proxy_menu_item("other").is_none(),
            "ids must match"
        );
        let claims = Rc::new(Cell::new(0));
        let counter = claims.clone();
        item.connect_create_menu_proxy(move |_| {
            counter.set(counter.get() + 1);
            false
        });
        assert!(item.retrieve_proxy_menu_item().unwrap().is_some());
        assert_eq!(claims.get(), 1);
        assert_eq!(
            class.count("create-menu-proxy"),
            1,
            "unclaimed: the class runs"
        );
        item.set_proxy_menu_item("smoke-proxy", None).unwrap();
        assert!(item.retrieve_proxy_menu_item().unwrap().is_none());

        let reconfigured = Rc::new(Cell::new(0));
        let counter = reconfigured.clone();
        item.connect_toolbar_reconfigured(move |_| counter.set(counter.get() + 1));
        item.toolbar_reconfigured().unwrap();
        assert_eq!(reconfigured.get(), 1);
        assert_eq!(class.count("toolbar-reconfigured"), 1);
        item.rebuild_menu().unwrap();

        item.set_child(Some(shown_label("Child"))).unwrap();
        item.set_visible_horizontal(true).unwrap();
        let owned = OwnedWidget::new(item.clone());
        OffscreenHost::cycle(&owned);
        assert!(item.widget().is_destroyed());
        let _ = (item.get_expand(), item.get_toolbar_style(), item.tooltip());
    });
}

#[test]
fn tool_button_properties_notify_and_click() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let class = Rc::new(CountingItemClass::default());
        let button =
            ToolButton::with_class(&environment, None, Some("Open"), class.clone()).unwrap();
        assert_eq!(button.get_label().as_deref(), Some("Open"));
        assert!(button.get_stock_id().is_none() && button.get_icon_name().is_none());
        assert!(button.get_icon_widget().is_none() && button.get_label_widget().is_none());
        assert!(!button.get_use_underline());
        assert_eq!(&*button.item().widget().get_name(), "GtkToolButton");
        let bare = ToolButton::new(&environment, None, None).unwrap();
        assert!(bare.get_label().is_none());
        let stock = ToolButton::new_from_stock(&environment, STOCK_OPEN).unwrap();
        assert_eq!(stock.get_stock_id().as_deref(), Some(STOCK_OPEN));
        assert!(
            stock.get_label().is_none(),
            "the stock label is not the label property"
        );
        let icon = shown_label("Icon");
        let with_icon = ToolButton::new(&environment, Some(icon.clone()), None).unwrap();
        assert!(
            with_icon
                .get_icon_widget()
                .unwrap()
                .shares_object_with(&icon)
        );

        let notify = NameLog::watch_widget(&button.item().widget());
        for _ in 0..2 {
            button.set_label(Some("_Save")).unwrap();
            button.set_use_underline(true).unwrap();
            button.set_icon_name(Some(ICON_NAME)).unwrap();
            button.set_stock_id(Some(STOCK_OK)).unwrap();
        }
        assert_eq!(button.get_label().as_deref(), Some("_Save"));
        assert!(button.get_use_underline());
        assert_eq!(button.get_icon_name().as_deref(), Some(ICON_NAME));
        assert_eq!(button.get_stock_id().as_deref(), Some(STOCK_OK));
        assert_eq!(notify.count("use-underline"), 1);
        for name in ["label", "icon-name", "stock-id"] {
            assert_eq!(notify.count(name), 2, "GTK notifies {name} on every set");
        }
        let label_widget = shown_label("Custom");
        let icon_widget = shown_label("Glyph");
        notify.clear();
        for _ in 0..2 {
            button.set_label_widget(Some(label_widget.clone())).unwrap();
            button.set_icon_widget(Some(icon_widget.clone())).unwrap();
        }
        assert!(
            button
                .get_label_widget()
                .unwrap()
                .shares_object_with(&label_widget)
        );
        assert!(
            button
                .get_icon_widget()
                .unwrap()
                .shares_object_with(&icon_widget)
        );
        assert_eq!(notify.count("label-widget"), 1);
        assert_eq!(notify.count("icon-widget"), 1);
        assert!(matches!(
            button.property(ToolButtonProperty::Label),
            ToolButtonValue::Text(Some(label)) if label == "_Save"
        ));
        button
            .set_property(ToolButtonProperty::Label, ToolButtonValue::Text(None))
            .unwrap();
        assert!(button.get_label().is_none());
        assert!(
            button
                .set_property(ToolButtonProperty::Label, ToolButtonValue::Boolean(true))
                .is_err()
        );
        button.set_label_widget(None).unwrap();
        button.set_icon_widget(None).unwrap();
        assert!(button.get_label_widget().is_none() && button.get_icon_widget().is_none());

        let clicks = Rc::new(Cell::new(0));
        let counter = clicks.clone();
        button.connect_clicked(move |_| counter.set(counter.get() + 1));
        button.clicked().unwrap();
        assert_eq!(clicks.get(), 1);
        assert_eq!(class.count("clicked"), 1);

        button.set_label(Some("Shown")).unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(button.clone()));
        assert!(button.item().widget().is_destroyed());
        let _ = (button.get_label(), button.get_icon_widget());
    });
}

#[test]
fn toggle_and_radio_tool_buttons() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let class = Rc::new(CountingItemClass::default());
        let toggle = ToggleToolButton::with_class(&environment, class.clone()).unwrap();
        assert!(!toggle.get_active());
        assert_eq!(&*toggle.item().widget().get_name(), "GtkToggleToolButton");
        let toggles = Rc::new(Cell::new(0));
        let counter = toggles.clone();
        toggle.connect_toggled(move |_| counter.set(counter.get() + 1));
        let notify = NameLog::watch_widget(&toggle.item().widget());
        toggle.set_active(true).unwrap();
        toggle.set_active(true).unwrap();
        assert!(toggle.get_active());
        assert_eq!(toggles.get(), 1);
        assert_eq!(class.count("toggled"), 1);
        // gtk_toggle_tool_button_set_active notifies active from the click and once more
        // itself (gtk-k10 toolbar probe).
        assert_eq!(notify.count("active"), 2);
        toggle.set_active(false).unwrap();
        assert!(!toggle.get_active() && toggles.get() == 2);
        let stock = ToggleToolButton::new_from_stock(&environment, STOCK_OK).unwrap();
        assert_eq!(
            stock.tool_button().get_stock_id().as_deref(),
            Some(STOCK_OK)
        );
        assert!(!ToggleToolButton::new(&environment).unwrap().get_active());

        let first = RadioToolButton::new(&environment, None).unwrap();
        assert_eq!(first.get_group().unwrap().len(), 1);
        assert!(first.toggle().get_active(), "a lone radio is active");
        let second = RadioToolButton::new_from_widget(&first).unwrap();
        let third = RadioToolButton::new_from_stock(&environment, Some(&first), STOCK_OK).unwrap();
        let fourth = RadioToolButton::new_with_stock_from_widget(&first, STOCK_OPEN).unwrap();
        assert_eq!(
            third.tool_button().get_stock_id().as_deref(),
            Some(STOCK_OK)
        );
        assert_eq!(
            fourth.tool_button().get_stock_id().as_deref(),
            Some(STOCK_OPEN)
        );
        assert_eq!(first.get_group().unwrap().len(), 4);
        assert!(
            !second.toggle().get_active(),
            "joining members start inactive"
        );
        second.toggle().set_active(true).unwrap();
        assert!(second.toggle().get_active() && !first.toggle().get_active());

        let notify = NameLog::watch_widget(&fourth.item().widget());
        fourth.set_group_property(None).unwrap();
        assert_eq!(notify.count("group"), 1);
        assert_eq!(fourth.get_group().unwrap().len(), 1);
        assert_eq!(first.get_group().unwrap().len(), 3);
        fourth.set_group(Some(&first)).unwrap();
        assert_eq!(first.get_group().unwrap().len(), 4);

        OffscreenHost::cycle(&OwnedWidget::new(toggle.clone()));
        OffscreenHost::cycle(&OwnedWidget::new(first.clone()));
        assert!(first.item().widget().is_destroyed());
        assert_eq!(
            second.get_group().unwrap().len(),
            3,
            "destroy leaves the group"
        );
        let _ = (toggle.get_active(), first.toggle().get_active());
    });
}

#[test]
fn menu_tool_button_and_separator_item() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let class = Rc::new(CountingItemClass::default());
        let button =
            MenuToolButton::with_class(&environment, None, Some("Menu"), class.clone()).unwrap();
        assert!(button.get_menu().is_none());
        assert_eq!(button.tool_button().get_label().as_deref(), Some("Menu"));
        assert_eq!(&*button.item().widget().get_name(), "GtkMenuToolButton");
        let menu = Menu::new(&MenuEnvironment::default()).unwrap();
        let notify = NameLog::watch_widget(&button.item().widget());
        button.set_menu(Some(&menu)).unwrap();
        button.set_menu(Some(&menu)).unwrap();
        assert_eq!(button.get_menu().map(|menu| menu.id()), Some(menu.id()));
        assert_eq!(notify.count("menu"), 2, "GTK notifies menu on every set");
        assert!(button.arrow_button().widget().is_sensitive());

        let shown = Rc::new(Cell::new(0));
        let counter = shown.clone();
        button.connect_show_menu(move |_| counter.set(counter.get() + 1));
        let popped = button.show_menu().unwrap();
        assert_eq!(popped.map(|menu| menu.id()), Some(menu.id()));
        assert_eq!(shown.get(), 1);
        assert_eq!(class.count("show-menu"), 1);

        button.set_arrow_tooltip_text(Some("More")).unwrap();
        assert_eq!(button.arrow_tooltip(), Some(("More".to_owned(), false)));
        button
            .set_arrow_tooltip_markup(Some("<i>More</i>"))
            .unwrap();
        assert_eq!(
            button.arrow_tooltip(),
            Some(("<i>More</i>".to_owned(), true))
        );
        button.set_arrow_tooltip_text(None).unwrap();
        assert!(button.arrow_tooltip().is_none());
        button.set_menu(None).unwrap();
        assert!(button.get_menu().is_none());
        assert!(!button.arrow_button().widget().is_sensitive());
        let stock = MenuToolButton::new_from_stock(&environment, STOCK_OPEN).unwrap();
        assert_eq!(
            stock.tool_button().get_stock_id().as_deref(),
            Some(STOCK_OPEN)
        );
        let plain = MenuToolButton::new(&environment, None, None).unwrap();
        assert!(
            plain.show_menu().unwrap().is_none(),
            "no menu shows nothing"
        );

        let separator = SeparatorToolItem::new(&environment).unwrap();
        assert!(separator.get_draw());
        assert_eq!(
            &*separator.item().widget().get_name(),
            "GtkSeparatorToolItem"
        );
        let notify = NameLog::watch_widget(&separator.item().widget());
        separator.set_draw(false).unwrap();
        separator.set_draw(false).unwrap();
        assert!(!separator.get_draw());
        assert_eq!(notify.count("draw"), 1);
        assert!(
            separator
                .item()
                .retrieve_proxy_menu_item()
                .unwrap()
                .is_some(),
            "a separator proxies as a separator menu item"
        );

        OffscreenHost::cycle(&OwnedWidget::new(button.clone()));
        OffscreenHost::cycle(&OwnedWidget::new(separator.clone()));
        assert!(button.item().widget().is_destroyed());
        let _ = (button.get_menu(), separator.get_draw());
    });
}

#[test]
fn toolbar_defaults_items_properties_and_lifecycle() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let toolbar = Toolbar::new(&environment);
        assert_eq!(toolbar.orientation(), BoxOrientation::Horizontal);
        assert_eq!(toolbar.get_style(), ToolbarStyle::BothHorizontal);
        assert_eq!(toolbar.get_icon_size(), IconSize::LARGE_TOOLBAR);
        assert!(!toolbar.icon_size_set());
        assert!(toolbar.get_show_arrow());
        assert_eq!(toolbar.get_relief_style(), ButtonRelief::None);
        assert_eq!(toolbar.get_n_items(), 0);
        assert!(toolbar.get_nth_item(0).is_none());
        assert_eq!(&*toolbar.widget().get_name(), "GtkToolbar");

        let first = ToolButton::new(&environment, None, Some("First")).unwrap();
        let second = ToolButton::new(&environment, None, Some("Second")).unwrap();
        first.item().widget().show().unwrap();
        second.item().widget().show().unwrap();
        toolbar.insert(first.item(), -1).unwrap();
        toolbar.insert(second.item(), 0).unwrap();
        assert_eq!(toolbar.get_n_items(), 2);
        assert_eq!(toolbar.get_item_index(second.item()), Some(0));
        assert_eq!(toolbar.get_item_index(first.item()), Some(1));
        assert!(toolbar.get_nth_item(1).is_some());
        assert!(toolbar.get_nth_item(2).is_none());
        assert!(matches!(
            toolbar.insert(first.item(), 0),
            Err(ToolError::AlreadyParented)
        ));
        let stray = ToolItem::new(&environment).unwrap();
        assert!(toolbar.get_item_index(&stray).is_none());
        assert_eq!(
            first.item().get_toolbar_style(),
            ToolbarStyle::BothHorizontal
        );

        let notify = NameLog::watch_widget(&toolbar.widget());
        for _ in 0..2 {
            toolbar.set_style(ToolbarStyle::Icons).unwrap();
            toolbar.set_icon_size(IconSize::SMALL_TOOLBAR).unwrap();
            toolbar.set_show_arrow(false).unwrap();
        }
        assert_eq!(toolbar.get_style(), ToolbarStyle::Icons);
        assert_eq!(first.item().get_toolbar_style(), ToolbarStyle::Icons);
        assert_eq!(toolbar.get_icon_size(), IconSize::SMALL_TOOLBAR);
        assert_eq!(first.item().get_icon_size(), IconSize::SMALL_TOOLBAR);
        assert!(toolbar.icon_size_set() && !toolbar.get_show_arrow());
        for name in ["toolbar-style", "icon-size", "icon-size-set", "show-arrow"] {
            assert_eq!(notify.count(name), 1, "{name}");
        }
        assert!(matches!(
            toolbar.set_icon_size(IconSize::INVALID),
            Err(ToolError::InvalidSize)
        ));
        toolbar.unset_style().unwrap();
        toolbar.unset_icon_size().unwrap();
        assert_eq!(toolbar.get_style(), ToolbarStyle::BothHorizontal);
        assert_eq!(toolbar.get_icon_size(), IconSize::LARGE_TOOLBAR);
        assert!(!toolbar.icon_size_set());
        assert_eq!(
            toolbar.property(ToolbarProperty::ShowArrow),
            ToolbarPropertyValue::Boolean(false)
        );
        notify.clear();
        toolbar
            .set_property(
                ToolbarProperty::ShowArrow,
                ToolbarPropertyValue::Boolean(false),
            )
            .unwrap();
        assert_eq!(
            notify.count("show-arrow"),
            1,
            "property writes always notify"
        );
        assert!(matches!(
            toolbar.set_property(
                ToolbarProperty::IconSize,
                ToolbarPropertyValue::Boolean(true)
            ),
            Err(ToolError::WrongPropertyValue)
        ));
        toolbar.set_orientation(BoxOrientation::Vertical).unwrap();
        assert_eq!(first.item().get_orientation(), BoxOrientation::Vertical);
        toolbar.set_orientation(BoxOrientation::Horizontal).unwrap();

        // The fixture text services carry no character widths, so the homogeneous item limit
        // comes from explicit toolbar font metrics.
        let metrics = ToolbarFontMetrics::new(CHARACTER_WIDTH_PANGO).unwrap();
        toolbar.set_font_metrics(Some(metrics)).unwrap();
        assert!(ToolbarFontMetrics::new(-1).is_err());
        let highlighted = ToolItem::new(&environment).unwrap();
        toolbar
            .set_drop_highlight_item(Some(&highlighted), 1)
            .unwrap();
        assert!(toolbar.drop_highlight().is_some());
        toolbar.set_drop_highlight_item(None, 0).unwrap();

        let owned = OwnedWidget::new(toolbar.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert!(first.item().widget().get_mapped() && second.item().widget().get_mapped());
        let index = toolbar.get_drop_index(0, 0).unwrap();
        assert!(index <= toolbar.get_n_items());
        let removed = toolbar.remove(second.item()).unwrap();
        assert!(!removed.widget().get_mapped());
        assert_eq!(toolbar.get_n_items(), 1);
        host.unmap_and_destroy(&owned);
        assert!(toolbar.widget().is_destroyed());
        let _ = (toolbar.get_n_items(), toolbar.get_style());
    });
}

#[test]
fn tool_shell_queries_reach_the_toolbar_class() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let shell = Rc::new(CustomShell {
            text_group: SizeGroupRegistry::new()
                .create_group(SizeGroupMode::Both)
                .unwrap(),
            rebuilt: Cell::new(0),
        });
        let toolbar = Toolbar::with_class(&environment, shell.clone());
        let item = ToolButton::new(&environment, None, Some("Shell")).unwrap();
        toolbar.insert(item.item(), 0).unwrap();
        let item = item.item();
        assert_eq!(item.get_icon_size(), IconSize::DIALOG);
        assert_eq!(item.get_orientation(), BoxOrientation::Vertical);
        assert_eq!(item.get_toolbar_style(), ToolbarStyle::Text);
        assert_eq!(item.get_relief_style(), ButtonRelief::Normal);
        assert_eq!(item.get_text_orientation(), BoxOrientation::Vertical);
        assert_eq!(item.get_text_alignment(), SHELL_ALIGNMENT);
        assert_eq!(item.get_ellipsize_mode(), ProgressBarEllipsize::End);
        assert_eq!(
            item.get_text_size_group()
                .map(|group| group.mode().unwrap()),
            Some(SizeGroupMode::Both)
        );
        let before = shell.rebuilt.get();
        item.rebuild_menu().unwrap();
        assert_eq!(shell.rebuilt.get(), before + 1);

        let plain = Toolbar::new(&environment);
        let other = ToolItem::new(&environment).unwrap();
        plain.insert(&other, 0).unwrap();
        assert_eq!(other.get_text_alignment(), 0.5);
        assert_eq!(other.get_ellipsize_mode(), ProgressBarEllipsize::None);
        assert!(other.get_text_size_group().is_none());
        other.rebuild_menu().unwrap();
        plain.remove(&other).unwrap();
        assert_eq!(
            other.get_toolbar_style(),
            ToolbarStyle::Icons,
            "an orphan has no shell"
        );
    });
}

#[test]
fn tool_item_group_items_properties_and_lifecycle() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let group = ToolItemGroup::new(Some("Group"), &environment).unwrap();
        assert_eq!(group.get_label().as_deref(), Some("Group"));
        assert!(group.get_label_widget().is_some());
        assert!(!group.get_collapsed());
        assert_eq!(group.get_ellipsize(), ProgressBarEllipsize::None);
        // GTK's group header keeps the button's normal relief (gtk-k10 palette probe).
        assert_eq!(group.get_header_relief(), ButtonRelief::Normal);
        assert_eq!(group.get_n_items(), 0);
        assert!(group.get_nth_item(0).is_none());
        let unlabeled = ToolItemGroup::new(None, &environment).unwrap();
        assert!(unlabeled.get_label().is_none() && unlabeled.get_label_widget().is_none());

        let first = ToolButton::new(&environment, None, Some("A")).unwrap();
        let second = ToolButton::new(&environment, None, Some("B")).unwrap();
        first.item().widget().show().unwrap();
        second.item().widget().show().unwrap();
        group.insert(first.item(), -1).unwrap();
        group.insert(second.item(), -1).unwrap();
        assert_eq!(group.get_n_items(), 2);
        assert_eq!(group.get_item_position(second.item()), Some(1));
        group.set_item_position(second.item(), 0).unwrap();
        assert_eq!(group.get_item_position(second.item()), Some(0));
        group.set_item_position(second.item(), -1).unwrap();
        assert_eq!(
            group.get_item_position(second.item()),
            Some(1),
            "-1 moves to the end"
        );
        assert!(group.get_nth_item(1).is_some());

        let log = changed_log(|sink| {
            group.connect_changed(sink);
        });
        let notify = NameLog::watch_widget(&group.widget());
        for _ in 0..2 {
            group.set_collapsed(true).unwrap();
            group.set_ellipsize(ProgressBarEllipsize::End).unwrap();
            group.set_header_relief(ButtonRelief::None).unwrap();
        }
        assert!(group.get_collapsed());
        assert_eq!(group.get_ellipsize(), ProgressBarEllipsize::End);
        assert_eq!(group.get_header_relief(), ButtonRelief::None);
        for name in ["collapsed", "ellipsize", "header-relief"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(notify.count("collapsed"), 1);
        group.set_collapsed(false).unwrap();

        log.clear();
        group.set_label(Some("Renamed")).unwrap();
        assert_eq!(group.get_label().as_deref(), Some("Renamed"));
        assert_eq!(log.count("label-widget"), 1);
        let custom = shown_label("Custom");
        group.set_label_widget(Some(custom.clone())).unwrap();
        assert!(
            group
                .get_label_widget()
                .unwrap()
                .shares_object_with(&custom)
        );
        assert_eq!(group.get_label().as_deref(), Some("Custom"));
        group.set_label(None).unwrap();
        assert!(group.get_label_widget().is_none());
        assert!(group.get_drop_item(-1, -1).unwrap().is_none());

        let owned = OwnedWidget::new(group.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert!(first.item().widget().get_mapped());
        group.remove(first.item()).unwrap();
        assert_eq!(group.get_n_items(), 1);
        host.unmap_and_destroy(&owned);
        assert!(group.widget().is_destroyed());
        let _ = (group.get_collapsed(), group.get_label());
    });
}

#[test]
fn tool_palette_groups_styles_drag_and_lifecycle() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let palette = ToolPalette::new().unwrap();
        assert_eq!(palette.get_icon_size(), IconSize::SMALL_TOOLBAR);
        assert_eq!(DEFAULT_TOOL_PALETTE_ICON_SIZE, IconSize::SMALL_TOOLBAR);
        assert!(!palette.icon_size_set());
        assert_eq!(palette.get_style(), ToolbarStyle::Icons);
        assert_eq!(DEFAULT_TOOL_PALETTE_STYLE, ToolbarStyle::Icons);
        assert!(palette.groups().is_empty());
        assert_eq!(palette.get_drag_source(), ToolPaletteDragTargets::default());
        let _ = (palette.get_hadjustment(), palette.get_vadjustment());

        let first = ToolItemGroup::new(Some("First"), &environment).unwrap();
        let second = ToolItemGroup::new(Some("Second"), &environment).unwrap();
        let item = ToolButton::new(&environment, None, Some("Tool")).unwrap();
        item.item().widget().show().unwrap();
        first.insert(item.item(), -1).unwrap();
        first.widget().show().unwrap();
        second.widget().show().unwrap();
        palette.add_group(&first).unwrap();
        palette.add_group(&second).unwrap();
        assert_eq!(palette.get_group_position(&second), Some(1));
        // GTK 3.24.52 sorts the groups by positions it resets to their own indexes, so
        // set_group_position never reorders (probes gtk-k10 palette, gtk3-s05 tools5).
        palette.set_group_position(&second, 0).unwrap();
        assert_eq!(palette.get_group_position(&second), Some(1));
        palette.set_group_position(&first, -1).unwrap();
        assert_eq!(
            palette.get_group_position(&first),
            Some(0),
            "-1 keeps the order too"
        );
        let stray = ToolItemGroup::new(None, &environment).unwrap();
        assert!(palette.get_group_position(&stray).is_none());
        assert!(matches!(
            palette.set_group_position(&stray, 0),
            Err(ToolError::MissingItem)
        ));
        assert!(!palette.get_exclusive(&first).unwrap() && !palette.get_expand(&first).unwrap());
        palette.set_exclusive(&first, true).unwrap();
        palette.set_expand(&first, true).unwrap();
        assert!(palette.get_exclusive(&first).unwrap() && palette.get_expand(&first).unwrap());
        assert!(palette.get_exclusive(&stray).is_err());

        let log = changed_log(|sink| {
            palette.connect_changed(sink);
        });
        for _ in 0..2 {
            palette.set_icon_size(IconSize::MENU).unwrap();
            palette.set_style(ToolbarStyle::Text).unwrap();
        }
        assert_eq!(palette.get_icon_size(), IconSize::MENU);
        assert!(palette.icon_size_set());
        assert_eq!(palette.get_style(), ToolbarStyle::Text);
        assert_eq!(item.item().get_toolbar_style(), ToolbarStyle::Text);
        for name in ["icon-size", "icon-size-set", "toolbar-style"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert!(matches!(
            palette.set_icon_size(IconSize::INVALID),
            Err(ToolError::InvalidSize)
        ));
        palette.unset_icon_size().unwrap();
        palette.unset_style().unwrap();
        assert_eq!(palette.get_icon_size(), DEFAULT_TOOL_PALETTE_ICON_SIZE);
        assert!(!palette.icon_size_set());
        assert_eq!(palette.get_style(), DEFAULT_TOOL_PALETTE_STYLE);

        palette
            .set_drag_source(ToolPaletteDragTargets::ITEMS)
            .unwrap();
        palette
            .set_drag_source(ToolPaletteDragTargets::GROUPS)
            .unwrap();
        assert!(
            palette
                .get_drag_source()
                .contains(ToolPaletteDragTargets::ALL)
        );
        assert_ne!(
            ToolPalette::get_drag_target_item().mime_type,
            ToolPalette::get_drag_target_group().mime_type
        );
        let target = Label::new("Target");
        palette
            .add_drag_dest(
                target.widget(),
                WidgetDragDefaults::ALL,
                ToolPaletteDragTargets::ITEMS,
                GdkDragActions::new([GdkDragAction::Copy]),
            )
            .unwrap();
        assert!(target.widget().drag_dest_get_target_list().is_some());
        let foreign = SelectionData::new(
            SelectionTarget::new("PRIMARY").unwrap(),
            SelectionTarget::new(ToolPalette::get_drag_target_item().mime_type).unwrap(),
        );
        assert!(
            palette.get_drag_item(&foreign).is_none(),
            "empty data names no item"
        );
        assert!(palette.get_drop_group(-1, -1).unwrap().is_none());
        assert!(palette.get_drop_item(-1, -1).unwrap().is_none());

        let owned = OwnedWidget::new(palette.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert!(first.widget().get_mapped());
        let removed = palette.remove_group(&second).unwrap();
        assert!(!removed.widget().get_mapped());
        assert_eq!(palette.groups().len(), 1);
        host.unmap_and_destroy(&owned);
        assert!(palette.widget().is_destroyed());
        let _ = (palette.get_icon_size(), palette.groups());
    });
}
