//! Module: hex_toolkit.tests.verify_gtk.r03.entry_more
//! Purpose: Cover GtkEntry leftovers of gtk-k03 against GTK 3.24: class handlers for edge
//! emissions (empty, masked and read-only entries, repeated toggles), the icon-press and
//! icon-release handler steps, and the icon storage-type notifications.
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/entry_more.c (probes/entry_more.out). The
//! class-handler rows use a logging EntryClass that chains to the defaults (insert_emoji only
//! logs, as in gtk-k03) on a mapped entry of "abcd" with CLIPBOARD preset to "seed" on the
//! runner's display. Icon rows press the primary icon through its allocated area (GTK's probe
//! emits the signals for the primary icon directly).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::entry::{
    Entry, EntryActivation, EntryClass, EntryClipboardRequest, EntryIconPosition,
    EntryOverwriteRequest,
};
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent,
};
use hex_toolkit::image::ImageGicon;
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/entry_more.out");
/// The probe's spin_ms(50) before and spin_ms(100) after the emissions; clipboard round trips
/// run on the main context.
const SETTLE: Duration = Duration::from_millis(300);
const PRIMARY: EntryIconPosition = EntryIconPosition::Primary;
const SECONDARY: EntryIconPosition = EntryIconPosition::Secondary;

type Log = Rc<RefCell<Vec<String>>>;

struct LogClass(Log);

impl LogClass {
    fn log(&self, entry: &str) {
        self.0.borrow_mut().push(entry.to_owned());
    }
}

impl EntryClass for LogClass {
    fn activate(&self, _entry: &Entry, _event: &EntryActivation) -> bool {
        self.log("activate");
        false
    }

    fn copy_clipboard(&self, _entry: &Entry, _event: &EntryClipboardRequest) -> bool {
        self.log("copy_clipboard");
        false
    }

    fn cut_clipboard(&self, _entry: &Entry, _event: &EntryClipboardRequest) -> bool {
        self.log("cut_clipboard");
        false
    }

    fn paste_clipboard(&self, _entry: &Entry) -> bool {
        self.log("paste_clipboard");
        false
    }

    /// The probe's handler does not chain: true keeps the default chooser closed.
    fn insert_emoji(&self, _entry: &Entry) -> bool {
        self.log("insert_emoji");
        true
    }

    fn toggle_direction(&self, _entry: &Entry, _direction: WidgetLayoutDirection) -> bool {
        self.log("toggle_direction");
        false
    }

    fn toggle_overwrite(&self, _entry: &Entry, _event: &EntryOverwriteRequest) -> bool {
        self.log("toggle_overwrite");
        false
    }
}

const VF_ROWS: [&str; 8] = [
    "activate empty",
    "copy masked",
    "cut masked",
    "cut read-only",
    "paste read-only",
    "emoji read-only",
    "direction twice",
    "overwrite read-only",
];

#[test]
fn entry_class_handlers_take_empty_masked_and_read_only_emissions_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "vf"), 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry class handler edges");
        for name in VF_ROWS {
            let log: Log = Rc::default();
            let entry = Entry::new_lazy().unwrap();
            entry.set_class(Some(Rc::new(LogClass(log.clone()))));
            let _placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
            let clipboard = entry
                .widget()
                .get_clipboard(SelectionTarget::new("CLIPBOARD").unwrap())
                .unwrap();
            let seed = clipboard.set_text("seed");
            let _ = scene.runtime().context().spawn_local(async move {
                let _ = seed.await;
            });
            entry
                .set_text(if name.contains("empty") { "" } else { "abcd" })
                .unwrap();
            if name.contains("read-only") {
                entry.editable().set_editable(false);
            }
            if name.contains("masked") {
                entry.set_visibility(false);
            }
            if name.contains("empty") {
                entry.set_activates_default(true);
            }
            entry.editable().select_region(0, None);
            scene.settle_for(SETTLE);
            log.borrow_mut().clear();
            match name.split(' ').next().unwrap() {
                "activate" => drop(entry.activate()),
                "copy" => drop(entry.copy_clipboard()),
                "cut" => drop(entry.cut_clipboard()),
                "paste" => drop(entry.paste_clipboard()),
                "emoji" => drop(entry.insert_emoji()),
                "direction" => {
                    let _ = entry.toggle_direction();
                    let _ = entry.toggle_direction();
                }
                "overwrite" => drop(entry.toggle_overwrite()),
                other => panic!("no row {other}"),
            }
            scene.settle_for(SETTLE);
            let clip = clipboard
                .wait_for_text()
                .ok()
                .flatten()
                .unwrap_or_else(|| "null".to_owned());
            let rtl = entry.widget().direction() == WidgetLayoutDirection::RightToLeft;
            let got = format!(
                "[{}]|{} {clip} {} {}",
                log.borrow().join(","),
                entry.get_text().unwrap(),
                u8::from(entry.overwrite_mode()),
                u8::from(rtl)
            );
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("vf|{name}")),
            );
        }
        sweep.finish();
    });
}

