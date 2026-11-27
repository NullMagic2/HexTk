//! Module: hex_toolkit.tests.verify_deep.d03.lists
//! Purpose: Verify list-like layout containers: GtkListBox row stacking, sort and filter
//! (child-visible rows leave no gap), GtkFlowBox lines, sort and filter reflow, GtkButtonBox
//! layout styles with homogeneous children and secondary children, GtkHeaderBar sides and
//! the centred custom title.
//! Created: 2026-11-17
//! Architecture: Children are d03 Leaf widgets; containers are allocated directly. ButtonBox
//! metrics are zeroed so child sizes are the leaves' natural sizes (gtkbuttonbox.c arithmetic);
//! theme padding of rows and the header bar is read back rather than hard-coded.

use crate::deep_d03_harness::{allocation_of, height_of, leaf, owned, rect};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::button_box::{ButtonBox, ButtonBoxMetrics, ButtonBoxStyle};
use hex_toolkit::flow_box::{FlowBox, FlowBoxChild};
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::list_box::{ListBox, ListBoxRow};
use hex_toolkit::widget::WidgetState;
use std::rc::Rc;

fn content_name(row: &ListBoxRow) -> String {
    row.child().unwrap().widget_state().get_name().to_string()
}

#[test]
fn list_box_rows_stack_in_sorted_order_and_filtered_rows_leave_no_gap() {
    on_scenario_stack(|| {
        let list = ListBox::new();
        list.widget().show().unwrap();
        let rows: Vec<_> = [("b", 10), ("c", 20), ("a", 30)]
            .iter()
            .map(|(name, height)| list.insert(owned(&leaf(name, 50, *height).0), -1).unwrap())
            .collect();
        for row in &rows {
            row.widget().show().unwrap();
        }
        let (full, _) = height_of(&list.widget());
        list.widget().size_allocate(rect(0, 0, 100, full)).unwrap();
        let tops = |rows: &[&ListBoxRow]| -> Vec<i32> {
            rows.iter().map(|row| row.widget().allocation().y).collect()
        };
        let contiguous = |order: &[&ListBoxRow]| {
            for pair in order.windows(2) {
                let above = pair[0].widget().allocation();
                assert_eq!(pair[1].widget().allocation().y, above.y + above.height);
            }
        };
        contiguous(&[&rows[0], &rows[1], &rows[2]]);
        list.set_sort_func(Some(Rc::new(|a: &ListBoxRow, b: &ListBoxRow| {
            content_name(a).cmp(&content_name(b))
        })))
        .unwrap();
        assert_eq!(
            [rows[2].index(), rows[0].index(), rows[1].index()],
            [0, 1, 2],
            "sorted by name"
        );
        list.widget().size_allocate(rect(0, 0, 100, full)).unwrap();
        contiguous(&[&rows[2], &rows[0], &rows[1]]);
        assert!(tops(&[&rows[2]])[0] < tops(&[&rows[0]])[0]);
        list.set_filter_func(Some(Rc::new(|row: &ListBoxRow| content_name(row) != "b")))
            .unwrap();
        assert!(
            !rows[0].widget().is_child_visible(),
            "filtered rows are child-invisible"
        );
        let (filtered, _) = height_of(&list.widget());
        assert!(filtered < full, "a filtered row is not requested");
        list.widget()
            .size_allocate(rect(0, 0, 100, filtered))
            .unwrap();
        contiguous(&[&rows[2], &rows[1]]);
        list.set_filter_func(None).unwrap();
        assert!(rows[0].widget().is_child_visible());
        list.widget().destroy();
    });
}

fn flow_name(child: &FlowBoxChild) -> String {
    child.child().unwrap().widget_state().get_name().to_string()
}

#[test]
fn flow_box_breaks_lines_and_reflows_after_sort_and_filter() {
    on_scenario_stack(|| {
        let flow = FlowBox::new();
        flow.widget().show().unwrap();
        flow.set_max_children_per_line(2).unwrap();
        let children: Vec<_> = ["d", "c", "b", "a"]
            .iter()
            .map(|name| flow.insert(owned(&leaf(name, 20, 10).0), -1).unwrap())
            .collect();
        for child in &children {
            child.widget().show().unwrap();
        }
        let place = || {
            let (height, _) = height_of(&flow.widget());
            flow.widget()
                .size_allocate(rect(0, 0, 200, height))
                .unwrap();
        };
        place();
        let y = |child: &FlowBoxChild| child.widget().allocation().y;
        let x = |child: &FlowBoxChild| child.widget().allocation().x;
        assert_eq!(y(&children[0]), y(&children[1]), "two per line");
        assert!(y(&children[2]) > y(&children[0]));
        assert!(x(&children[1]) > x(&children[0]));
        flow.set_sort_func(Some(Rc::new(|a: &FlowBoxChild, b: &FlowBoxChild| {
            flow_name(a).cmp(&flow_name(b))
        })))
        .unwrap();
        place();
        assert_eq!(children[3].index(), 0, "a sorts first");
        assert_eq!(
            y(&children[3]),
            y(&children[2]),
            "a and b share the first line"
        );
        assert!(x(&children[3]) < x(&children[2]));
        flow.set_filter_func(Some(Rc::new(|child: &FlowBoxChild| {
            flow_name(child) != "b"
        })))
        .unwrap();
        place();
        assert!(!children[2].widget().is_child_visible());
        assert_eq!(y(&children[1]), y(&children[3]), "c moves up next to a");
        flow.widget().destroy();
    });
}

