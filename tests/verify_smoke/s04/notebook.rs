//! Module: hex_toolkit.tests.verify_smoke.s04.notebook
//! Purpose: Smoke Notebook pages, tab and menu labels, properties, popup and lifecycle.
//! Created: 2026-11-16
//! Architecture: Pages are labels in the shared offscreen host; notify names come from the
//! notebook property signal and from child notify on page contents.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::notebook::{
    Notebook, NotebookPageEventKind, NotebookProperty, NotebookPropertyValue, NotebookTabLabel,
    NotebookTabPosition,
};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBoxPack;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use std::cell::RefCell;
use std::rc::Rc;

const GROUP_NAME: &str = "smoke-group";

fn label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn shown(object: impl WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

fn property_name(property: NotebookProperty) -> &'static str {
    match property {
        NotebookProperty::Page => "page",
        NotebookProperty::ShowTabs => "show-tabs",
        NotebookProperty::ShowBorder => "show-border",
        NotebookProperty::Scrollable => "scrollable",
        NotebookProperty::TabPosition => "tab-pos",
        NotebookProperty::GroupName => "group-name",
        NotebookProperty::EnablePopup => "enable-popup",
    }
}

#[test]
fn notebook_defaults_and_property_round_trips() {
    on_scenario_stack(|| {
        let notebook = Notebook::new();
        assert_eq!(notebook.n_pages(), 0);
        assert_eq!(notebook.current_page(), -1);
        assert!(notebook.show_tabs() && notebook.show_border());
        assert!(!notebook.get_scrollable());
        assert_eq!(notebook.tab_position(), NotebookTabPosition::Top);
        assert!(notebook.group_name().is_none());
        assert!(!notebook.popup_enabled() && notebook.popup_menu().is_none());
        assert_eq!(
            notebook.get_tab_hborder(),
            0,
            "deprecated query returns zero"
        );
        assert_eq!(notebook.get_tab_vborder(), 0);
        assert!(notebook.nth_page(0).is_none() && notebook.nth_page(-1).is_none());
        assert!(notebook.get_action_widget(WidgetBoxPack::Start).is_none());
        assert_eq!(
            notebook.property_value(NotebookProperty::Page),
            NotebookPropertyValue::Page(-1)
        );

        let log = NameLog::default();
        let sink = log.clone();
        notebook.connect_property_changed(move |change| sink.push(property_name(change.property)));
        for _ in 0..2 {
            notebook.set_show_tabs(false).unwrap();
            notebook.set_show_border(false).unwrap();
            notebook.set_scrollable(true).unwrap();
            notebook
                .set_tab_position(NotebookTabPosition::Left)
                .unwrap();
            notebook.set_group_name(Some(GROUP_NAME)).unwrap();
            notebook.popup_enable().unwrap();
        }
        assert!(!notebook.show_tabs() && !notebook.show_border());
        assert!(notebook.get_scrollable());
        assert_eq!(notebook.tab_position(), NotebookTabPosition::Left);
        assert_eq!(notebook.group_name().as_deref(), Some(GROUP_NAME));
        assert!(notebook.popup_enabled() && notebook.popup_menu().is_some());
        for name in [
            "show-tabs",
            "show-border",
            "scrollable",
            "tab-pos",
            "group-name",
            "enable-popup",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(
            notebook.property_value(NotebookProperty::GroupName),
            NotebookPropertyValue::Text(Some(GROUP_NAME.to_owned()))
        );
        notebook
            .set_property_value(
                NotebookProperty::EnablePopup,
                NotebookPropertyValue::Boolean(false),
            )
            .unwrap();
        assert!(!notebook.popup_enabled());
        notebook.popup_disable().unwrap();
        assert_eq!(log.count("enable-popup"), 2);
        notebook.set_group_name(None).unwrap();
        assert!(notebook.group_name().is_none());
        assert!(
            notebook
                .set_property_value(NotebookProperty::ShowTabs, NotebookPropertyValue::Page(0))
                .is_err()
        );
    });
}

#[test]
fn notebook_pages_labels_and_navigation() {
    on_scenario_stack(|| {
        let notebook = Notebook::new();
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        notebook.connect_page_event(move |event| sink.borrow_mut().push(event.kind));
        let switches = Rc::new(RefCell::new(Vec::new()));
        let sink = switches.clone();
        notebook.connect_switch_page(move |request| sink.borrow_mut().push(request.index));

        let first = label("first");
        let first_tab = label("Tab one");
        let first_id = notebook.append_page(&first, &first_tab).unwrap();
        assert_eq!(notebook.current_page(), 0, "the first page becomes current");
        let second = label("second");
        let second_id = notebook
            .append_page(&second, NotebookTabLabel::Automatic)
            .unwrap();
        let zeroth = label("zeroth");
        let zeroth_id = notebook.prepend_page(&zeroth, &label("Tab zero")).unwrap();
        let menu_label = label("Menu");
        let inserted = label("inserted");
        let inserted_id = notebook
            .insert_page_menu(&inserted, &label("Tab ins"), Some(&menu_label), 1)
            .unwrap();
        let appended_menu = notebook
            .append_page_menu(&label("menu end"), None::<&OwnedWidget>, None)
            .unwrap();
        let prepended_menu = notebook
            .prepend_page_menu(&label("menu start"), None::<&OwnedWidget>, None)
            .unwrap();
        assert_eq!(notebook.n_pages(), 6);
        assert!(
            notebook.append_page(&first, &label("dup")).is_err(),
            "one page per body"
        );
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter(|kind| **kind == NotebookPageEventKind::Added)
                .count(),
            6
        );
        assert_eq!(notebook.page_num(zeroth_id).unwrap(), 1);
        assert_eq!(notebook.page_num(inserted_id).unwrap(), 2);
        assert_eq!(notebook.page_num(first_id).unwrap(), 3);
        assert!(same_widget(
            &notebook.nth_page(3).unwrap().content.widget,
            &first.widget_state()
        ));
        assert!(
            notebook.nth_page(-1).unwrap().id == appended_menu,
            "negative is last"
        );
        assert!(notebook.nth_page(99).is_none());

        assert!(
            notebook.get_tab_label(second_id).unwrap().is_none(),
            "automatic tab"
        );
        assert!(notebook.tab_label_text(second_id).unwrap().is_none());
        assert!(same_widget(
            &notebook
                .get_tab_label(first_id)
                .unwrap()
                .unwrap()
                .widget_state(),
            &first_tab.widget_state()
        ));
        assert_eq!(
            notebook.tab_label_text(first_id).unwrap().as_deref(),
            Some("Tab one")
        );
        notebook.set_tab_label_text(second_id, "Tab two").unwrap();
        assert_eq!(
            notebook.tab_label_text(second_id).unwrap().as_deref(),
            Some("Tab two")
        );
        notebook
            .set_tab_label(second_id, None::<&OwnedWidget>)
            .unwrap();
        assert!(notebook.get_tab_label(second_id).unwrap().is_none());
        assert_eq!(
            notebook.menu_label_text(inserted_id).unwrap().as_deref(),
            Some("Menu")
        );
        assert!(notebook.menu_label(first_id).unwrap().is_none());
        notebook
            .set_menu_label_text(first_id, Some("First menu"))
            .unwrap();
        assert_eq!(
            notebook.menu_label_text(first_id).unwrap().as_deref(),
            Some("First menu")
        );
        notebook.set_menu_label(first_id, None).unwrap();
        assert!(notebook.menu_label(first_id).unwrap().is_none());

        let child_log = NameLog::default();
        let sink = child_log.clone();
        first
            .widget_state()
            .connect_child_notify(move |change| sink.push(&change.property))
            .unwrap();
        assert!(!notebook.tab_reorderable(first_id).unwrap());
        assert!(!notebook.tab_detachable(first_id).unwrap());
        for _ in 0..2 {
            notebook.set_tab_reorderable(first_id, true).unwrap();
            notebook.set_tab_detachable(first_id, true).unwrap();
        }
        assert!(notebook.tab_reorderable(first_id).unwrap());
        assert!(notebook.tab_detachable(first_id).unwrap());
        assert_eq!(child_log.count("reorderable"), 1);
        assert_eq!(child_log.count("detachable"), 1);

        notebook.reorder_page(first_id, 0).unwrap();
        assert_eq!(notebook.page_num(first_id).unwrap(), 0);
        assert!(child_log.count("position") >= 1);
        assert!(events.borrow().contains(&NotebookPageEventKind::Reordered));

        switches.borrow_mut().clear();
        notebook.set_current_page(2).unwrap();
        assert_eq!(notebook.current_page(), 2);
        notebook.set_current_page(99).unwrap();
        assert_eq!(notebook.current_page(), 2, "a missing index is ignored");
        notebook.next_page().unwrap();
        assert_eq!(notebook.current_page(), 3);
        notebook.prev_page().unwrap();
        notebook.prev_page().unwrap();
        assert_eq!(notebook.current_page(), 1);
        notebook.set_current_page(-1).unwrap();
        assert_eq!(notebook.current_page(), 5, "negative selects the last page");
        notebook.next_page().unwrap();
        assert_eq!(notebook.current_page(), 5, "no wrap past the end");
        assert_eq!(*switches.borrow(), [2, 3, 2, 1, 5]);

        let removed = notebook.remove_page(prepended_menu).unwrap();
        assert_eq!(removed.id, prepended_menu);
        assert!(
            notebook.remove_page(prepended_menu).is_err(),
            "a page is removed once"
        );
        assert!(events.borrow().contains(&NotebookPageEventKind::Removed));
        let detached = notebook.detach_tab(appended_menu).unwrap();
        assert_eq!(detached.id, appended_menu);
        assert_eq!(notebook.n_pages(), 4);
    });
}