fn button(kind: GdkEventType) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Button {
            pointer: GdkPointerEvent {
                time: 0,
                position: GdkEventPoint { x: 0.0, y: 0.0 },
                root: GdkEventPoint { x: 0.0, y: 0.0 },
                state: 0,
                axes: None,
                device: None,
            },
            button: 1,
        })
        .unwrap();
    event
}

#[derive(Clone, Default)]
struct Steps {
    calls: Rc<Cell<u32>>,
    later: Rc<Cell<u32>>,
    id: Rc<Cell<Option<HandlerId>>>,
}

#[test]
fn entry_icon_press_and_release_handlers_disconnect_destroy_and_end_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "sig"), 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry icon signals");
        for signal in ["icon-press", "icon-release"] {
            for mode in [
                "live",
                "self-disconnect",
                "destroy-in-handler",
                "after-destroy",
            ] {
                let entry = Entry::new_lazy().unwrap();
                entry
                    .set_icon_from_icon_name(PRIMARY, Some("edit-find"), None)
                    .unwrap();
                let _placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
                scene.settle_for(Duration::from_millis(50));
                let area = entry.allocated_icon_area(PRIMARY).unwrap();
                let (x, y) = (area.x + area.width / 2, area.y + area.height / 2);
                let pressed = signal == "icon-press";
                let steps = Steps::default();
                let (first, weak) = (steps.clone(), entry.downgrade());
                let mode_name = mode.to_owned();
                let id = entry.connect_icon_button(move |event| {
                    if event.pressed != pressed || event.position != PRIMARY {
                        return;
                    }
                    first.calls.set(first.calls.get() + 1);
                    let Some(entry) = weak.upgrade() else {
                        return;
                    };
                    match mode_name.as_str() {
                        "self-disconnect" => {
                            if let Some(id) = first.id.take() {
                                entry.disconnect_icon_handler(id);
                            }
                        }
                        "destroy-in-handler" => entry.widget().destroy(),
                        _ => {}
                    }
                });
                steps.id.set(Some(id));
                let second = steps.clone();
                entry.connect_icon_button(move |event| {
                    if event.pressed == pressed && event.position == PRIMARY {
                        second.later.set(second.later.get() + 1);
                    }
                });
                if mode == "after-destroy" {
                    entry.widget().destroy();
                }
                let emit = || {
                    if !pressed {
                        let _ = entry.dispatch_icon_button(
                            &button(GdkEventType::ButtonPress),
                            x,
                            y,
                            true,
                        );
                    }
                    let kind = if pressed {
                        GdkEventType::ButtonPress
                    } else {
                        GdkEventType::ButtonRelease
                    };
                    let _ = entry.dispatch_icon_button(&button(kind), x, y, pressed);
                };
                emit();
                if mode == "self-disconnect" {
                    emit();
                }
                let got = format!("{} {}", steps.calls.get(), steps.later.get());
                let want = table.want(&format!("sig|{signal}|{mode}"));
                sweep.check(signal, mode, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_icon_storage_type_notifies_on_every_icon_write_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "storage"), 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry icon storage notify");
        let entry = Entry::new_lazy().unwrap();
        let _placed = scene.place(&OwnedWidget::new(entry.clone()), Phase::Mapped);
        scene.settle_for(Duration::from_millis(20));
        let notes: Log = Rc::default();
        let sink = notes.clone();
        entry.connect_icon_changed(move |change| {
            if change.property == "storage-type" {
                let side = match change.position {
                    EntryIconPosition::Primary => "primary",
                    EntryIconPosition::Secondary => "secondary",
                };
                sink.borrow_mut().push(format!("{side}-icon-storage-type"));
            }
        });
        let take = |sweep: &mut Sweep, row: &str| {
            let got = format!(
                "[{}]",
                notes.borrow_mut().drain(..).collect::<Vec<_>>().join(",")
            );
            sweep.check(
                row,
                "notify",
                got,
                table.want(&format!("storage|{row}")).to_owned(),
            );
        };
        let _ = entry.set_icon_from_icon_name(PRIMARY, Some("edit-find"), None);
        take(&mut sweep, "name");
        let _ = entry.set_icon_from_icon_name(PRIMARY, Some("edit-find"), None);
        take(&mut sweep, "same name");
        let _ = entry.set_icon_from_icon_name(PRIMARY, Some("edit-clear"), None);
        take(&mut sweep, "other name");
        let _ = entry.set_icon_from_icon_name(PRIMARY, None, None);
        take(&mut sweep, "clear");
        let _ = entry.set_icon_from_icon_name(PRIMARY, None, None);
        take(&mut sweep, "clear again");
        let icon = Arc::new(ImageGicon::Themed(Arc::from([Arc::from("edit-find")])));
        let _ = entry.set_icon_from_gicon(SECONDARY, Some(icon), None);
        take(&mut sweep, "gicon");
        let _ = entry.set_icon_from_icon_name(SECONDARY, Some("edit-find"), None);
        take(&mut sweep, "gicon to name");
        sweep.finish();
    });
}
