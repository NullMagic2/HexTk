//! Module: hex_toolkit.tests.verify_wayland_desktop
//! Purpose: Independently qualify optional compositor inventory and lifecycle request fences.
//! Created: 2026-12-11
//! Architecture: Disposable Python peers drive pending/done batches, policy loss and manager
//! replacement. Observations never change merely because a client sends an action request.
use hex_toolkit::wayland::{
    Client,
    desktop_protocols::{ToplevelAction, WorkspaceAction},
};
use std::{
    io::{BufRead, BufReader},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Fixture {
    root: PathBuf,
    child: Child,
    sequence: usize,
}
impl Fixture {
    fn new(mode: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "hextk-desktop-protocol-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = Command::new("/usr/bin/python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/wayland_desktop_fixture.py"
            ))
            .arg(&root)
            .arg(mode)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready.trim(), "ready");
        Self {
            root,
            child,
            sequence: 0,
        }
    }
    fn client(&self) -> Client {
        Client::from_stream(
            UnixStream::connect(self.root.join("wayland-test")).unwrap(),
            self.root.clone(),
            Duration::from_secs(2),
        )
        .unwrap()
    }
    fn action(&mut self, op: &str) {
        self.sequence += 1;
        let tmp = self.root.join("command.tmp");
        let value = serde_json::json!({"op":op,"sequence":self.sequence}).to_string();
        std::fs::write(&tmp, &value).unwrap();
        std::fs::rename(tmp, self.root.join("command.json")).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while std::fs::read_to_string(self.root.join("command.ack"))
            .ok()
            .as_deref()
            != Some(&value)
        {
            assert!(
                Instant::now() < until,
                "fixture command was not acknowledged"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn wait(&self, c: &mut Client, condition: impl Fn(&Client) -> bool) {
        let until = Instant::now() + Duration::from_secs(2);
        while !condition(c) {
            c.poll().unwrap();
            assert!(Instant::now() < until, "protocol condition did not arrive");
        }
    }
    fn barrier(&self, c: &mut Client) {
        for _ in 0..3 {
            c.poll().unwrap();
        }
    }
    fn trace(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.root.join("trace.json")).unwrap()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
#[test]
fn done_batches_are_atomic_and_requests_do_not_invent_observed_success() {
    let mut f = Fixture::new("normal");
    let mut c = f.client();
    assert!(c.toplevels_supported());
    assert!(c.workspaces_supported());
    assert!(c.toplevels().is_empty());
    assert!(c.workspaces().is_empty());
    f.action("done");
    f.wait(&mut c, |c| {
        c.toplevels().len() == 1 && c.workspaces().len() == 1
    });
    let top = c.toplevels()[0].clone();
    let workspace = c.workspaces()[0].clone();
    let group = c.workspace_groups()[0].clone();
    c.request_toplevel(&top.receipt, ToplevelAction::Minimize, None)
        .unwrap();
    c.request_toplevel(&top.receipt, ToplevelAction::Activate, None)
        .unwrap_err();
    c.request_workspace(&workspace.receipt, WorkspaceAction::Activate)
        .unwrap();
    c.create_workspace(&group.receipt, "Second").unwrap();
    c.assign_workspace(&workspace.receipt, &group.receipt)
        .unwrap();
    f.barrier(&mut c);
    assert_eq!(c.toplevels()[0], top);
    assert_eq!(c.workspaces()[0], workspace);
    f.action("updated");
    f.barrier(&mut c);
    assert_eq!(c.toplevels()[0].title, "Native window");
    assert_eq!(c.workspaces()[0].name, "First");
    f.action("done");
    f.wait(&mut c, |c| {
        c.toplevels()[0].title == "Updated title" && c.workspaces()[0].name == "Updated workspace"
    });
    f.action("deny");
    f.barrier(&mut c);
    assert!(
        c.request_workspace(&workspace.receipt, WorkspaceAction::Activate)
            .is_err()
    );
    let trace = f.trace();
    assert!(
        trace
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["interface"] == "ext_workspace_manager_v1" && r["opcode"] == 0)
    );
}
#[test]
fn closed_server_ids_can_be_reused_without_reviving_old_receipts() {
    let mut f = Fixture::new("normal");
    let mut c = f.client();
    f.action("done");
    f.wait(&mut c, |c| {
        c.toplevels().len() == 1 && c.workspaces().len() == 1
    });
    let old = c.toplevels()[0].receipt.clone();
    let workspace = c.workspaces()[0].receipt.clone();
    f.action("close-top");
    f.wait(&mut c, |c| c.toplevels().is_empty());
    assert!(!c.toplevel_current(&old));
    assert!(
        c.request_toplevel(&old, ToplevelAction::Close, None)
            .is_err()
    );
    f.action("reuse-top");
    f.wait(&mut c, |c| c.toplevels().len() == 1);
    let new = c.toplevels()[0].receipt.clone();
    assert_eq!(old.identity(), new.identity());
    assert_ne!(old, new);
    assert!(!c.toplevel_current(&old));
    f.action("remove-workspace");
    f.wait(&mut c, |c| c.workspaces().is_empty());
    assert!(!c.workspace_current(&workspace));
}
#[test]
fn replacement_managers_survive_late_finished_events_and_retire_owned_proxies() {
    let mut f = Fixture::new("normal");
    let mut c = f.client();
    f.action("done");
    f.wait(&mut c, |c| {
        c.toplevels().len() == 1 && c.workspaces().len() == 1
    });
    let top = c.toplevels()[0].receipt.clone();
    let workspace = c.workspaces()[0].receipt.clone();
    f.action("replace-managers");
    f.wait(&mut c, |c| c.globals().iter().any(|g| g.name == 33));
    f.barrier(&mut c);
    assert!(c.toplevels_supported());
    assert!(c.workspaces_supported());
    assert!(!c.toplevel_current(&top));
    assert!(!c.workspace_current(&workspace));
    f.action("late-finished");
    f.barrier(&mut c);
    assert!(c.toplevels_supported());
    assert!(c.workspaces_supported());
    let trace = f.trace();
    for (interface, opcode) in [
        ("zwlr_foreign_toplevel_handle_v1", 7),
        ("ext_workspace_handle_v1", 0),
        ("ext_workspace_group_handle_v1", 1),
    ] {
        assert!(
            trace
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["interface"] == interface && v["opcode"] == opcode),
            "missing {interface} destruction"
        );
    }
}
#[test]
fn omitted_protocols_and_cross_connection_handles_remain_unavailable() {
    let absent = Fixture::new("absent");
    let c = absent.client();
    assert!(!c.toplevels_supported());
    assert!(!c.workspaces_supported());
    let mut first = Fixture::new("normal");
    let mut one = first.client();
    first.action("done");
    first.wait(&mut one, |c| {
        c.toplevels().len() == 1 && c.workspaces().len() == 1
    });
    let mut second = Fixture::new("normal");
    let mut two = second.client();
    second.action("done");
    second.wait(&mut two, |c| {
        c.toplevels().len() == 1 && c.workspaces().len() == 1
    });
    let top = one.toplevels()[0].receipt.clone();
    let workspace = one.workspaces()[0].receipt.clone();
    assert!(!two.toplevel_current(&top));
    assert!(!two.workspace_current(&workspace));
    assert!(
        two.request_workspace(&workspace, WorkspaceAction::Activate)
            .is_err()
    );
    two.shutdown();
    assert!(!two.workspaces_supported());
    assert!(!two.toplevels_supported());
}

#[test]
fn compositor_handles_cannot_use_the_clients_future_object_id_namespace() {
    let fixture = Fixture::new("client-id");
    let result = Client::from_stream(
        UnixStream::connect(fixture.root.join("wayland-test")).unwrap(),
        fixture.root.clone(),
        Duration::from_secs(2),
    );
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("handle identity")
    );
}
