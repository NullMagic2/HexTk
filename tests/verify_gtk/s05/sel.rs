//! Module: hex_toolkit.tests.verify_gtk.s05.sel
//! Purpose: Prove gtk_selection_add_targets at its edges (empty, repeated and foreign tables, an
//! unrealized widget) through TARGETS and conversions, and gtk_selection_data_get_display of
//! received data and its copy before and after the display closed, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/sel5.out (V/probes/gtk3-s05/sel5.c, the gtk2-r09 selfn
//! harness). Owner and requestor are toplevels of the scene on the runner's Xvfb; nothing
//! touches another application's selection or a clipboard manager.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_s04_support::Closer;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_desktop::GDK_CURRENT_TIME;
use hex_toolkit::gdk_values::{GdkAtom, GdkAtomTable};
use hex_toolkit::selection_data::{
    DisplaySelectionData, SelectionByteOrder, SelectionData, SelectionTarget, SelectionTargetEntry,
    SelectionTargetFlags,
};
use hex_toolkit::widget::{Label, WidgetSelectionContext, WidgetState};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/sel5.out");
const SETTLE: Duration = Duration::from_millis(100);
/// Bounds the wait for the selection-received of one conversion.
const REPLY_WAIT: Duration = Duration::from_secs(2);

fn target(name: &str) -> SelectionTarget {
    SelectionTarget::new(name).unwrap()
}

fn entry(name: &str, info: u32) -> SelectionTargetEntry {
    SelectionTargetEntry::new(name, SelectionTargetFlags::default(), info).unwrap()
}

struct Stage {
    scene: Scene,
    _closer: Closer,
    atoms: GdkAtomTable,
    context: WidgetSelectionContext,
    owner: WidgetState,
    requestor: WidgetState,
    _bodies: (hex_toolkit::Window, hex_toolkit::Window),
    log: Rc<RefCell<Vec<String>>>,
    received: Rc<RefCell<Option<SelectionData>>>,
}

impl Stage {
    fn open() -> Self {
        let scene = Scene::open();
        let closer = Closer::new(&scene);
        // Toplevels own their native windows, as the probe's event boxes do, so replies and
        // clears reach these widgets themselves.
        let owner_body = scene.window();
        let requestor_body = scene.window();
        let owner = owner_body.widget();
        let requestor = requestor_body.widget();
        owner.show().unwrap();
        requestor.show().unwrap();
        assert!(scene.settle_until(|| owner.get_mapped() && requestor.get_mapped()));
        let display = owner
            .get_window()
            .and_then(|w| w.get_display().native_display())
            .expect("the scene's native display");
        let context = WidgetSelectionContext::new(&display);
        let log: Rc<RefCell<Vec<String>>> = Rc::default();
        let received: Rc<RefCell<Option<SelectionData>>> = Rc::default();
        let sink = log.clone();
        owner
            .connect_selection_get(false, move |get| {
                let data = get.data().unwrap();
                sink.borrow_mut()
                    .push(format!("get({},{})", data.target().name(), get.info));
                let mut answer = data.copy();
                answer.set(
                    data.target().clone(),
                    hex_toolkit::selection_data::SelectionFormat::Bits8,
                    b"bee",
                );
                get.set_data(answer).unwrap();
            })
            .unwrap();
        let slot = received.clone();
        requestor
            .connect_selection_received(false, move |event| {
                slot.replace(Some(event.data.copy()));
            })
            .unwrap();
        Self {
            scene,
            _closer: closer,
            atoms: GdkAtomTable::new(),
            context,
            owner,
            requestor,
            _bodies: (owner_body, requestor_body),
            log,
            received,
        }
    }

    fn atom(&mut self, name: &str) -> GdkAtom {
        self.atoms.intern(name, false).unwrap()
    }

    fn owner_set(&mut self, widget: Option<&WidgetState>) -> String {
        let primary = self.atom("PRIMARY");
        let result = wait(
            &self.scene,
            self.context
                .selection_owner_set(widget, &primary, GDK_CURRENT_TIME),
        );
        self.scene.settle_for(SETTLE);
        match result {
            Ok(true) => "ret=1|ok".to_owned(),
            Ok(false) => "ret=0|ok".to_owned(),
            Err(_) => "ret=0|refused".to_owned(),
        }
    }

    /// The probe's convert(): the requestor converts PRIMARY to the target and the reply is
    /// rendered as on_received does.
    fn convert(&mut self, target_name: &str) -> String {
        let primary = self.atom("PRIMARY");
        let target_atom = self.atom(target_name);
        self.received.replace(None);
        let result = wait(
            &self.scene,
            self.context.selection_convert(
                &self.requestor,
                &primary,
                &target_atom,
                GDK_CURRENT_TIME,
            ),
        );
        let start = std::time::Instant::now();
        self.scene
            .settle_until(|| self.received.borrow().is_some() || start.elapsed() > REPLY_WAIT);
        let mut log = std::mem::take(&mut *self.log.borrow_mut());
        if let Some(data) = self.received.borrow_mut().take() {
            log.push(self.render(data));
        }
        format!(
            "ret={}|{}",
            u8::from(matches!(result, Ok(true))),
            if log.is_empty() {
                "-".to_owned()
            } else {
                log.join(",")
            }
        )
    }

