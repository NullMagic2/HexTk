//! Module: hex_toolkit.tests.verify_gtk.s06.overlay
//! Purpose: Check re-entrant GtkOverlay::get-child-position handlers against GTK 3.24: a handler
//! disconnecting itself, connecting another handler, resizing or hiding the child, deciding the
//! rectangle, destroying the overlay or removing the child during the emission, over two layout
//! passes each.
//! Created: 2026-12-01
//! Architecture: probes/overlay6.out (V/probes/gtk3-s06/overlay6.c; children as gtk2-r04: main
//! "m", overlay "o" 20x20 END/END in the mapped 100x80 scene window). Entries are logged once per
//! pass. Handlers removing the child or destroying the overlay crash GTK 3.24 (isolated probe rows
//! "crash", as gtk2-r04's ov.reenter): HexTk must survive them; those rows are named.

use crate::fixture::on_scenario_stack;
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::overlay::Overlay;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/overlay6.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(50);
const RELAYOUT: Duration = Duration::from_millis(80);
const OVERLAY_SIDE: i32 = 20;
/// GTK 3.24 crashes when a get-child-position handler removes the child or destroys the overlay
/// (isolated probe rows "crash"); HexTk keeps running and these are its observed rows.
const REMOVED_CHILD: &str = "[remove,log(o)]|-";
const DESTROYED_OVERLAY: &str = "[destroy]|-";

#[derive(Clone, Copy, PartialEq)]
enum Case {
    SelfOff,
    Connect,
    Resize,
    Hide,
    SetRect,
    Destroy,
    Remove,
}

/// Pushes an entry once per pass, as the probe's lg().
fn once(log: &Log, entry: String) {
    let text = log.take();
    let mut entries: Vec<String> = text
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
        .collect();
    if !entries.contains(&entry) {
        entries.push(entry);
    }
    for e in entries {
        log.push(e);
    }
}

fn kid(name: &str, width: i32, height: i32) -> WidgetState {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    if width > 0 {
        widget.set_size_request(width, height).unwrap();
    }
    widget.show().unwrap();
    widget
}

fn rows_of(scene: &Scene, case: Case) -> [String; 2] {
    let overlay = Overlay::new();
    let main = kid("m", 0, 0);
    let child = kid("o", OVERLAY_SIDE, OVERLAY_SIDE);
    child
        .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End)
        .unwrap();
    child
        .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::End)
        .unwrap();
    overlay.add(&OwnedWidget::new(main)).unwrap();
    let child_id = overlay
        .add_overlay(&OwnedWidget::new(child.clone()))
        .unwrap();
    let _placed = scene.place(&OwnedWidget::new(overlay.clone()), Phase::Mapped);
    scene.settle_for(SETTLE);
    let log = Log::default();
    let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let depth = Rc::new(Cell::new(0));
    let slot = Rc::new(RefCell::new(Some(overlay.clone())));
    let (sink, me, target, kid_widget) = (log.clone(), own.clone(), slot.clone(), child.clone());
    let id = overlay.connect_get_child_position(move |_query| {
        let first = depth.get() == 0;
        depth.set(depth.get() + 1);
        let overlay = target.borrow().clone();
        match case {
            Case::SelfOff => {
                once(&sink, "off".to_owned());
                if let (Some(overlay), Some(id)) = (overlay, me.get()) {
                    overlay.disconnect_get_child_position(id);
                }
            }
            Case::Connect => {
                once(&sink, "connect".to_owned());
                if let (true, Some(overlay)) = (first, overlay) {
                    let late = sink.clone();
                    overlay.connect_get_child_position(move |query| {
                        let name = query.object.upgrade().map_or("null".to_owned(), |o| {
                            o.widget_state().get_name().to_string()
                        });
                        once(&late, format!("log({name})"));
                        Ok(None)
                    });
                }
            }
            Case::Resize => {
                once(&sink, "resize".to_owned());
                if first {
                    let _ = kid_widget.set_size_request(30, 10);
                }
            }
            Case::Hide => {
                once(&sink, "hide".to_owned());
                if first {
                    let _ = kid_widget.hide();
                }
            }
            Case::SetRect => {
                once(&sink, "rect".to_owned());
                return Ok(PixelRect::new(1, 2, 9, 4).ok());
            }
            Case::Destroy => {
                once(&sink, "destroy".to_owned());
                if let (true, Some(overlay)) = (first, overlay) {
                    overlay.widget().destroy();
                }
            }
            Case::Remove => {
                once(&sink, "remove".to_owned());
                if let (true, Some(overlay)) = (first, overlay) {
                    let _ = overlay.remove(child_id);
                }
            }
        }
        Ok(None)
    });
    own.set(Some(id));
    let sink = log.clone();
    overlay.connect_get_child_position(move |query| {
        let name = query.object.upgrade().map_or("null".to_owned(), |o| {
            o.widget_state().get_name().to_string()
        });
        once(&sink, format!("log({name})"));
        Ok(None)
    });
    log.take();
    let alloc = || {
        let attached = overlay
            .snapshot()
            .overlays()
            .iter()
            .any(|entry| entry.id == child_id);
        if !child.is_visible() || !attached {
            return "-".to_owned();
        }
        let a = child.allocation();
        format!("{}x{}", a.width, a.height)
    };
    let relayout = || {
        if !overlay.widget().is_destroyed() {
            let _ = overlay.widget().queue_resize();
        }
        scene.settle_for(RELAYOUT);
    };
    relayout();
    let first = format!("{}|{}", log.take(), alloc());
    relayout();
    let second = format!("{}|{}", log.take(), alloc());
    slot.replace(None);
    [first, second]
}

#[test]
fn reentrant_get_child_position_handlers_follow_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("re-entrant get-child-position handlers");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let cases = [
            (Case::SelfOff, "self off"),
            (Case::Connect, "connect"),
            (Case::Resize, "resize child"),
            (Case::Hide, "hide child"),
            (Case::SetRect, "set rect"),
        ];
        for (case, name) in cases {
            let [first, second] = rows_of(&scene, case);
            rows.check(&format!("{name}|first"), first);
            rows.check(&format!("{name}|second"), second);
        }
        let [first, _] = rows_of(&scene, Case::Destroy);
        rows.check_named("destroy overlay|first", first, DESTROYED_OVERLAY);
        let [first, _] = rows_of(&scene, Case::Remove);
        rows.check_named("remove child|first", first, REMOVED_CHILD);
        sweep.finish();
    });
}