#[test]
fn notebook_action_widgets_popup_and_lifecycle() {
    on_scenario_stack(|| {
        let notebook = Notebook::new();
        notebook.append_page(&label("one"), &label("One")).unwrap();
        let two = notebook.append_page(&label("two"), &label("Two")).unwrap();
        let action = label("action");
        notebook
            .set_action_widget(Some(&action), WidgetBoxPack::End)
            .unwrap();
        assert!(
            notebook
                .get_action_widget(WidgetBoxPack::End)
                .is_some_and(|current| same_widget(
                    &current.widget_state(),
                    &action.widget_state()
                ))
        );
        assert!(notebook.get_action_widget(WidgetBoxPack::Start).is_none());
        notebook.popup_enable().unwrap();
        notebook.set_current_page(1).unwrap();

        let host = OffscreenHost::new();
        let owned = shown(notebook.clone());
        host.map(&owned);
        assert_eq!(notebook.current_page(), 1);
        assert!(notebook.nth_page(1).unwrap().content.widget.get_mapped());
        assert!(!notebook.nth_page(0).unwrap().content.widget.get_mapped());
        notebook.remove_page(two).unwrap();
        assert_eq!(
            notebook.current_page(),
            0,
            "removing the current page moves back"
        );
        notebook
            .set_action_widget(None, WidgetBoxPack::End)
            .unwrap();
        assert!(notebook.get_action_widget(WidgetBoxPack::End).is_none());
        host.unmap_and_destroy(&owned);
        assert_eq!(notebook.n_pages(), 0, "destroy drops pages");
        assert!(notebook.show_tabs(), "getters after destroy");
        assert!(
            notebook
                .append_page(&label("late"), &label("Late"))
                .is_err()
        );
        assert!(notebook.popup_enable().is_err());
    });
}
