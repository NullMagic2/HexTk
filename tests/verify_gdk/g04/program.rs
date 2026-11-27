//! Module: hex_toolkit.tests.verify_gdk.g04.program
//! Purpose: Prove GDK program initialisation on fake servers: argument parsing, program class,
//! option entries, startup environment pre-parsing, allowed backends, gdk_init/gdk_init_check,
//! the default root window, depths and the double-click time.
//! Created: 2026-11-21
//! Architecture: Each test uses its own display manager (its own program authority) and FakeX.
//! gdk_init's failure exits the process, so that case reruns this test binary (--exact) as a
//! bounded child. GTK facts from V/probes/g04/program_probe.c (GTK 3.24.52).

use crate::fakes::{FakeSession, FakeX, NATIVE_TIMEOUT};
use hex_toolkit::MainContext;
use hex_toolkit::gdk_desktop::{GdkNativeDesktopError, GdkNativeDisplayManager};
use hex_toolkit::gdk_program::{
    GdkDebugFlag, GdkGlFlags, GdkInitialization, GdkInitializationError, GdkOptionKind, GdkProgram,
    GdkProgramError, GdkRenderingMode, GdkStartupEnvironment, GdkStartupWarning,
    add_option_entries_libgtk_only,
};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const INIT_CHILD: &str = "HEXTK_G04_INIT_CHILD";
const CHILD_TIMEOUT: Duration = Duration::from_secs(30);
const MISSING_DISPLAY: &str = ":987";

fn arguments(list: &[&str]) -> Vec<String> {
    list.iter().map(|argument| (*argument).to_owned()).collect()
}

fn wait<T>(context: &MainContext, future: impl std::future::Future<Output = T>) -> T {
    context
        .wait_future(future, NATIVE_TIMEOUT * 2)
        .expect("initialisation finishes in time")
}

#[test]
fn parse_args_takes_gdk_options_and_keeps_everything_else() {
    let fake = FakeX::plain();
    let program = GdkProgram::new(None).unwrap();
    assert_eq!(
        program.get_program_class(),
        None,
        "GTK: NULL before parsing"
    );
    let mut argv = arguments(&[
        "/usr/bin/my-prog",
        "--class",
        "Foo",
        "--name=bar",
        "--display",
        &fake.name(),
        "extra",
        "--unknown",
        "--",
        "--class",
        "Late",
    ]);
    assert_eq!(program.parse_args(&mut argv), Ok(5));
    assert_eq!(
        argv,
        arguments(&[
            "/usr/bin/my-prog",
            "extra",
            "--unknown",
            "--",
            "--class",
            "Late"
        ])
    );
    assert_eq!(program.get_program_class().as_deref(), Some("Foo"));
    assert_eq!(program.snapshot().program_name.as_deref(), Some("bar"));
    assert_eq!(program.get_display_arg_name(), Some(fake.name()));
    // A class given on the command line wins over gdk_set_program_class.
    program.set_program_class(Some("Other")).unwrap();
    assert_eq!(program.get_program_class().as_deref(), Some("Foo"));
    // Parsing again after initialisation changes nothing.
    let mut again = arguments(&["prog", "--class", "Again"]);
    assert_eq!(program.parse_args(&mut again), Ok(0));
    assert_eq!(again.len(), 3);
    assert_eq!(program.get_program_class().as_deref(), Some("Foo"));
    // argv[0] names an unnamed program (basename, trailing slash ignored); no class follows.
    let plain = GdkProgram::new(None).unwrap();
    let mut argv = arguments(&["/x/y/prog-name/"]);
    assert_eq!(plain.parse_args(&mut argv), Ok(0));
    assert_eq!(plain.snapshot().program_name.as_deref(), Some("prog-name"));
    assert_eq!(plain.get_program_class(), None);
    assert_eq!(plain.get_display_arg_name(), None);
    // A named program gets the capitalised name as its class (GTK: "My-prog").
    let named = GdkProgram::new(Some("my-prog")).unwrap();
    let mut argv = arguments(&["/x/y/other"]);
    named.parse_args(&mut argv).unwrap();
    assert_eq!(named.get_program_class().as_deref(), Some("My-prog"));
    assert_eq!(named.snapshot().program_name.as_deref(), Some("my-prog"));
    // Refusals: a missing option value, NUL bytes.
    let broken = GdkProgram::new(None).unwrap();
    let mut argv = arguments(&["prog", "--class"]);
    assert_eq!(
        broken.parse_args(&mut argv),
        Err(GdkProgramError::MissingOptionValue)
    );
    let mut argv = arguments(&["prog", "bad\0arg"]);
    assert_eq!(
        GdkProgram::new(None).unwrap().parse_args(&mut argv),
        Err(GdkProgramError::InvalidText)
    );
}

