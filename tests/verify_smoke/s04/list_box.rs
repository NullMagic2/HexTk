//! Module: hex_toolkit.tests.verify_smoke.s04.list_box
//! Purpose: Smoke ListBox and ListBoxRow.
//! Created: 2026-11-16
//! Architecture: Lists hold plain labels (wrapped in implicit rows) and explicit rows, run the
//! shared offscreen host lifecycle and report policy and row flag changes through their own
//! change signals.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::list_box::{ListBox, ListBoxPolicyChange, ListBoxRow, ListBoxRowProperty};
use hex_toolkit::list_model::ListModel;
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::widget::{Label, WidgetStateFlags};
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use std::cell::Cell;
use std::rc::Rc;

const MODEL_ITEMS: [&str; 3] = ["alpha", "beta", "gamma"];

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

fn counter() -> (Rc<Cell<usize>>, impl Fn() + 'static) {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    (count, move || sink.set(sink.get() + 1))
}

#[test]
fn list_box_row_defaults_round_trips_and_activate() {
    on_scenario_stack(|| {
        let row = ListBoxRow::new();
        assert!(row.activatable() && row.selectable());
        assert!(!row.is_selected());
        assert!(row.header().is_none() && row.child().is_none());
        assert_eq!(row.index(), -1, "an unparented row has no index");
        assert!(row.list_box().is_none());
        assert_eq!(row.widget().style_class().get_type_name(), "GtkListBoxRow");

        let log = NameLog::default();
        let sink = log.clone();
        row.connect_property_changed(move |change| {
            sink.push(match change.property {
                ListBoxRowProperty::Activatable => "activatable",
                ListBoxRowProperty::Selectable => "selectable",
            })
        });
        for _ in 0..2 {
            row.set_activatable(false).unwrap();
            row.set_selectable(false).unwrap();
        }
        assert!(!row.activatable() && !row.selectable());
        assert_eq!(log.count("activatable"), 1);
        assert_eq!(log.count("selectable"), 1);

        let header = label("header");
        row.set_header(Some(header.clone())).unwrap();
        assert!(
            row.header().is_some_and(|current| same_widget(
                &current.widget_state(),
                &header.widget_state()
            ))
        );
        row.set_header(None).unwrap();
        assert!(row.header().is_none());
        row.set_child(Some(label("content"))).unwrap();
        assert!(row.child().is_some());
        row.changed().unwrap();

        let (activations, bump) = counter();
        row.connect_activate(move |_| bump());
        row.activate().unwrap();
        assert_eq!(activations.get(), 1);

        OffscreenHost::cycle(&shown(row.clone()));
        assert!(row.child().is_none(), "destroy drops the child");
        assert!(!row.selectable(), "getters after destroy");
        assert_eq!(row.index(), -1);
    });
}

#[test]
fn list_box_rows_selection_and_policies() {
    on_scenario_stack(|| {
        let list = ListBox::new();
        assert_eq!(list.selection_mode(), ListSelectionMode::Single);
        assert!(list.activate_on_single_click());
        assert!(list.rows().is_empty());
        assert!(list.selected_row().is_none() && list.selected_rows().is_empty());
        assert!(list.adjustment().is_none());
        assert!(list.row_at_index(0).is_none() && list.row_at_index(-1).is_none());

        let policy = NameLog::default();
        let sink = policy.clone();
        list.connect_policy_changed(move |change| {
            sink.push(match change {
                ListBoxPolicyChange::SelectionMode(_) => "selection-mode",
                ListBoxPolicyChange::ActivateOnSingleClick(_) => "activate-on-single-click",
            })
        });
        for _ in 0..2 {
            list.set_activate_on_single_click(false);
        }
        assert!(!list.activate_on_single_click());
        assert_eq!(policy.count("activate-on-single-click"), 1);

        let middle = list.insert(label("middle"), -1).unwrap();
        let first = list.prepend(label("first")).unwrap();
        let last = list.insert(label("last"), i32::MAX).unwrap();
        let explicit = ListBoxRow::new();
        explicit.set_child(Some(label("explicit"))).unwrap();
        explicit.widget().show().unwrap();
        let returned = list.insert(OwnedWidget::new(explicit.clone()), 1).unwrap();
        assert!(returned.same_row(&explicit), "a row is admitted as itself");
        assert!(list.insert(OwnedWidget::new(explicit.clone()), 0).is_err());
        assert_eq!(list.rows().len(), 4);
        for (index, row) in [&first, &explicit, &middle, &last].into_iter().enumerate() {
            assert_eq!(row.index(), index as i32);
            assert!(list.row_at_index(index as i32).unwrap().same_row(row));
        }
        assert!(middle.list_box().is_some());

        let (selected, bump_selected) = counter();
        list.connect_row_selected(move |_| bump_selected());
        let (changed, bump_changed) = counter();
        list.connect_selected_rows_changed(move |_| bump_changed());
        list.select_row(Some(&middle)).unwrap();
        list.select_row(Some(&middle)).unwrap();
        assert!(middle.is_selected());
        assert!(list.selected_row().unwrap().same_row(&middle));
        assert!(
            middle
                .widget()
                .get_state_flags()
                .contains(WidgetStateFlags::SELECTED)
        );
        assert_eq!((selected.get(), changed.get()), (1, 1));
        list.unselect_row(&middle).unwrap();
        assert!(list.selected_row().is_none());
        let stranger = ListBoxRow::new();
        assert!(list.select_row(Some(&stranger)).is_err(), "foreign row");

        list.set_selection_mode(ListSelectionMode::Multiple)
            .unwrap();
        list.set_selection_mode(ListSelectionMode::Multiple)
            .unwrap();
        assert_eq!(policy.count("selection-mode"), 1);
        list.select_all().unwrap();
        assert_eq!(list.selected_rows().len(), 4);
        let mut visited = 0;
        assert_eq!(list.selected_foreach(|_, _| visited += 1), 4);
        assert_eq!(visited, 4);
        list.unselect_all().unwrap();
        assert!(list.selected_rows().is_empty());
        list.set_selection_mode(ListSelectionMode::None).unwrap();
        list.select_row(Some(&first)).unwrap();
        assert!(!first.is_selected(), "mode none selects nothing");

        list.drag_highlight_row(&last).unwrap();
        assert!(
            last.widget()
                .get_state_flags()
                .contains(WidgetStateFlags::DROP_ACTIVE)
        );
        list.drag_unhighlight_row().unwrap();
        assert!(
            !last
                .widget()
                .get_state_flags()
                .contains(WidgetStateFlags::DROP_ACTIVE)
        );
        list.drag_unhighlight_row().unwrap();

        let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
        list.set_adjustment(Some(adjustment));
        assert!(list.adjustment().is_some());
        list.set_adjustment(None);
        assert!(list.adjustment().is_none());

        list.remove(&explicit).unwrap();
        assert_eq!(explicit.index(), -1);
        assert!(list.remove(&explicit).is_err(), "a row is removed once");
        assert_eq!(list.rows().len(), 3);
    });
}

