//! Module: hex_toolkit.tests.verify_gtk.r08.acclife
//! Purpose: Sweep GtkAccelGroup members and signals through the group's life states, the
//! GtkAccelMap functions on a path in every path state, their edge inputs, the keycode
//! accelerator functions against the Xvfb keymap and the accel_changed class method with
//! re-entrant accel-changed handlers, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/acclife.out (V/probes/gtk2-r08/acclife.c). GtkAccelGroup has no destroy:
//! its states are fresh, populated (closure "one" on <Control>a), locked, attached to a scene
//! window, detached and owner-destroyed (window destroyed while attached). GTK's accel map is a
//! singleton, HexTk's an application-owned AcceleratorMap; map files live under V/home only.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{
    AcceleratorChange, AcceleratorClosure, AcceleratorFlags, AcceleratorGroup,
    AcceleratorGroupClass, AcceleratorKey, AcceleratorMap, AcceleratorPolicy,
    accel_groups_activate, accel_groups_from_object, accelerator_get_label_with_keycode,
    accelerator_name_with_keycode, accelerator_parse_with_keycode,
};
use hex_toolkit::gdk_keymap::GdkKeymap;
use std::path::PathBuf;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/acclife.out");
const KEY_FIELDS: usize = 2;
const SHIFT: u32 = 1;
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
const GSTATES: [&str; 6] = [
    "fresh",
    "populated",
    "locked",
    "attached",
    "detached",
    "owner-destroyed",
];
const GMEMBERS: [&str; 16] = [
    "activate",
    "connect",
    "connect_by_path",
    "disconnect",
    "disconnect_key",
    "find",
    "get_is_locked",
    "get_modifier_mask",
    "lock",
    "unlock",
    "query",
    "from_accel_closure",
    "groups_from_object",
    "groups_activate",
    "prop is-locked",
    "prop modifier-mask",
];
const MSTATES: [&str; 6] = [
    "absent", "added", "changed", "locked", "unlocked", "filtered",
];
const MMEMBERS: [&str; 15] = [
    "add_entry",
    "lookup_entry",
    "change_entry",
    "change_entry keep",
    "lock_path",
    "unlock_path",
    "add_filter",
    "foreach",
    "foreach_unfiltered",
    "save",
    "save_fd",
    "load",
    "load_fd",
    "load_scanner",
    "get",
];
const MAP_DIR: &str = "gtk2-r08-accels";

fn key(c: char, modifiers: u32) -> AcceleratorKey {
    AcceleratorKey {
        keyval: u32::from(c),
        modifiers,
    }
}

/// gdk_keyval_name of the latin keys these rows use; "0" for no key.
fn keyname(keyval: u32) -> String {
    match keyval {
        0 => "0".to_owned(),
        _ => char::from_u32(keyval).map_or_else(|| format!("{keyval:x}"), String::from),
    }
}

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn closure(log: &Log, name: &'static str) -> AcceleratorClosure {
    let sink = log.clone();
    AcceleratorClosure::new(move |_| {
        sink.push(name);
        true
    })
}

fn change_note(change: &AcceleratorChange) -> String {
    format!(
        "changed {} {:x}",
        keyname(change.entry.key.keyval),
        change.entry.key.modifiers
    )
}

fn base_map(policy: &AcceleratorPolicy) -> AcceleratorMap {
    let map = AcceleratorMap::new(policy.clone());
    map.add_entry("<r08>/g", key('g', CONTROL)).unwrap();
    map
}