#[test]
fn program_class_is_settable_until_an_argument_sets_it() {
    let program = GdkProgram::new(Some("demo")).unwrap();
    let mut argv = arguments(&["demo"]);
    program.parse_args(&mut argv).unwrap();
    assert_eq!(program.get_program_class().as_deref(), Some("Demo"));
    program.set_program_class(Some("Mine")).unwrap();
    assert_eq!(program.get_program_class().as_deref(), Some("Mine"));
    program.set_program_class(Some("")).unwrap();
    assert_eq!(program.get_program_class().as_deref(), Some(""));
    assert_eq!(
        program.set_program_class(Some("a\0b")),
        Err(GdkProgramError::InvalidText)
    );
    assert_eq!(program.get_program_class().as_deref(), Some(""));
    program.set_program_class(None).unwrap();
    assert_eq!(program.get_program_class(), None);
    // Clones share the authority; the class is visible through any of them.
    let clone = program.clone();
    clone.set_program_class(Some("Shared")).unwrap();
    assert_eq!(program.get_program_class().as_deref(), Some("Shared"));
    assert!(clone.shares_authority_with(&program));
    assert!(
        !GdkProgram::new(Some("demo"))
            .unwrap()
            .shares_authority_with(&program)
    );
    // The class survives the program's display opening and closing.
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let manager_program = session.manager.program();
    manager_program.set_program_class(Some("Opened")).unwrap();
    session.display.close();
    assert_eq!(
        manager_program.get_program_class().as_deref(),
        Some("Opened")
    );
}

#[test]
fn option_entries_describe_and_apply_the_gdk_options() {
    let program = GdkProgram::new(Some("demo")).unwrap();
    let mut group = Vec::new();
    add_option_entries_libgtk_only(&program, &mut group);
    let names: Vec<_> = group.iter().map(|entry| entry.long_name).collect();
    assert_eq!(
        names,
        ["class", "name", "display", "gdk-debug", "gdk-no-debug"]
    );
    let kinds: Vec<_> = group.iter().map(|entry| entry.kind).collect();
    assert_eq!(
        kinds,
        [
            GdkOptionKind::ProgramClass,
            GdkOptionKind::ProgramName,
            GdkOptionKind::Display,
            GdkOptionKind::EnableDebug,
            GdkOptionKind::DisableDebug
        ]
    );
    assert_eq!(group[0].argument_name, "CLASS");
    assert_eq!(group[2].description, "X display to use");
    let main: Vec<_> = group.iter().filter(|entry| entry.in_main_group).collect();
    assert_eq!(main.len(), 1);
    assert_eq!(main[0].long_name, "display");
    // Appending keeps entries already in the group.
    add_option_entries_libgtk_only(&program, &mut group);
    assert_eq!(group.len(), 10);
    // Entries act on the shared program, also after the caller's handle is gone.
    let entries = group.clone();
    drop(group);
    let observer = program.clone();
    drop(program);
    entries[0].apply("Klass").unwrap();
    entries[1].apply("renamed").unwrap();
    entries[2].apply(":5").unwrap();
    entries[3].apply("events,misc").unwrap();
    entries[4].apply("misc").unwrap();
    let snapshot = observer.snapshot();
    assert_eq!(snapshot.program_class.as_deref(), Some("Klass"));
    assert_eq!(snapshot.program_name.as_deref(), Some("renamed"));
    assert_eq!(observer.get_display_arg_name().as_deref(), Some(":5"));
    assert_eq!(observer.debug_flags(), [GdkDebugFlag::Events]);
    assert!(observer.get_show_events());
    // A second class option is ignored, as GDK's class callback after the first.
    entries[0].apply("Second").unwrap();
    assert_eq!(observer.get_program_class().as_deref(), Some("Klass"));
    observer.set_program_class(Some("Api")).unwrap();
    assert_eq!(observer.get_program_class().as_deref(), Some("Klass"));
    assert_eq!(
        entries[3].apply("no-such-flag"),
        Err(GdkProgramError::UnsupportedDebugFlag)
    );
    assert_eq!(entries[1].apply("x\0y"), Err(GdkProgramError::InvalidText));
    assert_eq!(observer.snapshot().program_name.as_deref(), Some("renamed"));
}

