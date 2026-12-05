//! Module: hex_toolkit.tests.verify_gtk.s06.native
//! Purpose: Check re-entrant GtkNativeDialog::response handlers (hiding, re-showing, disconnecting
//! itself, destroying the dialog, retitling it) through GtkFileChooserNative's in-process
//! fallback dialog over two answers, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: probes/native6.out (V/probes/gtk3-s06/native6.c, portal off, fixture HOME).
//! The chooser uses the k11 fixture's explicit desktop places; nothing is mounted, opened or
//! launched. The fallback dialog answers CANCEL as the probe's gtk_dialog_response does.

use crate::fixture::on_scenario_stack;
use crate::gtk_k11_support::{Fixture, system_mime};
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::{NativeDialog, ResponseId};
use hex_toolkit::file_chooser::{FileChooserAction, FileChooserNative};
use hex_toolkit::signal::HandlerId;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/native6.out");
const KEY_FIELDS: usize = 2;
const SHOW_SETTLE: Duration = Duration::from_millis(150);
const RESPONSE_SETTLE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
enum Case {
    Hide,
    ShowAgain,
    SelfOff,
    Destroy,
    Title,
}

fn native(scene: &Scene, fixture: &Fixture) -> FileChooserNative {
    let native = FileChooserNative::with_desktop(
        Some("Pick"),
        None,
        FileChooserAction::Open,
        scene.runtime().context(),
        system_mime(),
        fixture.desktop(),
    )
    .unwrap();
    native.set_accept_label(Some("_Pick"));
    native
}

fn rows_of(scene: &Scene, fixture: &Fixture, case: Case, name: &str) -> Vec<(String, String)> {
    let n = native(scene, fixture);
    let d = n.native_dialog();
    let log = Log::default();
    let plain = Rc::new(Cell::new(0));
    let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let slot: Rc<RefCell<Option<NativeDialog>>> = Rc::new(RefCell::new(Some(d.clone())));
    let (sink, me, target) = (log.clone(), own.clone(), slot.clone());
    let id = d.connect_response(move |(_, response)| {
        let value = response.value();
        let Some(dialog) = target.borrow().clone() else {
            return;
        };
        match case {
            Case::Hide => {
                sink.push(format!("h:hide:{value}"));
                let _ = dialog.hide();
            }
            Case::ShowAgain => {
                sink.push(format!("h:show:{value}"));
                let _ = dialog.show();
            }
            Case::SelfOff => {
                sink.push(format!("h:off:{value}"));
                if let Some(id) = me.get() {
                    dialog.disconnect(id);
                }
            }
            Case::Destroy => {
                sink.push(format!("h:destroy:{value}"));
                let _ = dialog.destroy();
            }
            Case::Title => {
                sink.push(format!("h:title:{value}"));
                let _ = dialog.set_title(Some("Changed"));
            }
        }
    });
    own.set(Some(id));
    let (sink, count) = (log.clone(), plain.clone());
    d.connect_response(move |(_, response)| {
        count.set(count.get() + 1);
        sink.push(format!("plain:{}", response.value()));
    });
    let mut rows = Vec::new();
    for round in ["first", "second"] {
        if !d.get_visible() {
            let _ = n.show();
        }
        scene.settle_for(SHOW_SETTLE);
        log.take();
        let fallback = n.fallback_dialog();
        if fallback.window().widget().is_visible() {
            let _ = fallback.dialog().response(ResponseId::CANCEL);
        }
        scene.settle_for(RESPONSE_SETTLE);
        let shown = if n.fallback_dialog().window().widget().is_visible() {
            "shown"
        } else {
            "none"
        };
        let title = d
            .get_title()
            .map_or("null".to_owned(), |title| title.to_string());
        rows.push((
            format!("{name}|{round}"),
            format!(
                "{}|visible={} fallback={shown} responses={} title={title}",
                log.take(),
                u8::from(d.get_visible()),
                plain.get()
            ),
        ));
    }
    let _ = d.destroy();
    slot.replace(None);
    rows
}

#[test]
fn reentrant_response_handlers_hide_reshow_disconnect_destroy_and_retitle_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let fixture = Fixture::build("s06-native");
        let mut sweep = Sweep::new("re-entrant native dialog responses");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let cases = [
            (Case::Hide, "hide"),
            (Case::ShowAgain, "show again"),
            (Case::SelfOff, "self off"),
            (Case::Destroy, "destroy"),
            (Case::Title, "title"),
        ];
        for (case, name) in cases {
            for (key, got) in rows_of(&scene, &fixture, case, name) {
                rows.check(&key, got);
            }
        }
        sweep.finish();
    });
}
