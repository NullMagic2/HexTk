//! Module: hex_toolkit.tests.verify_gtk.k10.accel
//! Purpose: Sweep GtkAccelGroup locking, connection, query, find, disconnection and activation
//! and GtkAccelMap entries, locks, conflicts, filters and persistence against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/accel.out (V/probes/gtk-k10/accel.c), one step per row
//! with the value and the signals logged during it: the group's is-locked notify (HexTk's
//! lock-changed) and accel-changed (changed), and the map's changed. The map is an application
//! map (GTK's process singleton) and persists only to files under the verification directory,
//! never the user's accel map.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::accelerator::{
    AcceleratorClosure, AcceleratorFlags, AcceleratorGroup, AcceleratorKey, AcceleratorMap,
    AcceleratorPolicy, AcceleratorTarget,
};
use std::path::PathBuf;

const TABLE: &str = include_str!("probes/accel.out");
const KEY_FIELDS: usize = 2;
const CONTROL: u32 = 1 << 2;
const SHIFT: u32 = 1;
const VISIBLE: u32 = 1;
/// Persistence files live under the verification HOME the runner sets, never the user's.
const MAP_DIR: &str = ".cache/hextk-k10-accel";
const NO_KEY: AcceleratorKey = AcceleratorKey {
    keyval: 0,
    modifiers: 0,
};

fn key(keyval: char, modifiers: u32) -> AcceleratorKey {
    AcceleratorKey {
        keyval: keyval as u32,
        modifiers,
    }
}

/// gdk_keyval_name for the keys the probe uses (lower-case Latin letters and 0).
fn keyname(keyval: u32) -> String {
    match char::from_u32(keyval) {
        Some(letter) if letter.is_ascii_alphabetic() => letter.to_string(),
        _ => "0".to_owned(),
    }
}

fn recorded_group(log: &Log) -> AcceleratorGroup {
    let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    let sink = log.clone();
    group.connect_lock_changed(move |_| sink.push("n:is-locked"));
    let sink = log.clone();
    group.connect_changed(move |change| {
        let k = change.entry.key;
        sink.push(&format!("changed {} {:x}", keyname(k.keyval), k.modifiers));
    });
    group
}

fn named_closure(log: &Log, name: &'static str, handled: bool) -> AcceleratorClosure {
    let sink = log.clone();
    AcceleratorClosure::new(move |_| {
        sink.push(name);
        handled
    })
}

#[test]
fn accel_group_lock_counting_and_mask_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("accel group locks");
        let log = Log::default();
        let g = recorded_group(&log);
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("group|{step}"));
            sweep.check(step, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let locked = |g: &AcceleratorGroup| u32::from(g.get_is_locked()).to_string();
        row(
            "new",
            format!("locked={} mask={:x}", locked(&g), g.get_modifier_mask()),
        );
        g.lock();
        row("lock", locked(&g));
        g.lock();
        row("lock twice", locked(&g));
        let _ = g.unlock();
        row("unlock once", locked(&g));
        let _ = g.unlock();
        row("unlock twice", locked(&g));
        let _ = g.unlock();
        row("unlock unlocked", locked(&g));
        sweep.finish();
    });
}

#[test]
fn accel_group_connects_activates_and_disconnects_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("accel group entries");
        let log = Log::default();
        let g = recorded_group(&log);
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("group|{step}"));
            sweep.check(step, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let one = named_closure(&log, "one", false);
        let two = named_closure(&log, "two", true);
        let three = named_closure(&log, "three", true);
        let visible = AcceleratorFlags::from_bits(VISIBLE).unwrap();
        let none = AcceleratorFlags::from_bits(0).unwrap();
        let _ = g.connect(key('a', CONTROL), visible, &one);
        row("connect one", "0".to_owned());
        let _ = g.connect(key('A', CONTROL), none, &two);
        row("connect two upper", "0".to_owned());
        let _ = g.connect(key('b', SHIFT), none, &three);
        row("connect three", "0".to_owned());
        let found = g.query(key('a', CONTROL));
        let flags = |index: usize| found.get(index).map_or(0, |entry| entry.flags.bits());
        row(
            "query a",
            format!("{} flags={:x},{:x}", found.len(), flags(0), flags(1)),
        );
        row("query z", g.query(key('z', 0)).len().to_string());
        let three_id = three.id();
        let found = g.find(|entry| entry.closure.id() == three_id);
        row(
            "find three",
            found.map_or_else(
                || "null 0".to_owned(),
                |entry| format!("{} {:x}", keyname(entry.key.keyval), entry.key.modifiers),
            ),
        );
        let target = AcceleratorTarget::new("t");
        let flag = |value: bool| u32::from(value).to_string();
        row("activate a", flag(g.activate(&target, key('a', CONTROL))));
        row("activate q", flag(g.activate(&target, key('q', 0))));
        row("disconnect two", flag(g.disconnect(Some(&two))));
        row("disconnect two again", flag(g.disconnect(Some(&two))));
        row(
            "activate a after",
            flag(g.activate(&target, key('a', CONTROL))),
        );
        row("disconnect_key b", flag(g.disconnect_key(key('b', SHIFT))));
        row(
            "disconnect_key b again",
            flag(g.disconnect_key(key('b', SHIFT))),
        );
        let zero = named_closure(&log, "zero", false);
        let _ = g.connect(NO_KEY, none, &zero);
        row("connect keyval 0", "-".to_owned());
        row("disconnect null", flag(g.disconnect(None)));
        sweep.finish();
    });
}