#[test]
fn pre_parse_reads_the_startup_environment_once() {
    let program = GdkProgram::new(Some("demo")).unwrap();
    let environment = GdkStartupEnvironment {
        debug: Some("events:dnd".to_owned()),
        gl: Some("gles,legacy,bogus".to_owned()),
        rendering: Some("image".to_owned()),
        native_windows: true,
        trace: None,
    };
    let warnings = program.pre_parse_with_environment(&environment).unwrap();
    assert_eq!(warnings, [GdkStartupWarning::NativeWindowsIgnored]);
    let snapshot = program.snapshot();
    assert!(snapshot.initialized);
    assert_eq!(
        snapshot.debug_flags,
        [GdkDebugFlag::Events, GdkDebugFlag::DragAndDrop]
    );
    assert!(snapshot.show_events);
    assert!(snapshot.startup.gl.contains(GdkGlFlags::GLES));
    assert!(snapshot.startup.gl.contains(GdkGlFlags::LEGACY));
    assert!(!snapshot.startup.gl.contains(GdkGlFlags::DISABLE));
    assert_eq!(snapshot.startup.rendering, GdkRenderingMode::Image);
    assert_eq!(snapshot.program_class.as_deref(), Some("Demo"));
    // The GDK_NATIVE_WINDOWS warning is given once per program.
    let again = program.pre_parse_with_environment(&environment).unwrap();
    assert!(again.is_empty());
    // "all" inverts, unknown rendering modes keep the default, NUL is refused.
    let other = GdkProgram::new(None).unwrap();
    let environment = GdkStartupEnvironment {
        debug: Some("all,events".to_owned()),
        rendering: Some("bogus".to_owned()),
        ..GdkStartupEnvironment::default()
    };
    assert!(
        other
            .pre_parse_with_environment(&environment)
            .unwrap()
            .is_empty()
    );
    let flags = other.debug_flags();
    assert_eq!(flags.len(), 13, "every flag but events");
    assert!(!flags.contains(&GdkDebugFlag::Events));
    assert_eq!(
        other.snapshot().startup.rendering,
        GdkRenderingMode::Similar
    );
    let bad = GdkStartupEnvironment {
        gl: Some("dis\0able".to_owned()),
        ..GdkStartupEnvironment::default()
    };
    assert_eq!(
        GdkProgram::new(None)
            .unwrap()
            .pre_parse_with_environment(&bad),
        Err(GdkProgramError::InvalidText)
    );
    // The process environment of this run sets none of the inputs that matter here.
    let live = GdkProgram::new(None).unwrap();
    assert!(live.pre_parse_libgtk_only().is_ok());
    assert!(live.snapshot().initialized);
    assert!(!live.disable_multidevice(), "too late once initialised");
}