fn group_row(scene: &Scene, map: &AcceleratorMap, name: &str, state: usize) -> String {
    let policy = AcceleratorPolicy::default();
    let log = Log::default();
    let g = AcceleratorGroup::new(&policy);
    let window = scene.window();
    let target = window.accelerator_target();
    let one = closure(&log, "one");
    if state != 0 {
        g.connect(key('a', CONTROL), AcceleratorFlags::VISIBLE, &one)
            .unwrap();
    }
    if state == 2 {
        g.lock();
    }
    if state >= 3 {
        window.add_accel_group(&g).unwrap();
    }
    if state == 4 {
        window.remove_accel_group(&g).unwrap();
    }
    if state == 5 {
        window.widget().destroy();
    }
    let sink = log.clone();
    g.connect_lock_changed(move |_| sink.push("n:is-locked"));
    let sink = log.clone();
    g.connect_changed(move |change| sink.push(&change_note(change)));
    let sink = log.clone();
    g.connect_activation(None, move |event| {
        sink.push(&format!(
            "accel-activate {} {:x}",
            keyname(event.key.keyval),
            event.key.modifiers
        ));
        false
    });
    log.take();
    let count = |c: char| g.query(key(c, CONTROL)).len();
    let value = match name {
        "activate" => b01(g.activate(&target, key('a', CONTROL))).to_owned(),
        "connect" => {
            let _ = g.connect(
                key('b', CONTROL),
                AcceleratorFlags::default(),
                &closure(&log, "two"),
            );
            count('b').to_string()
        }
        "connect_by_path" => {
            let _ = g.connect_by_path(map, "<r08>/g", &closure(&log, "path"));
            count('g').to_string()
        }
        "disconnect" => {
            let removed = g.disconnect(Some(&one));
            format!("{} {}", b01(removed), count('a'))
        }
        "disconnect_key" => {
            let removed = g.disconnect_key(key('a', CONTROL));
            format!("{} {}", b01(removed), count('a'))
        }
        "find" => g.find(|_| true).map_or_else(
            || "none".to_owned(),
            |entry| format!("{} {:x}", keyname(entry.key.keyval), entry.key.modifiers),
        ),
        "get_is_locked" => b01(g.get_is_locked()).to_owned(),
        "get_modifier_mask" => format!("{:x}", g.get_modifier_mask()),
        "lock" => {
            g.lock();
            b01(g.get_is_locked()).to_owned()
        }
        "unlock" => {
            if state == 2 {
                g.unlock().unwrap();
            } else {
                assert!(g.unlock().is_err(), "unlock of an unlocked group refused");
            }
            b01(g.get_is_locked()).to_owned()
        }
        "query" => count('a').to_string(),
        "from_accel_closure" => {
            let same = one.group().is_some_and(|found| found.same_group(&g));
            (if same { "group" } else { "null" }).to_owned()
        }
        "groups_from_object" => accel_groups_from_object(&target).len().to_string(),
        "groups_activate" => {
            b01(accel_groups_activate(&target, key('a', CONTROL), &policy)).to_owned()
        }
        "prop is-locked" => g.get_is_locked().to_string(),
        "prop modifier-mask" => format!("0x{:x}", g.get_modifier_mask()),
        other => panic!("unknown member {other}"),
    };
    format!("{value}|{}", log.take())
}