fn lookup(map: &AcceleratorMap, path: &str) -> String {
    match map.lookup_entry(path).ok().flatten() {
        Some(entry) => format!("{} {:x}", keyname(entry.key.keyval), entry.key.modifiers),
        None => "none".to_owned(),
    }
}

fn map_dir() -> PathBuf {
    let home = std::env::var_os("HOME").expect("the runner sets HOME under V");
    let dir = PathBuf::from(home).join(MAP_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn accel_map_entries_locks_conflicts_filters_and_files_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("accel map");
        let log = Log::default();
        let map = AcceleratorMap::new(AcceleratorPolicy::default());
        let sink = log.clone();
        map.connect_changed(move |entry| {
            sink.push(&format!(
                "changed {} {} {:x}",
                entry.path,
                keyname(entry.key.keyval),
                entry.key.modifiers
            ));
        });
        let mut rows: Vec<(String, String)> = Vec::new();
        let mut row = |step: &str, got: String| rows.push((step.to_owned(), got));
        let flag = |value: Result<bool, _>| u32::from(value.unwrap_or(false));
        let _ = map.add_entry("<k10>/x", key('x', CONTROL));
        row(
            "add x",
            format!("{}|{}", lookup(&map, "<k10>/x"), log.take()),
        );
        let _ = map.add_entry("<k10>/x", key('y', 0));
        row(
            "add x again",
            format!("{}|{}", lookup(&map, "<k10>/x"), log.take()),
        );
        let _ = map.add_entry("<k10>/z", NO_KEY);
        row(
            "add z empty",
            format!("{}|{}", lookup(&map, "<k10>/z"), log.take()),
        );
        row(
            "lookup missing",
            format!("{}|{}", lookup(&map, "<k10>/missing"), log.take()),
        );
        let changed = flag(map.change_entry("<k10>/x", key('y', CONTROL), false));
        let got = format!("{changed} {}|{}", lookup(&map, "<k10>/x"), log.take());
        row("change x", got);
        let changed = flag(map.change_entry("<k10>/x", key('y', CONTROL), false));
        let got = format!("{changed} {}|{}", lookup(&map, "<k10>/x"), log.take());
        row("change x same", got);
        let changed = flag(map.change_entry("<k10>/missing", key('m', 0), true));
        let got = format!("{changed} {}|{}", lookup(&map, "<k10>/missing"), log.take());
        row("change missing", got);
        let _ = map.lock_path("<k10>/x");
        let changed = flag(map.change_entry("<k10>/x", key('w', 0), true));
        let got = format!("{changed} {}|{}", lookup(&map, "<k10>/x"), log.take());
        row("change locked", got);
        let _ = map.unlock_path("<k10>/x");
        for (step, replace) in [
            ("change conflict keep", false),
            ("change conflict replace", true),
        ] {
            let changed = flag(map.change_entry("<k10>/z", key('y', CONTROL), replace));
            let got = format!(
                "{changed} {} {}|{}",
                lookup(&map, "<k10>/z"),
                lookup(&map, "<k10>/x"),
                log.take()
            );
            row(step, got);
        }
        let changed = flag(map.change_entry("<k10>/z", NO_KEY, false));
        let got = format!("{changed} {}|{}", lookup(&map, "<k10>/z"), log.take());
        row("change clear", got);
        let listed = |filtered: bool| {
            let mut names = Vec::new();
            let mut visit = |entry: &hex_toolkit::accelerator::AcceleratorMapEntry| {
                if entry.path.starts_with("<k10>") {
                    names.push(format!("{}:{}", entry.path, u32::from(entry.changed)));
                }
            };
            if filtered {
                map.foreach(&mut visit);
            } else {
                map.foreach_unfiltered(&mut visit);
            }
            names.sort();
            format!("{}|[{}]", names.len(), names.join(","))
        };
        row("foreach", listed(true));
        row("foreach unfiltered", listed(false));
        map.add_filter("<k10>/z");
        row("foreach filtered", listed(true));
        let dir = map_dir();
        let saved = dir.join("accel-k10.map");
        map.save(&saved).unwrap();
        let text = std::fs::read_to_string(&saved).unwrap();
        for line in text.lines().filter(|line| line.contains("<k10>")) {
            row("saved line", format!("{line}|[]"));
        }
        let input = dir.join("accel-k10-in.map");
        std::fs::write(
            &input,
            "(gtk_accel_path \"<k10>/x\" \"<Shift>q\")\n; (gtk_accel_path \"<k10>/n\" \"\")\n\
             (gtk_accel_path \"<k10>/new\" \"<Alt>n\")\n",
        )
        .unwrap();
        let _ = map.load(&input);
        row(
            "load x",
            format!("{}|{}", lookup(&map, "<k10>/x"), log.take()),
        );
        row(
            "load new",
            format!("{}|{}", lookup(&map, "<k10>/new"), log.take()),
        );
        row(
            "load commented",
            format!("{}|{}", lookup(&map, "<k10>/n"), log.take()),
        );
        std::fs::remove_dir_all(&dir).unwrap();
        let want: Vec<(String, String)> = table
            .rows()
            .filter(|(k, _)| k.starts_with("map|"))
            .map(|(k, v)| (k.trim_start_matches("map|").to_owned(), v.to_owned()))
            .collect();
        assert_eq!(rows.len(), want.len(), "accel map row count: {rows:?}");
        // gtk_accel_map_foreach walks a hash table: its order is unspecified, compare as sets.
        let sorted = |value: &str| match value.split_once("|[") {
            Some((count, list)) => {
                let mut names: Vec<&str> = list.trim_end_matches(']').split(',').collect();
                names.sort_unstable();
                format!("{count}|[{}]", names.join(","))
            }
            None => value.to_owned(),
        };
        for ((step, got), (wstep, wv)) in rows.iter().zip(&want) {
            let want = if step.starts_with("foreach") {
                sorted(wv)
            } else {
                wv.clone()
            };
            sweep.check(step, wstep, got.as_str(), want.as_str());
        }
        sweep.finish();
    });
}