    fn render(&self, data: SelectionData) -> String {
        if data.get_length() < 0 {
            return "received(-1)".to_owned();
        }
        let display = self
            .requestor
            .get_window()
            .and_then(|w| w.get_display().native_display())
            .unwrap();
        let payload = DisplaySelectionData::new(display.identity(), data.copy());
        let names = wait(
            &self.scene,
            payload.target_names(&display, SelectionByteOrder::Little),
        )
        .ok()
        .flatten();
        match names {
            Some(names) => {
                let mut names: Vec<String> = names.iter().map(|t| t.name().to_owned()).collect();
                names.sort();
                format!("received(targets:{})", names.join(" "))
            }
            None => format!(
                "received({})",
                String::from_utf8_lossy(data.data().unwrap_or_default())
            ),
        }
    }
}

#[test]
fn selection_add_targets_edges_and_the_display_of_received_data_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("selection_add_targets edges");
        let mut s = Stage::open();
        let check = |sweep: &mut Sweep, key: &str, got: String| {
            sweep.check(key, "probe", got, table.want(key).to_owned());
        };
        let owner = s.owner.clone();
        s.owner_set(Some(&owner));
        s.log.borrow_mut().clear();
        let primary = target("PRIMARY");
        // GTK refuses a NULL table (g_return_if_fail); an empty slice is the Rust twin and changes
        // nothing either, as the TARGETS row shows.
        let _ = s.owner.selection_add_targets(&primary, &[]);
        let _ = table.want("add_targets|empty");
        let got = s.convert("TARGETS");
        check(&mut sweep, "add_targets|empty targets", strip(&got));
        let repeated = s
            .owner
            .selection_add_targets(&primary, &[entry("x-d", 4), entry("x-d", 5)]);
        check(
            &mut sweep,
            "add_targets|repeated",
            if repeated.is_ok() { "ok" } else { "refused" }.to_owned(),
        );
        let got = s.convert("TARGETS");
        check(&mut sweep, "add_targets|repeated targets", strip(&got));
        let got = s.convert("x-d");
        check(&mut sweep, "add_targets|repeated convert", strip(&got));
        let other = s
            .owner
            .selection_add_targets(&target("SECONDARY"), &[entry("x-e", 6)]);
        check(
            &mut sweep,
            "add_targets|other selection",
            if other.is_ok() { "ok" } else { "refused" }.to_owned(),
        );
        let got = s.convert("x-e");
        check(
            &mut sweep,
            "add_targets|other selection convert primary",
            strip(&got),
        );
        let loose = Label::new("loose");
        let unrealized = loose
            .widget()
            .selection_add_targets(&primary, &[entry("x-e", 6)]);
        check(
            &mut sweep,
            "add_targets|unrealized widget",
            if unrealized.is_ok() { "ok" } else { "refused" }.to_owned(),
        );
        // gtk_selection_data_get_display of received data and its copy, then after the display
        // closed: the same display object, now closed.
        let x_d = s.atom("x-d");
        let primary_atom = s.atom("PRIMARY");
        s.received.replace(None);
        let _ = wait(
            &s.scene,
            s.context
                .selection_convert(&s.requestor, &primary_atom, &x_d, GDK_CURRENT_TIME),
        );
        assert!(s.scene.settle_until(|| s.received.borrow().is_some()));
        let data = s.received.borrow_mut().take().unwrap();
        let native = s
            .requestor
            .get_window()
            .and_then(|w| w.get_display().native_display())
            .unwrap();
        let display = native.identity();
        let payload = DisplaySelectionData::new(display.clone(), data);
        let copy = payload.copy();
        let same = |value: bool| if value { "same" } else { "other" };
        check(
            &mut sweep,
            "display|received",
            format!(
                "{}|copy={}",
                same(*payload.get_display() == display),
                same(*copy.get_display() == display)
            ),
        );
        s.owner_set(None);
        native.close();
        check(
            &mut sweep,
            "display|after close",
            format!(
                "{}|closed={}",
                same(*payload.get_display() == display),
                u8::from(payload.get_display().is_closed())
            ),
        );
        sweep.finish();
    });
}

/// The probe prints the selection-get and selection-received log without convert's return value.
fn strip(got: &str) -> String {
    got.split_once('|').map_or(got, |(_, rest)| rest).to_owned()
}
