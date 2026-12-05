//! Module: hex_toolkit.tests.verify_gtk.gm.recent
//! Purpose: Check RecentManager's "size" and "filename" notifications against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/recentgm.out (V/probes/gtk-missing/recentgm.c). Both open
//! an empty notify.xbel (the test's under CARGO_TARGET_TMPDIR, never the user's recent files) on a
//! loop of a plain main context and settle past the change timeout and the file observation. Only
//! notify names are compared: GTK's extra changed emission after its own write is a known s04
//! deviation. Unsettled rows compare no size (GTK's property lags until its reload).

use crate::fixture::{NATIVE_TIMEOUT, on_scenario_stack};
use crate::gtk_gm_support::{Log, filtered};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::recent::{RecentData, RecentManager};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TABLE: &str = include_str!("probes/recentgm.out");
const KEY_FIELDS: usize = 2;
/// The probe's settle(): longer than GTK's and HexTk's change timeout.
const SETTLE: Duration = Duration::from_millis(700);
/// The probe's wait for a file written by someone else.
const EXTERNAL_SETTLE: Duration = Duration::from_millis(1500);
const PUMP_STEP: Duration = Duration::from_millis(2);
/// A file with no bookmarks, as the probe writes it.
const EMPTY_XBEL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\"\n      \
     xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\"\n      \
     xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\"\n></xbel>\n";

fn now() -> i64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(elapsed.as_secs()).unwrap()
}

fn data() -> RecentData {
    RecentData {
        display_name: None,
        description: None,
        mime_type: "text/plain".to_owned(),
        app_name: "probe".to_owned(),
        app_exec: "probe %u".to_owned(),
        groups: Vec::new(),
        is_private: false,
    }
}

fn uri(name: &str) -> String {
    format!("file:///nonexistent/{name}.txt")
}

struct Loop {
    context: MainContext,
    main_loop: MainLoop,
}

impl Loop {
    fn open(&self, file: &PathBuf, log: &Log, prefix: &'static str) -> RecentManager {
        let opened = RecentManager::open(file.clone(), &self.main_loop, None, None);
        let manager = self
            .context
            .wait_future(opened, NATIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        let sink = log.clone();
        manager.connect_notify(None, move |event| {
            sink.push(format!("{prefix}:{}", event.name))
        });
        manager
    }

    fn settle(&self, period: Duration) {
        let start = Instant::now();
        while start.elapsed() < period {
            let _ = self.main_loop.main_iteration_do(false);
            let _ = self.context.iteration();
            std::thread::sleep(PUMP_STEP);
        }
    }
}

struct Rows {
    table: ProbeTable,
    sweep: Sweep,
    log: Log,
}

impl Rows {
    /// Compares one manager's notify names (prefix "n" or "other") and, settled, its size.
    fn check(&mut self, step: &str, manager: &RecentManager, prefix: &str, settled: bool) {
        let want = self.table.want(&format!("notify|{step}")).to_owned();
        let (want_log, want_size) = want.split_once('|').unwrap();
        let mark = format!("{prefix}:");
        let want_notes = filtered(want_log, |entry| entry.starts_with(&mark));
        let got_notes = filtered(&self.log.take(), |entry| entry.starts_with(&mark));
        self.sweep.check(step, "notify", got_notes, want_notes);
        if settled {
            let size = want_size.split(' ').next().unwrap();
            let got = format!("size:{}", manager.size());
            self.sweep.check(step, "size", got.as_str(), size);
        }
    }
}

#[test]
fn recent_manager_notifies_size_after_each_settled_count_change_and_never_filename_like_gtk() {
    on_scenario_stack(|| {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gtk-missing");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notify.xbel");
        std::fs::write(&file, "").unwrap();
        let context = MainContext::new();
        let looped = Loop {
            main_loop: MainLoop::new(context.clone()),
            context,
        };
        let log = Log::default();
        let m = looped.open(&file, &log, "n");
        let mut rows = Rows {
            table: ProbeTable::parse(TABLE, KEY_FIELDS),
            sweep: Sweep::new("recent manager notifications"),
            log: log.clone(),
        };
        let settled = |rows: &mut Rows, step: &str| {
            looped.settle(SETTLE);
            rows.check(step, &m, "n", true);
        };
        settled(&mut rows, "open");
        m.add_full(&uri("one"), &data(), now()).unwrap();
        rows.check("add one before settle", &m, "n", false);
        settled(&mut rows, "add one");
        m.add_full(&uri("one"), &data(), now()).unwrap();
        settled(&mut rows, "add one again");
        m.add_full(&uri("two"), &data(), now()).unwrap();
        m.add_full(&uri("three"), &data(), now()).unwrap();
        rows.check("add two and three before settle", &m, "n", false);
        settled(&mut rows, "add two and three");
        assert!(m.remove_item(&uri("missing")).is_err());
        settled(&mut rows, "remove missing");
        m.move_item(&uri("three"), Some(&uri("four"))).unwrap();
        settled(&mut rows, "move three to new four");
        m.move_item(&uri("two"), Some(&uri("four"))).unwrap();
        settled(&mut rows, "move two onto four");
        m.remove_item(&uri("one")).unwrap();
        rows.check("remove one before settle", &m, "n", false);
        settled(&mut rows, "remove one");
        assert_eq!(m.purge_items().unwrap(), 1);
        rows.check("purge before settle", &m, "n", true);
        settled(&mut rows, "purge");
        assert_eq!(m.purge_items().unwrap(), 0);
        m.add_full(&uri("five"), &data(), now()).unwrap();
        settled(&mut rows, "purge empty then add five");
        m.purge_items().unwrap();
        m.add_full(&uri("six"), &data(), now()).unwrap();
        settled(&mut rows, "purge then add six");
        // The probe's "write filename" row has no twin: filename is fixed by open().
        assert_eq!(m.filename(), Some(file.clone()));
        let other = looped.open(&file, &log, "other");
        other.add_full(&uri("seven"), &data(), now()).unwrap();
        other.add_full(&uri("eight"), &data(), now()).unwrap();
        looped.settle(EXTERNAL_SETTLE);
        let recorded = log.take();
        for (prefix, manager) in [("n", &m), ("other", &other)] {
            rows.log
                .push(recorded.trim_matches(|c| c == '[' || c == ']').to_owned());
            rows.check("other manager adds two", manager, prefix, true);
        }
        drop(other);
        settled(&mut rows, "other manager dropped");
        std::fs::write(&file, EMPTY_XBEL).unwrap();
        looped.settle(EXTERNAL_SETTLE);
        rows.check("external empty xbel", &m, "n", true);
        assert_eq!(m.filename(), Some(file));
        rows.sweep.finish();
    });
}

#[test]
fn a_model_only_recent_manager_publishes_size_the_same_way_at_once() {
    on_scenario_stack(|| {
        let manager = RecentManager::new();
        let log = Log::default();
        let sink = log.clone();
        manager.connect_notify(Some("size"), move |event| sink.push(event.name));
        let other = log.clone();
        manager.connect_notify(Some("filename"), move |event| other.push(event.name));
        manager.add_full(&uri("one"), &data(), now()).unwrap();
        assert_eq!(log.take(), "[size]", "a count change notifies");
        manager.add_full(&uri("one"), &data(), now()).unwrap();
        assert_eq!(log.take(), "[]", "an equal count does not");
        manager.purge_items().unwrap();
        assert_eq!(
            log.take(),
            "[]",
            "purging publishes zero silently, as GTK's purge"
        );
        manager.add_full(&uri("two"), &data(), now()).unwrap();
        assert_eq!(log.take(), "[size]");
    });
}