#[test]
fn allowed_backends_gate_display_opening() {
    let fake = FakeX::plain();
    assert!(
        std::env::var_os("GDK_BACKEND").is_none(),
        "the runner sets no backend"
    );
    let open = |allowed: &str| {
        let manager = GdkNativeDisplayManager::new();
        manager.program().set_allowed_backends(allowed).unwrap();
        let context = MainContext::new();
        let result = wait(
            &context,
            manager.open_display(&fake.name(), None, NATIVE_TIMEOUT),
        );
        if let Ok(display) = &result {
            display.close();
        }
        result.is_ok()
    };
    // As GTK's probe: wayland alone refuses, any list naming x11 or "*" opens.
    assert!(!open("wayland"));
    assert!(!open(""));
    assert!(open("x11"));
    assert!(open("wayland,x11"));
    assert!(open("*"));
    let manager = GdkNativeDisplayManager::new();
    assert_eq!(
        manager.program().set_allowed_backends("x1\01"),
        Err(GdkProgramError::InvalidText)
    );
    assert_eq!(manager.program().snapshot().allowed_backends, "*");
    // The refusal is a program error, and a later allowed list opens normally.
    manager.program().set_allowed_backends("wayland").unwrap();
    let context = MainContext::new();
    let refused = wait(
        &context,
        manager.open_display(&fake.name(), None, NATIVE_TIMEOUT),
    );
    assert!(matches!(
        refused,
        Err(GdkNativeDesktopError::Program(
            GdkProgramError::NoAllowedBackend
        ))
    ));
    manager.program().set_allowed_backends("x11").unwrap();
    let display = wait(
        &context,
        manager.open_display(&fake.name(), None, NATIVE_TIMEOUT),
    );
    assert!(display.is_ok());
}

#[test]
fn init_check_opens_the_display_argument_and_then_reuses_the_default() {
    let fake = FakeX::plain();
    let manager = GdkNativeDisplayManager::new();
    let context = MainContext::new();
    let initialization = GdkInitialization::new(&manager);
    assert!(
        GdkInitialization::new(&manager)
            .downgrade()
            .upgrade()
            .is_some()
    );
    let mut argv = arguments(&["prog", "--display", &fake.name(), "rest"]);
    let display = wait(
        &context,
        initialization.init_check(&mut argv, None, NATIVE_TIMEOUT),
    )
    .unwrap();
    assert_eq!(argv, arguments(&["prog", "rest"]));
    assert_eq!(display.identity().name(), fake.name());
    assert!(!initialization.is_initializing());
    assert!(
        manager
            .get_default_display()
            .is_some_and(|default| default.identity() == display.identity())
    );
    // gdk_init returns the default display without opening another.
    let mut argv = arguments(&["prog"]);
    let again = wait(
        &context,
        initialization.init(&mut argv, None, NATIVE_TIMEOUT),
    );
    assert_eq!(again.identity(), display.identity());
    assert_eq!(manager.list_displays().len(), 1);
    // A display that cannot be opened is an error from init_check.
    let lonely = GdkNativeDisplayManager::new();
    let mut argv = arguments(&["prog", "--display", MISSING_DISPLAY]);
    let failed = wait(
        &context,
        GdkInitialization::new(&lonely).init_check(&mut argv, None, NATIVE_TIMEOUT),
    );
    assert!(matches!(failed, Err(GdkInitializationError::Native(_))));
    assert!(lonely.get_default_display().is_none());
    // Closing the default display lets init_check open a new one.
    display.close();
    let mut argv = arguments(&["prog", "--display", &fake.name()]);
    let reopened = wait(
        &context,
        initialization.init_check(&mut argv, None, NATIVE_TIMEOUT),
    )
    .unwrap();
    assert_ne!(reopened.identity(), display.identity());
}