fn button_box_of(widths: &[i32]) -> (ButtonBox, Vec<WidgetState>) {
    let buttons = ButtonBox::new(BoxOrientation::Horizontal);
    buttons.widget().show().unwrap();
    buttons
        .set_metrics(Some(ButtonBoxMetrics {
            minimum_width: 0,
            minimum_height: 0,
            internal_xpad: 0,
            internal_ypad: 0,
        }))
        .unwrap();
    let children: Vec<_> = widths
        .iter()
        .map(|width| leaf("button", *width, 10).0)
        .collect();
    for child in &children {
        buttons.add(owned(child)).unwrap();
    }
    (buttons, children)
}

#[test]
fn button_box_layout_styles_place_homogeneous_children() {
    on_scenario_stack(|| {
        let (buttons, children) = button_box_of(&[20, 24, 16]);
        let log = NameLog::default();
        let sink = log.clone();
        buttons
            .widget()
            .connect_notify(Some("layout-style"), move |event| sink.push(event.name));
        let mut placed = Vec::new();
        for style in [
            ButtonBoxStyle::Start,
            ButtonBoxStyle::End,
            ButtonBoxStyle::Edge,
            ButtonBoxStyle::Spread,
            ButtonBoxStyle::Center,
        ] {
            buttons.set_layout(style).unwrap();
            buttons.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
            placed.push(
                children
                    .iter()
                    .map(|child| child.allocation().x)
                    .collect::<Vec<_>>(),
            );
            assert!(children.iter().all(|child| child.allocation().width == 24));
        }
        assert_eq!(
            placed,
            [
                vec![0, 24, 48],
                vec![128, 152, 176],
                vec![0, 88, 176],
                vec![32, 88, 144],
                vec![64, 88, 112],
            ]
        );
        assert_eq!(log.len(), 5, "every style change notifies layout-style");
        buttons.set_layout(ButtonBoxStyle::Center).unwrap();
        assert_eq!(log.len(), 5, "an equal style notifies nothing");
        let (wide, wide_children) = button_box_of(&[20, 30, 10]);
        wide.set_layout(ButtonBoxStyle::Start).unwrap();
        wide.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        assert_eq!(
            wide_children
                .iter()
                .map(|child| child.allocation().width)
                .collect::<Vec<_>>(),
            [20, 30, 20],
            "a child at 1.5 x the average width keeps its own width"
        );
        wide.widget().destroy();
        buttons.widget().destroy();
    });
}

#[test]
fn button_box_secondary_children_go_to_the_opposite_end() {
    on_scenario_stack(|| {
        let (buttons, children) = button_box_of(&[20, 24, 16]);
        buttons.set_layout(ButtonBoxStyle::Start).unwrap();
        let first = buttons.body().snapshot().children[0].id;
        let log = NameLog::default();
        let sink = log.clone();
        children[0]
            .connect_child_notify(move |event| sink.push(&event.property))
            .unwrap();
        buttons.set_child_secondary(first, true).unwrap();
        assert_eq!(log.names(), ["secondary"]);
        assert!(buttons.get_child_secondary(first).unwrap());
        buttons.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        assert_eq!(
            children.iter().map(allocation_of).collect::<Vec<_>>(),
            ["176,0 24x10", "0,0 24x10", "24,0 24x10"]
        );
        buttons.set_child_non_homogeneous(first, true).unwrap();
        buttons.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        assert_eq!(
            allocation_of(&children[0]),
            "180,0 20x10",
            "its own natural width"
        );
        assert_eq!(allocation_of(&children[2]), "24,0 24x10");
        buttons.widget().destroy();
    });
}

#[test]
fn header_bar_packs_sides_outward_and_centres_the_custom_title() {
    on_scenario_stack(|| {
        let header = HeaderBar::new().unwrap();
        header.widget().show().unwrap();
        let (start, _) = leaf("start", 20, 10);
        let (end, _) = leaf("end", 30, 10);
        let (title, _) = leaf("title", 50, 10);
        header.pack_start(&owned(&start)).unwrap();
        header.pack_end(&owned(&end)).unwrap();
        header.set_custom_title(Some(&owned(&title))).unwrap();
        let (height, _) = height_of(&header.widget());
        header
            .widget()
            .size_allocate(rect(0, 0, 400, height))
            .unwrap();
        let (s, e, t) = (start.allocation(), end.allocation(), title.allocation());
        let left_padding = s.x;
        let right_padding = 400 - (e.x + e.width);
        assert_eq!(left_padding, right_padding, "symmetric theme padding");
        assert!(
            s.x + s.width <= t.x && t.x + t.width <= e.x,
            "{s:?} {t:?} {e:?}"
        );
        assert_eq!(t.x + t.width / 2, 200, "the title is centred on the bar");
        assert_eq!(t.width, 50);
        header.widget().destroy();
    });
}
