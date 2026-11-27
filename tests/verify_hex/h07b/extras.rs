//! Module: hex_toolkit.tests.verify_hex.h07b.extras
//! Purpose: Verify sort-proxy tie stability, filter change callbacks, box center replacement and
//! traversal with packing reorders, and scrolled-window internal traversal of hidden bars.
//! Created: 2026-11-24
//! Architecture: Models hold (key, name) pairs so equal keys expose tie order; containers hold
//! named support Leaf children so traversal order reads as names.

use crate::hex_h07_support::{Log, all_children_names, leaf, owned};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::tree_model::{TreeModel, TreeRowSnapshot};
use hex_toolkit::tree_model_filter::TreeModelFilter;
use hex_toolkit::tree_model_sort::{TreeModelSort, TreeSortOrder, TreeSortPolicy};
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxPack};
use hex_toolkit::widget_object::OwnedWidget;

type Row = TreeRowSnapshot<(u8, &'static str)>;

fn sorted(sort: &TreeModelSort<(u8, &'static str)>) -> Vec<&'static str> {
    sort.snapshot()
        .unwrap()
        .rows()
        .iter()
        .map(|row| row.source.value.1)
        .collect()
}

#[test]
fn sort_ties_keep_source_order_in_both_directions_and_reset_restores_source_order() {
    let source = TreeModel::new();
    for row in [(2, "b1"), (1, "a1"), (2, "b2"), (1, "a2")] {
        source.append(None, row).unwrap();
    }
    let sort = TreeModelSort::new(source.clone()).unwrap();
    let by_key = |order| {
        TreeSortPolicy::compared(order, |left: &Row, right: &Row| {
            left.value.0.cmp(&right.value.0)
        })
    };
    sort.set_policy(by_key(TreeSortOrder::Ascending)).unwrap();
    assert_eq!(
        sorted(&sort),
        ["a1", "a2", "b1", "b2"],
        "equal keys keep source order"
    );
    sort.set_policy(by_key(TreeSortOrder::Descending)).unwrap();
    assert_eq!(
        sorted(&sort),
        ["b1", "b2", "a1", "a2"],
        "descending reverses keys, not ties"
    );
    let snapshot = sort.historical_snapshot();
    source.append(None, (2, "b3")).unwrap();
    assert_eq!(
        sorted(&sort),
        ["b1", "b2", "b3", "a1", "a2"],
        "a new equal row lands after its equals"
    );
    assert_eq!(snapshot.len(), 4, "earlier images are not rewritten");
    sort.reset().unwrap();
    assert_eq!(
        sorted(&sort),
        ["b1", "a1", "b2", "a2", "b3"],
        "reset restores source order"
    );
    assert_eq!(
        source
            .children(None)
            .unwrap()
            .iter()
            .map(|row| row.value.1)
            .collect::<Vec<_>>(),
        ["b1", "a1", "b2", "a2", "b3"],
        "sorting never mutates the source"
    );
    assert!(matches!(
        sort.policy(),
        TreeSortPolicy::SourceOrder(TreeSortOrder::Ascending)
    ));
}

#[test]
fn filter_change_callbacks_carry_both_projections_and_disconnect_exactly_once() {
    let source = TreeModel::new();
    let a = source.append(None, "a").unwrap();
    let filter = TreeModelFilter::new(&source, None, |row: &TreeRowSnapshot<&'static str>| {
        *row.value != "hidden"
    })
    .unwrap();
    filter.snapshot().unwrap();
    let log = Log::default();
    let sink = log.clone();
    let handler = filter.connect_changed(move |change| {
        sink.push(format!("{}->{}", change.before.len(), change.after.len()))
    });
    let sink = log.clone();
    let rows = filter.connect_row_signal(move |signal| {
        sink.push(format!("{signal:?}").split(' ').next().unwrap().to_owned())
    });
    source.append(None, "b").unwrap();
    source.append(None, "hidden").unwrap();
    let entries = log.take();
    assert!(entries.contains(&"1->2".to_owned()), "{entries:?}");
    assert!(entries.contains(&"RowInserted".to_owned()), "{entries:?}");
    assert!(
        !entries.iter().any(|entry| entry == "2->3"),
        "a hidden insertion changes no projection: {entries:?}"
    );
    assert!(filter.disconnect_changed(handler));
    assert!(!filter.disconnect_changed(handler));
    assert!(filter.disconnect_row_signal(rows));
    assert!(!filter.disconnect_row_signal(rows));
    source.remove(a).unwrap();
    assert!(log.names().is_empty(), "nothing after disconnection");
    assert!(filter.is_current());
    assert_eq!(filter.snapshot().unwrap().len(), 1);
}

#[test]
fn box_centers_replace_through_removal_and_traverse_between_start_and_reversed_end() {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.widget().show().unwrap();
    let (s1, s2, e1, e2) = (
        leaf("s1", 1, 1),
        leaf("s2", 1, 1),
        leaf("e1", 1, 1),
        leaf("e2", 1, 1),
    );
    let id_s1 = row.pack_start(owned(&s1), false, false, 0).unwrap();
    row.pack_start(owned(&s2), true, true, 3).unwrap();
    row.pack_end(owned(&e1), false, false, 0).unwrap();
    row.pack_end(owned(&e2), false, false, 0).unwrap();
    let center = leaf("center", 1, 1);
    let center_body = owned(&center);
    let first = row.set_center_widget(Some(&center_body)).unwrap().unwrap();
    assert_eq!(
        all_children_names(&OwnedWidget::new(row.clone())),
        ["s1", "s2", "center", "e2", "e1"],
        "Start children, then the center, then End children reversed"
    );
    let log = Log::default();
    let sink = log.clone();
    row.connect_changed(move |change| sink.push(format!("{:?}", change.kind)));
    let again = row.set_center_widget(Some(&center_body)).unwrap().unwrap();
    assert_ne!(
        again, first,
        "the same body is removed and freshly admitted"
    );
    assert_eq!(row.center_child_id(), Some(again));
    assert!(
        log.len() >= 2,
        "removal and adoption are separate commits: {:?}",
        log.names()
    );
    row.reorder_child(id_s1, 5).unwrap();
    assert_eq!(
        row.center_child_id(),
        Some(again),
        "reordering keeps the center identity"
    );
    assert_eq!(
        all_children_names(&OwnedWidget::new(row.clone()))[..3],
        ["s2", "s1", "center"]
    );
    let packing = row.query_child_packing(id_s1).unwrap();
    assert_eq!(
        (packing.pack, packing.expand, packing.padding),
        (WidgetBoxPack::Start, false, 0)
    );
    center.destroy();
    assert_eq!(
        row.center_child_id(),
        None,
        "a destroyed center is released"
    );
    assert_eq!(row.set_center_widget(None).unwrap(), None);
    row.widget().destroy();
    assert!(s1.is_destroyed() && e2.is_destroyed());
    let late = row.pack_start(owned(&leaf("late", 1, 1)), false, false, 0);
    assert!(
        matches!(&late, Err(error) if format!("{error:?}").contains("Destroyed")),
        "{late:?}"
    );
}

#[test]
fn scrolled_window_traversal_lists_hidden_scrollbars_and_the_current_body() {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.widget().show().unwrap();
    scrolled
        .hscrollbar()
        .widget()
        .set_name(Some("hbar"))
        .unwrap();
    scrolled
        .vscrollbar()
        .widget()
        .set_name(Some("vbar"))
        .unwrap();
    assert_eq!(
        all_children_names(&OwnedWidget::new(scrolled.clone())),
        ["vbar", "hbar"],
        "no body yet"
    );
    scrolled.hscrollbar().widget().hide().unwrap();
    scrolled.vscrollbar().widget().hide().unwrap();
    let body = leaf("body", 10, 10);
    scrolled.add_with_viewport(owned(&body)).unwrap();
    scrolled
        .viewport()
        .unwrap()
        .widget()
        .set_name(Some("viewport"))
        .unwrap();
    assert_eq!(
        all_children_names(&OwnedWidget::new(scrolled.clone())),
        ["viewport", "vbar", "hbar"],
        "hidden scrollbars are still internal children"
    );
    scrolled.remove(&scrolled.child().unwrap()).unwrap();
    assert_eq!(
        all_children_names(&OwnedWidget::new(scrolled.clone())),
        ["vbar", "hbar"]
    );
    scrolled.widget().destroy();
}
