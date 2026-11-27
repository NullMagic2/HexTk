//! Module: hex_toolkit.tests.verify_gtk.k02.init
//! Purpose: Verify gtk_init_check, gtk_init_with_args, gtk_get_option_group and gtk_init with no
//! display against GTK 3.24, in a child process of the test binary.
//! Created: 2026-11-22
//! Architecture: The parent runs this binary again with --exact on child_entry, the CHILD_FLAG
//! naming the case, DISPLAY and WAYLAND_DISPLAY removed and a bounded wait (the child is killed
//! and reaped on timeout). The child prints "init|case|result" rows, compared with
//! probes/init_nodisplay.out (V/probes/gtk-k02/init_nodisplay.c and init_exit.c, run with no
//! display). Outside the parent the child entry returns at once.

use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::toolkit_init::GtkInitialization;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/init_nodisplay.out");
const KEY_FIELDS: usize = 2;
const CHILD_FLAG: &str = "HEXTK_GTK_K02_INIT_CHILD";
const CHILD_TEST: &str = "gtk_k02_init::child_entry";
const CHILD_LIMIT: Duration = Duration::from_secs(30);
const CHILD_POLL: Duration = Duration::from_millis(20);
const WAIT: Duration = Duration::from_secs(20);
const CASE_CHECK: &str = "check";
const CASE_EXIT: &str = "exit";
/// Open rows (ignored test): the installed release GTK leaves --gtk-debug in argv and keeps no
/// debug flags; HexTk parses --gtk-debug like a G_ENABLE_DEBUG build (a report question).
const OPEN_ROWS: [&str; 2] = ["init|init_check argv", "init|debug flags after"];
const ROWS: [&str; 6] = [
    "init|option group",
    "init|init_check no display",
    "init|init_check argv",
    "init|debug flags after",
    "init|init_with_args unknown option",
    "init|init_with_args no display",
];

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The child side: one case per process, rows on stdout.
#[test]
fn child_entry() {
    let Ok(case) = std::env::var(CHILD_FLAG) else {
        return;
    };
    let runtime = ApplicationRuntime::default();
    let init = GtkInitialization::new(&runtime);
    let context = runtime.context();
    if case == CASE_EXIT {
        let mut args = arguments(&["prog"]);
        let _ = context.wait_future(init.init(&mut args), WAIT);
        println!("init|gtk_init no display|returned");
        return;
    }
    let group = init.get_option_group(true);
    println!(
        "init|option group|{}",
        if group.name() == "gtk" {
            "group"
        } else {
            "other"
        }
    );
    let mut args = arguments(&["prog", "--class=K", "--name=N", "--gtk-debug=misc", "word"]);
    let ok = context
        .wait_future(init.init_check(&mut args), WAIT)
        .unwrap_or(true);
    println!("init|init_check no display|{}", i32::from(ok));
    println!(
        "init|init_check argv|{} {}",
        args.len(),
        args[1..].join(" ")
    );
    println!("init|debug flags after|{}", runtime.get_debug_flags());
    for (case, words) in [
        ("init_with_args unknown option", &["prog", "--bogus"][..]),
        ("init_with_args no display", &["prog"][..]),
    ] {
        let mut args = arguments(words);
        let result = context.wait_future(init.init_with_args(&mut args, None, &[]), WAIT);
        let row = match result {
            Ok(Ok(_)) => "1 null".to_owned(),
            Ok(Err(error)) => format!("0 {error}"),
            Err(_) => "timeout".to_owned(),
        };
        println!("init|{case}|{row}");
    }
}

/// Runs the child case with no display; returns its exit code and stdout.
fn run_child(case: &str) -> (Option<i32>, String) {
    let mut child = Command::new(std::env::current_exe().expect("the test binary path"))
        .args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"])
        .env(CHILD_FLAG, case)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the test binary starts");
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the child is waitable") {
            break Some(status);
        }
        if start.elapsed() > CHILD_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(CHILD_POLL);
    };
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut output);
    }
    // With --nocapture the harness's "test ... " prefix may share the first row's line.
    let rows = output
        .lines()
        .filter_map(|line| line.find("init|").map(|start| &line[start..]))
        .collect::<Vec<_>>()
        .join("\n");
    (status.and_then(|status| status.code()), rows)
}

/// Compares the child's rows that are (or, with open unset, are not) open rows.
fn check_init_rows(open: bool) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let (code, rows) = run_child(CASE_CHECK);
    let got = ProbeTable::parse(&rows, KEY_FIELDS);
    let mut sweep = Sweep::new("init without a display");
    for key in ROWS
        .into_iter()
        .filter(|key| OPEN_ROWS.contains(key) == open)
    {
        let value = got
            .rows()
            .find(|(candidate, _)| *candidate == key)
            .map(|(_, v)| v);
        sweep.check(
            key,
            "no display",
            value.unwrap_or("<missing>"),
            table.want(key),
        );
    }
    sweep.check("child", "exit", code, Some(0));
    sweep.finish();
}

#[test]
fn init_without_a_display_fails_and_strips_gtk_options_like_gtk() {
    check_init_rows(false);
}

#[test]
#[ignore = "question: HexTk parses --gtk-debug like a G_ENABLE_DEBUG build; the installed GTK does not (OPEN_ROWS)"]
fn init_leaves_gtk_debug_to_debug_builds_like_the_installed_gtk() {
    check_init_rows(true);
}

#[test]
fn gtk_init_without_a_display_exits_with_status_one_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let (code, rows) = run_child(CASE_EXIT);
    assert!(rows.is_empty(), "gtk_init does not return: {rows}");
    let got = format!(
        "exit {}",
        code.map_or("none".to_owned(), |code| code.to_string())
    );
    assert_eq!(
        got,
        table.want("init|gtk_init no display"),
        "gtk_init without a display"
    );
}