#[test]
fn accel_group_members_and_signals_act_like_gtk_in_every_life_state() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let map = base_map(&AcceleratorPolicy::default());
        let mut sweep = Sweep::new("accel group life states");
        for name in GMEMBERS {
            for (state, label) in GSTATES.iter().enumerate() {
                let got = group_row(&scene, &map, name, state);
                let want = table.want(&format!("group|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn map_dir() -> PathBuf {
    let home = std::env::var_os("HOME").expect("the runner sets HOME under V");
    let dir = PathBuf::from(home).join(MAP_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn look(map: &AcceleratorMap, path: &str) -> String {
    match map.lookup_entry(path).ok().flatten() {
        Some(entry) => format!("{} {:x}", keyname(entry.key.keyval), entry.key.modifiers),
        None => "none".to_owned(),
    }
}

fn saved_line(text: &str, path: &str) -> String {
    let needle = format!("\"{path}\"");
    text.lines()
        .find(|line| line.contains(&needle))
        .map_or_else(|| "absent".to_owned(), str::to_owned)
}

/// (found, changed flag) of path in a foreach walk, as the probe's visit().
fn walk(map: &AcceleratorMap, path: &str, filtered: bool) -> String {
    let (mut found, mut changed) = (0, -1);
    let mut visit = |entry: &hex_toolkit::accelerator::AcceleratorMapEntry| {
        if entry.path == path {
            found += 1;
            changed = i32::from(entry.changed);
        }
    };
    if filtered {
        map.foreach(&mut visit);
    } else {
        map.foreach_unfiltered(&mut visit);
    }
    format!("{found} {}", if found > 0 { changed } else { -1 })
}

fn map_row(
    map: &AcceleratorMap,
    dir: &std::path::Path,
    log: &Log,
    name: &str,
    state: usize,
) -> String {
    let path = format!("<r08>/{}-{}", name.replace(' ', "_"), MSTATES[state]);
    if state != 0 {
        map.add_entry(&path, key('s', CONTROL)).unwrap();
    }
    if state == 2 || state == 4 {
        map.change_entry(&path, key('t', ALT), true).unwrap();
    }
    if state == 3 || state == 4 {
        map.lock_path(&path).unwrap();
    }
    if state == 4 {
        map.unlock_path(&path).unwrap();
    }
    if state == 5 {
        map.add_filter(&path);
    }
    log.take();
    let changed = |result: Result<bool, _>| b01(result.unwrap_or(false));
    let value = match name {
        "add_entry" => {
            let _ = map.add_entry(&path, key('u', SHIFT));
            look(map, &path)
        }
        "lookup_entry" => look(map, &path),
        "change_entry" | "change_entry keep" => {
            let result = map.change_entry(&path, key('v', CONTROL), name == "change_entry");
            format!("{} {}", changed(result), look(map, &path))
        }
        "lock_path" | "unlock_path" => {
            if name == "lock_path" {
                let _ = map.lock_path(&path);
            } else {
                let _ = map.unlock_path(&path);
            }
            let result = map.change_entry(&path, key('w', 0), true);
            format!("{} {}", changed(result), look(map, &path))
        }
        "add_filter" => {
            map.add_filter(&path);
            walk(map, &path, true)
                .split(' ')
                .next()
                .unwrap_or("0")
                .to_owned()
        }
        "foreach" => walk(map, &path, true),
        "foreach_unfiltered" => walk(map, &path, false),
        "save" => {
            let file = dir.join("save.map");
            map.save(&file).unwrap();
            saved_line(&std::fs::read_to_string(&file).unwrap(), &path)
        }
        "save_fd" => {
            let mut buffer = Vec::new();
            map.save_fd(&mut buffer).unwrap();
            saved_line(&String::from_utf8(buffer).unwrap(), &path)
        }
        "load" => {
            let file = dir.join("load.map");
            std::fs::write(&file, format!("(gtk_accel_path \"{path}\" \"<Shift>x\")\n")).unwrap();
            let _ = map.load(&file);
            look(map, &path)
        }
        "load_fd" => {
            let text = format!("(gtk_accel_path \"{path}\" \"<Alt>y\")\n");
            let _ = map.load_fd(&mut text.as_bytes());
            look(map, &path)
        }
        "load_scanner" => {
            let _ = map.load_scanner(&format!("(gtk_accel_path \"{path}\" \"<Control>z\")\n"));
            look(map, &path)
        }
        "get" => {
            // Identity through shared state: an entry added through one handle is seen
            // through the other (the identity check's own notify is not part of the row).
            let probe = format!("{path}-identity");
            map.get().add_entry(&probe, key('k', 0)).unwrap();
            let same = map.get().lookup_entry(&probe).ok().flatten().is_some();
            log.take();
            (if same { "same" } else { "other" }).to_owned()
        }
        other => panic!("unknown member {other}"),
    };
    format!("{value}|{}", log.take())
}

fn watched_map(log: &Log) -> AcceleratorMap {
    let map = base_map(&AcceleratorPolicy::default());
    let sink = log.clone();
    map.connect_changed(move |entry| {
        let tail = entry.path.rsplit('/').next().unwrap_or_default().to_owned();
        sink.push(&format!(
            "changed {tail} {} {:x}",
            keyname(entry.key.keyval),
            entry.key.modifiers
        ));
    });
    map
}

#[test]
fn accel_map_functions_act_like_gtk_in_every_path_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let log = Log::default();
        let map = watched_map(&log);
        let dir = map_dir();
        let mut sweep = Sweep::new("accel map path states");
        for name in MMEMBERS {
            for (state, label) in MSTATES.iter().enumerate() {
                let got = map_row(&map, &dir, &log, name, state);
                let want = table.want(&format!("map|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        sweep.finish();
    });
}

/// A writer that refuses every byte: the probe's read-only descriptor.
struct Refusing;

impl std::io::Write for Refusing {
    fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn accel_map_edge_inputs_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let log = Log::default();
        let map = watched_map(&log);
        let dir = map_dir();
        let mut sweep = Sweep::new("accel map edges");
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("edge|{step}"));
            sweep.check(step, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        map.add_entry("<r08>/edge", key('e', CONTROL)).unwrap();
        log.take();
        let refused = map.save_fd(&mut Refusing).is_err();
        assert!(refused, "an unwritable stream reports the failure");
        row("save_fd unwritable", "0".into(), &log);
        let garbage = "garbage ((( \"<r08>/edge\" \"<Shift>q\"\n(gtk_accel_path \"<r08>/edge\")\n";
        let _ = map.load_fd(&mut garbage.as_bytes());
        row("load_fd garbage", look(&map, "<r08>/edge"), &log);
        let _ = map.load(dir.join("missing.map"));
        row("load missing file", look(&map, "<r08>/edge"), &log);
        let found = map.lookup_entry("<r08>/edge").ok().flatten().is_some();
        row("lookup null key", b01(found).into(), &log);
        let _ = map.lock_path("<r08>/never-added");
        let shown = look(&map, "<r08>/never-added");
        row("lock absent path", shown.replace("none", "0 0"), &log);
        let _ = map.unlock_path("<r08>/never-added");
        row("unlock absent path", look(&map, "<r08>/never-added"), &log);
        map.lock_path("<r08>/edge").unwrap();
        map.lock_path("<r08>/edge").unwrap();
        map.unlock_path("<r08>/edge").unwrap();
        let changed = map
            .change_entry("<r08>/edge", key('r', 0), true)
            .unwrap_or(false);
        row("lock twice unlock once", b01(changed).into(), &log);
        map.unlock_path("<r08>/edge").unwrap();
        let _ = map.unlock_path("<r08>/edge");
        let changed = map
            .change_entry("<r08>/edge", key('r', CONTROL), true)
            .unwrap_or(false);
        row("unlock unlocked", b01(changed).into(), &log);
        std::fs::remove_dir_all(&dir).unwrap();
        sweep.finish();
    });
}

#[test]
fn accelerator_keycode_functions_match_gtk_on_the_xvfb_keymap() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = scene.runtime().window_environment();
        let services = environment.native_services().expect("scene services");
        let display = services.displays.get_default_display().expect("display");
        let keymap = wait(&scene, GdkKeymap::get_for_display(&display)).unwrap();
        let policy = AcceleratorPolicy::default();
        let mut sweep = Sweep::new("keycode accelerator functions");
        let kc_a = keymap
            .get_entries_for_keyval(u32::from('a'))
            .first()
            .map_or(0, |entry| entry.keycode);
        sweep.check(
            "keycode of a",
            "keymap",
            kc_a.to_string().as_str(),
            table.want("keycode|keycode of a"),
        );
        for (row, want) in table.rows() {
            let Some(call) = row.strip_prefix("keycode|") else {
                continue;
            };
            let got = if let Some(text) = call.strip_prefix("parse ") {
                match accelerator_parse_with_keycode(&policy, text, &keymap) {
                    Ok(parsed) => format!(
                        "{:x} {:x} [{}]",
                        parsed.key.keyval,
                        parsed.key.modifiers,
                        parsed
                            .keycodes
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                    Err(_) => "0 0 []".to_owned(),
                }
            } else if let Some(args) = call
                .strip_prefix("name ")
                .or_else(|| call.strip_prefix("label "))
            {
                let parts: Vec<&str> = args.split(' ').collect();
                let k = AcceleratorKey {
                    keyval: u32::from_str_radix(parts[0], 16).unwrap(),
                    modifiers: u32::from_str_radix(parts[2], 16).unwrap(),
                };
                let code: u32 = parts[1].parse().unwrap();
                if call.starts_with("name ") {
                    accelerator_name_with_keycode(&policy, k, code, &keymap)
                } else {
                    accelerator_get_label_with_keycode(k, code, &keymap)
                }
            } else {
                continue;
            };
            sweep.check(call, "keymap", got.as_str(), want);
        }
        sweep.finish();
    });
}

/// Logs the accel_changed class method of a group.
struct Changed(Log);

impl AcceleratorGroupClass for Changed {
    fn accel_changed(&self, _group: &AcceleratorGroup, change: &AcceleratorChange) {
        self.0.push(&format!("class {}", change_note(change)));
    }
}

#[test]
fn accel_changed_class_method_and_reentrant_handlers_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("accel changed class and reentrancy");
        let log = Log::default();
        let policy = AcceleratorPolicy::default();
        let map = AcceleratorMap::new(policy.clone());
        let sink = log.clone();
        map.connect_changed(move |entry| {
            let tail = entry.path.rsplit('/').next().unwrap_or_default().to_owned();
            sink.push(&format!(
                "changed {tail} {} {:x}",
                keyname(entry.key.keyval),
                entry.key.modifiers
            ));
        });
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("vfunc|{step}"));
            sweep.check(step, "class", got.as_str(), want);
        };
        let g = AcceleratorGroup::new(&policy);
        g.set_class(Some(Rc::new(Changed(log.clone()))));
        let sink = log.clone();
        g.connect_changed(move |change| sink.push(&change_note(change)));
        let c = closure(&log, "c");
        g.connect(key('c', CONTROL), AcceleratorFlags::default(), &c)
            .unwrap();
        row("connect", log.take());
        let refused = g.connect(
            key('\0', CONTROL),
            AcceleratorFlags::default(),
            &closure(&log, "z"),
        );
        assert!(refused.is_err(), "keyval 0 refused");
        row("connect keyval 0", log.take());
        g.disconnect(Some(&c));
        row("disconnect", log.take());
        g.disconnect(Some(&c));
        row("disconnect again", log.take());
        map.add_entry("<r08>/vpath", key('p', CONTROL)).unwrap();
        log.take();
        g.connect_by_path(&map, "<r08>/vpath", &closure(&log, "p"))
            .unwrap();
        row("connect_by_path", log.take());
        map.change_entry("<r08>/vpath", key('o', CONTROL), true)
            .unwrap();
        row("path changed", log.take());
        drop(g);
        row("dropped", log.take());
        let re = AcceleratorGroup::new(&policy);
        let sink = log.clone();
        re.connect_changed(move |change| sink.push(&change_note(change)));
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, s, weak) = (log.clone(), slot.clone(), re.downgrade());
        let id = re.connect_changed(move |change| {
            sink.push(&format!("reconnect {}", keyname(change.entry.key.keyval)));
            if let (Some(group), Some(id)) = (weak.upgrade(), s.take()) {
                group.disconnect_changed(id);
                let y = AcceleratorClosure::new(|_| true);
                let _ = group.connect(
                    key('y', change.entry.key.modifiers),
                    AcceleratorFlags::default(),
                    &y,
                );
            }
        });
        slot.set(Some(id));
        re.connect(
            key('x', CONTROL),
            AcceleratorFlags::default(),
            &closure(&log, "x"),
        )
        .unwrap();
        let n = re.query(key('y', CONTROL)).len();
        row("changed handler connects", format!("{n}|{}", log.take()));
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, s, weak) = (log.clone(), slot.clone(), re.downgrade());
        let id = re.connect_changed(move |change| {
            sink.push(&format!("drop {}", keyname(change.entry.key.keyval)));
            if let (Some(group), Some(id)) = (weak.upgrade(), s.take()) {
                group.disconnect_changed(id);
                group.disconnect(Some(&change.entry.closure));
            }
        });
        slot.set(Some(id));
        re.connect(
            key('w', CONTROL),
            AcceleratorFlags::default(),
            &closure(&log, "w"),
        )
        .unwrap();
        let n = re.query(key('w', CONTROL)).len();
        row("changed handler disconnects", format!("{n}|{}", log.take()));
        sweep.finish();
    });
}
