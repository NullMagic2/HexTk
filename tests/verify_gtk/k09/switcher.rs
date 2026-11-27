//! Module: hex_toolkit.tests.verify_gtk.k09.switcher
//! Purpose: Prove GtkStackSwitcher buttons and GtkStackSidebar rows follow their stack's pages
//! (titles, visibility, the visible page, removal, unbinding) like GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/switcher.out (V/probes/gtk-k09/switcher.c): after each
//! step, the switcher's buttons in order (label text, "hidden" for an untitled page, "*" on the
//! active one) and the sidebar's visible rows ("*" on the selected one).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::{KEY_FIELDS, kid};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::Label;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::stack::{Stack, StackChildProperty, StackChildPropertyValue};
use hex_toolkit::stack_sidebar::StackSidebar;
use hex_toolkit::stack_switcher::StackSwitcher;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/switcher.out");

/// The text of the first Label in the body or its children.
fn label_text(body: &OwnedWidget) -> Option<String> {
    if let Some(label) = body.downcast_ref::<Label>() {
        return Some(label.text());
    }
    body.children().ok()?.iter().find_map(label_text)
}

fn buttons(switcher: &StackSwitcher) -> String {
    let Some(body) = switcher.widget().owned_body() else {
        return "-".to_owned();
    };
    let parts: Vec<String> = body
        .children()
        .unwrap_or_default()
        .iter()
        .map(|child| {
            let shown = child.widget_state().is_visible();
            let text = label_text(child).unwrap_or_else(|| "-".to_owned());
            let active = child
                .downcast_ref::<RadioButton>()
                .is_some_and(RadioButton::is_active);
            format!(
                "{}{}",
                if shown { text } else { "hidden".to_owned() },
                if active { "*" } else { "" }
            )
        })
        .collect();
    if parts.is_empty() {
        "-".to_owned()
    } else {
        parts.join(",")
    }
}

fn rows(sidebar: &StackSidebar) -> String {
    let parts: Vec<String> = sidebar
        .list()
        .rows()
        .iter()
        .filter(|row| row.widget().is_visible())
        .map(|row| {
            let text = row.child().and_then(|c| label_text(&c)).unwrap_or_default();
            format!("{text}{}", if row.is_selected() { "*" } else { "" })
        })
        .collect();
    if parts.is_empty() {
        "-".to_owned()
    } else {
        parts.join(",")
    }
}

#[test]
fn stack_switcher_buttons_and_sidebar_rows_follow_the_pages_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("stack switcher and sidebar contents");
        let log = Log::default();
        let stack = Stack::new();
        let _owned = OwnedWidget::new(stack.clone());
        let a = stack
            .add_titled(kid("a", &log), "a".to_owned(), "A".to_owned())
            .unwrap();
        let b = stack
            .add_titled(kid("b", &log), "b".to_owned(), "B".to_owned())
            .unwrap();
        let c = stack.add_named(kid("c", &log), "c".to_owned()).unwrap();
        let switcher = StackSwitcher::new().unwrap();
        let sidebar = StackSidebar::new().unwrap();
        let (_sw, _sb) = (
            OwnedWidget::new(switcher.clone()),
            OwnedWidget::new(sidebar.clone()),
        );
        let step = |name: &str, sweep: &mut Sweep| {
            let want = table.want(&format!("switcher|{name}"));
            sweep.check(name, "switcher", buttons(&switcher).as_str(), want);
            let want = table.want(&format!("sidebar|{name}"));
            sweep.check(name, "sidebar", rows(&sidebar).as_str(), want);
        };
        switcher.set_stack(Some(&stack)).unwrap();
        sidebar.set_stack(Some(&stack)).unwrap();
        step("bound", &mut sweep);
        stack.set_visible_child(b).unwrap();
        step("visible b", &mut sweep);
        let title = |text: &str| StackChildPropertyValue::Text(Some(text.to_owned()));
        stack
            .set_child_property(c, StackChildProperty::Title, title("C"))
            .unwrap();
        step("title c", &mut sweep);
        stack
            .set_child_property(a, StackChildProperty::Title, title("X"))
            .unwrap();
        step("retitle a", &mut sweep);
        stack.remove(b).unwrap();
        step("remove b", &mut sweep);
        switcher.set_stack(None).unwrap();
        sidebar.set_stack(None).unwrap();
        step("unbound", &mut sweep);
        sweep.finish();
    });
}