#[test]
fn list_box_sort_filter_headers_model_and_lifecycle() {
    on_scenario_stack(|| {
        let list = ListBox::new();
        let rows: Vec<_> = MODEL_ITEMS
            .iter()
            .map(|text| list.insert(label(text), -1).unwrap())
            .collect();
        list.set_sort_func(Some(Rc::new(|left: &ListBoxRow, right: &ListBoxRow| {
            right.widget().get_name().cmp(&left.widget().get_name())
        })))
        .unwrap();
        for (index, row) in rows.iter().enumerate() {
            row.widget().set_name(Some(MODEL_ITEMS[index])).unwrap();
        }
        list.invalidate_sort().unwrap();
        assert!(
            list.row_at_index(0).unwrap().same_row(&rows[2]),
            "descending"
        );
        list.set_sort_func(None).unwrap();

        list.set_filter_func(Some(Rc::new(|row: &ListBoxRow| row.index() != 0)))
            .unwrap();
        list.invalidate_filter().unwrap();
        let head = list.row_at_index(0).unwrap();
        assert!(
            !head.widget().is_child_visible(),
            "filtered rows are hidden"
        );
        assert!(list.row_at_index(1).unwrap().widget().is_child_visible());
        list.set_filter_func(None).unwrap();
        assert!(head.widget().is_child_visible());

        let (headers, bump) = counter();
        list.set_header_func(Some(Rc::new(
            move |row: &ListBoxRow, before: Option<&ListBoxRow>| {
                bump();
                if before.is_none() {
                    let _ = row.set_header(Some(label("top")));
                }
            },
        )))
        .unwrap();
        list.widget().show().unwrap();
        list.invalidate_headers().unwrap();
        assert!(headers.get() >= 1, "header func runs for visible rows");
        list.set_header_func(None).unwrap();

        let placeholder = label("empty");
        list.set_placeholder(Some(placeholder.clone())).unwrap();
        assert!(
            !placeholder.widget_state().is_child_visible(),
            "rows hide it"
        );

        let model = ListModel::<String>::new();
        for text in MODEL_ITEMS {
            model.append(text.to_owned()).unwrap();
        }
        list.bind_model(&model, |text: &Rc<String>| Ok(label(text)))
            .unwrap();
        assert_eq!(list.rows().len(), MODEL_ITEMS.len());
        model.append("delta".to_owned()).unwrap();
        assert_eq!(
            list.rows().len(),
            MODEL_ITEMS.len() + 1,
            "model changes add rows"
        );
        list.unbind_model().unwrap();
        assert!(list.rows().is_empty());
        assert!(
            placeholder.widget_state().is_child_visible(),
            "empty list shows it"
        );
        list.insert(label("kept"), -1).unwrap();

        OffscreenHost::cycle(&shown(list.clone()));
        assert!(list.rows().is_empty(), "destroy drops rows");
        assert_eq!(
            list.selection_mode(),
            ListSelectionMode::Single,
            "getters after destroy"
        );
    });
}
