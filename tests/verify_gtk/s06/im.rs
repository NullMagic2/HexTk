//! Module: hex_toolkit.tests.verify_gtk.s06.im
//! Purpose: Check GtkIMContext client windows through their lifecycle by composing dead_acute + e
//! in the simple context and the multicontext, and GtkIMMulticontext append_menuitems with a
//! fixture module list, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: probes/im6.out (V/probes/gtk3-s06/im6.c, GTK_IM_MODULE=gtk-im-context-simple,
//! GTK_IM_MODULE_FILE = the kit's im6.cache: two modules whose libraries do not exist). Here a
//! registry holds the same two modules (factories never called; no IM daemon, nothing loaded).
//! The client windows are scene toplevels' native windows.

use crate::fixture::on_scenario_stack;
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_device::GdkDeviceWindow;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::im_context::{
    ImComposeRegistry, ImContext, ImContextSimple, ImError, ImModuleRegistry, ImMulticontext,
};
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem, MenuItemProperty, MenuItemPropertyValue};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/im6.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const KEY_E: u32 = 0x65;
const KEY_DEAD_ACUTE: u32 = 0xfe51;
const MODULES: [(&str, &str); 2] = [("s06-alpha", "S06 Alpha"), ("s06-beta", "S06 Beta")];
/// Terminal destroy: HexTk refuses to append rows to a destroyed menu shell; GTK appends them.
const DESTROYED_SHELL: &str = "0||crit=1";

fn key(keyval: u32) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    event
}

fn preedit(context: &ImContext) -> String {
    context
        .get_preedit_string()
        .map_or("error".to_owned(), |p| {
            format!("[{}] {}", p.text, p.cursor_characters)
        })
}

/// The probe's compose(): both key results, the preedit between them, the commits, the preedit.
fn compose(context: &ImContext, log: &Log) -> String {
    let a = i32::from(
        context
            .filter_keypress(&key(KEY_DEAD_ACUTE))
            .unwrap_or(false),
    );
    let middle = preedit(context);
    let b = i32::from(context.filter_keypress(&key(KEY_E)).unwrap_or(false));
    format!("{a}{b}|{middle}|{}|{}", log.take(), preedit(context))
}

/// A shown toplevel's native window, as the probe's gtk_widget_get_window(win).
fn client(scene: &Scene) -> (crate::sweep::Placed, GdkDeviceWindow) {
    let placed = scene.place(&OwnedWidget::new(Label::new("client")), Phase::Mapped);
    let gdk = placed.window().unwrap().widget().get_window().unwrap();
    let window =
        GdkDeviceWindow::new(&gdk.get_display(), u64::from(gdk.native_window().id())).unwrap();
    (placed, window)
}

#[test]
fn client_windows_through_their_lifecycle_keep_composing_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("IM client window lifecycle");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for name in ["simple", "multi"] {
            let context = if name == "simple" {
                ImContextSimple::new().context()
            } else {
                ImMulticontext::new(ImModuleRegistry::new(ImComposeRegistry::new())).context()
            };
            let log = Log::default();
            let sink = log.clone();
            context.connect_commit(move |text| sink.push(format!("commit:{text}")));
            let row = |step: &str, rows: &mut Rows| {
                rows.check(&format!("client|{name} {step}"), compose(&context, &log));
            };
            row("none", &mut rows);
            let (placed, window) = client(&scene);
            context.set_client_window(Some(&window)).unwrap();
            row("live", &mut rows);
            context.set_client_window(Some(&window)).unwrap();
            row("live again", &mut rows);
            drop(placed);
            scene.settle_for(SETTLE);
            row("toplevel destroyed", &mut rows);
            context.set_client_window(None).unwrap();
            row("unset", &mut rows);
            let (placed, second) = client(&scene);
            context.set_client_window(Some(&second)).unwrap();
            drop(placed);
            scene.settle_for(SETTLE);
            context.set_client_window(None).unwrap();
            row("second window gone", &mut rows);
        }
        sweep.finish();
    });
}

fn registry() -> ImModuleRegistry {
    let registry = ImModuleRegistry::new(ImComposeRegistry::new());
    for (id, name) in MODULES {
        registry
            .register(id, name, Rc::new(|| Err(ImError::InvalidText)))
            .unwrap();
    }
    registry
}

fn row_text(item: &MenuItem) -> String {
    let mut text = item
        .get_label()
        .ok()
        .flatten()
        .unwrap_or_else(|| "?".to_owned());
    if let Ok(MenuItemPropertyValue::Boolean(true)) = item.property(MenuItemProperty::Active) {
        text.push('*');
    }
    if !item.widget().is_visible() {
        text.push('-');
    }
    text
}

fn items(menu: &Menu) -> String {
    let rows: Vec<String> = menu.shell().items().iter().map(row_text).collect();
    format!("{}|{}", rows.len(), rows.join(","))
}

fn context_id(multi: &ImMulticontext) -> String {
    multi.get_context_id().unwrap_or_else(|| "null".to_owned())
}

#[test]
fn append_menuitems_lists_system_none_and_every_module_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("IM multicontext menu items");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let menus = MenuEnvironment::default();
        let multi = ImMulticontext::new(registry());
        let menu = Menu::new(&menus).unwrap();
        let _ = multi.append_menuitems(&menu.shell());
        rows.check(
            "menu|fresh",
            format!("{}|id={}", items(&menu), context_id(&multi)),
        );
        let _ = multi.append_menuitems(&menu.shell());
        rows.check("menu|twice same shell", items(&menu));
        let menu = Menu::new(&menus).unwrap();
        let own = MenuItem::new_with_label("own").unwrap();
        menu.shell().append(&own).unwrap();
        multi.set_context_id(Some("gtk-im-context-simple")).unwrap();
        let _ = multi.append_menuitems(&menu.shell());
        rows.check("menu|after own item with simple selected", items(&menu));
        let menu = Menu::new(&menus).unwrap();
        multi.set_context_id(None).unwrap();
        let _ = multi.append_menuitems(&menu.shell());
        let find = |label: &str| {
            menu.shell()
                .items()
                .into_iter()
                .find(|item| item.get_label().ok().flatten().as_deref() == Some(label))
        };
        if let Some(simple) = find("Simple") {
            let _ = simple.activate();
        }
        rows.check(
            "menu|activate simple",
            format!("{}|id={}", items(&menu), context_id(&multi)),
        );
        if let Some(none) = find("None") {
            let _ = none.activate();
        }
        rows.check(
            "menu|activate none",
            format!("{}|id={}", items(&menu), context_id(&multi)),
        );
        if let Some(system) = menu.shell().items().first() {
            let _ = system.activate();
        }
        rows.check(
            "menu|activate system",
            format!("{}|id={}", items(&menu), context_id(&multi)),
        );
        let dead = Menu::new(&menus).unwrap();
        dead.shell().widget().destroy();
        let crit = usize::from(multi.append_menuitems(&dead.shell()).is_err());
        rows.check_named(
            "menu|destroyed shell",
            format!("{}|crit={crit}", items(&dead)),
            DESTROYED_SHELL,
        );
        sweep.finish();
    });
}