const FUNCTIONS: &str = include_str!("probes/accelfn.out");

fn parse_hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap()
}

#[test]
fn accelerator_parse_name_label_valid_and_mask_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(FUNCTIONS, KEY_FIELDS);
        let policy = AcceleratorPolicy::default();
        let format = hex_toolkit::accelerator::AcceleratorLabelFormat::default();
        let mut sweep = Sweep::new("accelerator functions");
        for (row, want) in table.rows() {
            let (kind, input) = row.split_once('|').unwrap();
            let pair = || {
                let (keyval, mods) = input.split_once(' ').unwrap();
                AcceleratorKey {
                    keyval: parse_hex(keyval),
                    modifiers: parse_hex(mods),
                }
            };
            let got = match kind {
                "parse" => {
                    // GTK leaves 0 0 when it rejects the text, except a lone modifier list.
                    let k = policy.parse(input).unwrap_or(NO_KEY);
                    format!("{:x} {:x}", k.keyval, k.modifiers)
                }
                "name" => policy.name(pair()),
                "label" => format.format(pair()),
                "valid" => {
                    u32::from(hex_toolkit::accelerator::accelerator_valid(pair())).to_string()
                }
                "mask" if input == "default" => format!("{:x}", policy.get_default_mod_mask()),
                "mask" => {
                    policy.set_default_mod_mask(CONTROL | SHIFT);
                    format!("{:x}", policy.get_default_mod_mask())
                }
                _ => continue,
            };
            sweep.check(kind, input, got.as_str(), want);
        }
        sweep.finish();
    });
}