#[test]
fn gdk_init_exits_with_status_one_when_no_display_opens() {
    if std::env::var_os(INIT_CHILD).is_some() {
        let manager = GdkNativeDisplayManager::new();
        let context = MainContext::new();
        let mut argv = arguments(&["prog", "--display", MISSING_DISPLAY]);
        let initialization = GdkInitialization::new(&manager);
        let _ = context.wait_future(
            initialization.init(&mut argv, None, NATIVE_TIMEOUT),
            NATIVE_TIMEOUT * 2,
        );
        panic!("gdk_init returned although no display opened");
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "gdk_g04_program::gdk_init_exits_with_status_one_when_no_display_opens",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(INIT_CHILD, "1")
        .env_remove("DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + CHILD_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the gdk_init child overran");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
    assert_eq!(status.code(), Some(1), "GTK: exit(1); stderr: {stderr}");
    assert!(
        stderr.contains(&format!("cannot open display: {MISSING_DISPLAY}")),
        "{stderr}"
    );
}

#[test]
fn the_default_root_window_depths_and_click_time_follow_the_default_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let manager = &session.manager;
    let root = manager.get_default_root_window().unwrap();
    assert_eq!(root, session.display.get_default_screen().get_root_window());
    let depths = manager.query_depths().unwrap();
    assert_eq!(depths.first(), Some(&32), "GDK prefers 32 bits");
    assert!(depths.contains(&24));
    let mut sorted = depths.clone();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(depths, sorted, "GDK's preference order is descending here");
    let visuals = session.display.get_default_screen().list_visuals().to_vec();
    for depth in &depths {
        assert!(visuals.iter().any(|visual| visual.get_depth() == *depth));
    }
    manager.set_double_click_time(123).unwrap();
    assert_eq!(
        session.display.identity().double_click_policy().time_ms,
        123
    );
    manager.set_double_click_time(0).unwrap();
    assert_eq!(session.display.identity().double_click_policy().time_ms, 0);
    manager.set_double_click_time(u32::MAX).unwrap();
    assert_eq!(
        session.display.identity().double_click_policy().time_ms,
        u32::MAX
    );
    // A second display stays secondary until made the default; the functions follow the default.
    let second_fake = FakeX::start(crate::fakes::FakeXOptions::screen(320, 200, 16));
    let second = session.open_more(&second_fake.name());
    assert_eq!(manager.get_default_root_window().unwrap(), root);
    manager.set_default_display(Some(&second)).unwrap();
    assert_eq!(
        manager
            .get_default_display()
            .map(|display| display.identity()),
        Some(second.identity())
    );
    assert!(
        !manager.query_depths().unwrap().contains(&24),
        "a depth-16 screen"
    );
    let other_root = manager.get_default_root_window().unwrap();
    assert_eq!(other_root, second.get_default_screen().get_root_window());
    manager.set_double_click_time(456).unwrap();
    assert_eq!(second.identity().double_click_policy().time_ms, 456);
    assert_eq!(
        session.display.identity().double_click_policy().time_ms,
        u32::MAX
    );
    // Without any display they refuse.
    second.close();
    session.display.close();
    assert!(manager.get_default_root_window().is_err());
    assert!(manager.query_depths().is_err());
    assert!(manager.set_double_click_time(1).is_err());
    let empty = GdkNativeDisplayManager::new();
    assert!(empty.get_default_root_window().is_err());
    assert!(empty.query_depths().is_err());
    assert!(empty.set_double_click_time(1).is_err());
}

#[test]
fn init_check_continues_after_an_argument_error_with_the_options_already_applied() {
    let fake = FakeX::plain();
    let manager = GdkNativeDisplayManager::new();
    let context = MainContext::new();
    let program = manager.program();
    // The display comes from the option table; the command line then breaks at the end.
    let mut group = Vec::new();
    add_option_entries_libgtk_only(&program, &mut group);
    group[2].apply(&fake.name()).unwrap();
    let mut argv = arguments(&["prog", "--class", "Early", "--name"]);
    let initialization = GdkInitialization::new(&manager);
    let display = wait(
        &context,
        initialization.init_check(&mut argv, None, NATIVE_TIMEOUT),
    )
    .unwrap();
    assert_eq!(display.identity().name(), fake.name());
    // GOption ran the class callback before failing; nothing was removed from argv.
    assert_eq!(program.get_program_class().as_deref(), Some("Early"));
    assert_eq!(argv.len(), 4);
    assert!(program.snapshot().initialized);
    // A second initialisation while one runs is refused; afterwards it is allowed again.
    assert!(!initialization.is_initializing());
    let mut argv = arguments(&["prog"]);
    let again = wait(
        &context,
        initialization.init_check(&mut argv, None, NATIVE_TIMEOUT),
    )
    .unwrap();
    assert_eq!(again.identity(), display.identity());
    // Dropping every handle of the initialisation authority lets a new one be made.
    let weak = initialization.downgrade();
    drop(initialization);
    assert!(weak.upgrade().is_none());
    let fresh = GdkInitialization::new(&manager);
    assert!(fresh.display_manager().get_default_display().is_some());
    assert!(fresh.program().shares_authority_with(&program));
}
