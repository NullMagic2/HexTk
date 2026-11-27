//! Module: hex_toolkit.tests.verify_gtk.k01.dnd
//! Purpose: Sweep the GtkWidget drag source and destination members through every lifecycle
//! phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A fresh base widget is placed by the Scene in each phase and every member is
//! called between two reads of the state it changes (target count, track-motion, state flags);
//! rows "before|after" are compared with probes/widget_dnd.out, printed by
//! V/probes/gtk-k01/widget_dnd.c. On a destroyed widget HexTk refuses the writes GTK applies.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions, GdkDragProtocol};
use hex_toolkit::selection_data::{SelectionTargetEntry, SelectionTargetFlags, SharedTargetList};
use hex_toolkit::widget::{WidgetDragDefaults, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/widget_dnd.out");
const KEY_FIELDS: usize = 2;
/// GDK_BUTTON1_MASK, the probe's source buttons.
const BUTTON1_MASK: u32 = 1 << 8;
const TEXT_INFO: u32 = 1;
/// Image target counts follow the installed gdk-pixbuf loaders, which HexTk does not consult:
/// these rows assert growth only, and later rows of the family are compared net of the gap.
const IMAGE_ROWS: [&str; 2] = [
    "drag_source_add_image_targets",
    "drag_dest_add_image_targets",
];
/// A refused write on a destroyed widget leaves the pristine state: no target list and no
/// track-motion; state flags stay writable there, as in GTK.
const DESTROYED_TARGETS: &str = "null|null";
const DESTROYED_TRACK: &str = "false|false";

fn text_entry() -> SelectionTargetEntry {
    SelectionTargetEntry::new(
        "text/plain",
        SelectionTargetFlags::new(0).unwrap(),
        TEXT_INFO,
    )
    .unwrap()
}

fn count(list: Option<SharedTargetList>) -> String {
    list.map_or("null".to_owned(), |list| list.to_table().len().to_string())
}

/// One probe STEP: the read, the call, the read again; the call's result is ignored like GTK's.
fn step<T>(
    rows: &mut Vec<(&'static str, String)>,
    member: &'static str,
    read: impl Fn() -> String,
    call: impl FnOnce() -> T,
) {
    let before = read();
    let _ = call();
    rows.push((member, format!("{before}|{}", read())));
}

fn sweep_rows(widget: &WidgetState) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let copy = GdkDragActions::new([GdkDragAction::Copy]);
    let source = || count(widget.drag_source_get_target_list());
    let dest = || count(widget.drag_dest_get_target_list());
    let flags = || format!("0x{:x}", widget.get_state_flags().bits());
    let track = || widget.drag_dest_get_track_motion().to_string();
    step(&mut rows, "drag_source_set", source, || {
        widget.drag_source_set(BUTTON1_MASK, &[text_entry()], copy)
    });
    step(&mut rows, "drag_source_add_text_targets", source, || {
        widget.drag_source_add_text_targets(None)
    });
    step(&mut rows, "drag_source_add_image_targets", source, || {
        widget.drag_source_add_image_targets()
    });
    step(&mut rows, "drag_source_add_uri_targets", source, || {
        widget.drag_source_add_uri_targets()
    });
    step(&mut rows, "drag_source_set_icon_name", source, || {
        widget.drag_source_set_icon_name("edit-copy", None)
    });
    step(&mut rows, "drag_source_set_target_list", source, || {
        widget.drag_source_set_target_list(None)
    });
    step(&mut rows, "drag_source_unset", source, || {
        widget.drag_source_unset()
    });
    step(
        &mut rows,
        "drag_source_add_text_targets unset",
        source,
        || widget.drag_source_add_text_targets(None),
    );
    let _ = widget.drag_source_unset();
    step(&mut rows, "drag_dest_set", dest, || {
        widget.drag_dest_set(WidgetDragDefaults::ALL, Some(&[text_entry()]), copy)
    });
    step(&mut rows, "drag_dest_add_text_targets", dest, || {
        widget.drag_dest_add_text_targets(None)
    });
    step(&mut rows, "drag_dest_add_image_targets", dest, || {
        widget.drag_dest_add_image_targets()
    });
    step(&mut rows, "drag_dest_add_uri_targets", dest, || {
        widget.drag_dest_add_uri_targets()
    });
    step(&mut rows, "drag_dest_set_track_motion", track, || {
        widget.drag_dest_set_track_motion(true)
    });
    step(&mut rows, "drag_dest_set_proxy", dest, || {
        widget.drag_dest_set_proxy(None, GdkDragProtocol::Xdnd, false)
    });
    step(&mut rows, "drag_dest_set_target_list", dest, || {
        widget.drag_dest_set_target_list(None)
    });
    step(&mut rows, "drag_dest_unset", dest, || {
        widget.drag_dest_unset()
    });
    step(&mut rows, "drag_dest_get_track_motion unset", track, || {
        widget.drag_dest_set_track_motion(true)
    });
    step(&mut rows, "drag_dest_add_text_targets unset", dest, || {
        widget.drag_dest_add_text_targets(None)
    });
    step(&mut rows, "drag_highlight", flags, || {
        widget.drag_highlight()
    });
    step(&mut rows, "drag_unhighlight", flags, || {
        widget.drag_unhighlight()
    });
    step(&mut rows, "drag_unhighlight again", flags, || {
        widget.drag_unhighlight()
    });
    rows
}

/// Subtracts the loader gap from the numeric fields of a GTK "before|after" row.
fn shift(row: &str, gap: i64) -> String {
    row.split('|')
        .map(|field| {
            field
                .parse::<i64>()
                .map_or(field.to_owned(), |count| (count - gap).to_string())
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn grew(row: &str) -> (String, bool) {
    let (before, after) = row.split_once('|').unwrap();
    let grew = matches!(
        (before.parse::<i64>(), after.parse::<i64>()),
        (Ok(before), Ok(after)) if after > before
    );
    (before.to_owned(), grew)
}

fn after_count(row: &str) -> i64 {
    row.split('|')
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Runs every drag step in every phase and checks the rows the group selects; the loader gap
/// is tracked over all rows, so a group sees the same normalization as the whole sweep.
fn sweep_drag(title: &str, select: fn(&str) -> bool) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let (mut source_gap, mut dest_gap) = (0, 0);
            for (member, got) in sweep_rows(&widget) {
                let gtk = table.want(&format!("{}|{member}", phase.label()));
                let state = phase.label();
                let checked = select(member);
                if phase == Phase::Destroyed {
                    if !checked {
                        continue;
                    }
                    let want = if member.starts_with("drag_dest_") && member.contains("track") {
                        DESTROYED_TRACK
                    } else if member.contains("highlight") {
                        gtk
                    } else {
                        DESTROYED_TARGETS
                    };
                    sweep.check(member, state, got.as_str(), want);
                    continue;
                }
                if IMAGE_ROWS.contains(&member) {
                    let gap = after_count(gtk) - after_count(&got);
                    if member.starts_with("drag_source_") {
                        source_gap = gap;
                    } else {
                        dest_gap = gap;
                    }
                    if checked {
                        sweep.check(member, state, grew(&got), grew(gtk));
                    }
                    continue;
                }
                if !checked {
                    continue;
                }
                let gap = if member.starts_with("drag_source_") {
                    source_gap
                } else {
                    dest_gap
                };
                sweep.check(member, state, got, shift(gtk, gap));
            }
        }
        sweep.finish();
    });
}

#[test]
fn drag_source_members_set_extend_replace_and_unset_targets_like_gtk_in_every_phase() {
    sweep_drag("drag source members", |member| {
        member.starts_with("drag_source_")
    });
}

#[test]
fn drag_destination_members_set_extend_proxy_and_unset_targets_like_gtk_in_every_phase() {
    sweep_drag("drag destination members", |member| {
        member.starts_with("drag_dest_")
    });
}

#[test]
fn drag_highlight_toggles_the_drop_active_state_flag_like_gtk_in_every_phase() {
    sweep_drag("drag highlight", |member| member.contains("highlight"));
}
