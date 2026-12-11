//! Module: hex_toolkit.tests.verify_wayland_color
//! Purpose: Independently qualify declared working space, output epochs and graceful absence.
//! Created: 2026-12-11
//! Architecture: A private protocol peer inspects declarations and FD pixels for two distinct
//! output identities; no host display, LUT, output profile or compositor settings are mutated.
use hex_toolkit::wayland::{Client, Configure, Event, color::Encoding};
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
}
impl Fixture {
    fn new(mode: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "hextk-color-{}-{}",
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
                "/tests/wayland_color_fixture.py"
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
        Self { root, child }
    }
    fn client(&self) -> Client {
        Client::from_stream(
            UnixStream::connect(self.root.join("wayland-test")).unwrap(),
            self.root.clone(),
            Duration::from_secs(2),
        )
        .unwrap()
    }
    fn configure(&self, c: &mut Client, output: u32) -> Configure {
        c.create_background(output).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            for e in c.poll().unwrap() {
                if let Event::Configure(t) = e {
                    if t.output == output && c.is_current(&t) {
                        return t;
                    }
                }
            }
            assert!(Instant::now() < until);
        }
    }
    fn settle(&self, c: &mut Client) {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            c.poll().unwrap();
            let s = c.color_status();
            if s.capabilities_complete
                && !s.pending
                && s.outputs
                    .iter()
                    .all(|o| o.identity.is_some() || o.error.is_some())
            {
                return;
            }
            assert!(Instant::now() < until, "{s:?}");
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
fn declared_srgb_is_shared_by_distinct_output_profiles_and_output_epochs_fence_commits() {
    let f = Fixture::new("normal");
    let mut c = f.client();
    f.settle(&mut c);
    let status = c.color_status();
    assert!(status.unified_available());
    assert_eq!(status.encoding, Encoding::ExplicitSrgb);
    assert_eq!(status.outputs.len(), 2);
    assert_ne!(status.outputs[0].identity, status.outputs[1].identity);
    let first = f.configure(&mut c, 20);
    let second = f.configure(&mut c, 21);
    for t in [&first, &second] {
        let receipt = c.color_receipt(t).unwrap();
        c.present_color(
            t,
            &receipt,
            &vec![0x80234668; t.geometry.pixels.iter().map(|n| *n as usize).product()],
        )
        .unwrap();
    }
    let old = c.color_receipt(&first).unwrap();
    let temp = f.root.join("command.tmp");
    std::fs::write(&temp, r#"{"op":"color","output":20}"#).unwrap();
    std::fs::rename(temp, f.root.join("command.json")).unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    while c.color_receipt(&first).unwrap() == old {
        c.poll().unwrap();
        assert!(Instant::now() < until);
    }
    assert!(c.present_color(&first, &old, &[]).is_err());
    assert!(c.is_current(&first));
    f.settle(&mut c);
    let current = c.color_receipt(&first).unwrap();
    c.present_color(&first, &current, &vec![0x80234668; 640 * 320])
        .unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        c.poll().unwrap();
        let trace = f.trace();
        let commits: Vec<_> = trace
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["commit"] == true)
            .collect();
        if commits.len() >= 3 {
            assert!(
                commits
                    .iter()
                    .all(|v| v["prefix"].as_str().unwrap().starts_with("68462380"))
            );
            break;
        }
        assert!(Instant::now() < until);
    }
    c.retire_surface(first.surface).unwrap();
    assert!(c.color_receipt(&first).is_err());
    c.shutdown();
    assert!(!c.color_status().active);
    assert!(!c.color_status().unified_available());
}
#[test]
fn optional_absence_rejection_and_incomplete_admission_are_recoverable_and_unqualified() {
    for mode in ["absent", "unsupported", "rejected", "output-failed"] {
        let f = Fixture::new(mode);
        let mut c = f.client();
        f.settle(&mut c);
        let status = c.color_status();
        assert!(!status.unified_available(), "{mode}: {status:?}");
        let t = f.configure(&mut c, 20);
        let receipt = c.color_receipt(&t).unwrap();
        c.present_color(&t, &receipt, &vec![0xff123456; 640 * 320])
            .unwrap();
        if mode == "unsupported" {
            assert!(
                !f.trace()
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["interface"] == "wp_image_description_creator_params_v1")
            );
        }
        if mode == "absent" {
            assert!(!status.protocol);
            assert_eq!(status.encoding, Encoding::CompositorDefault);
        } else if mode != "output-failed" {
            assert!(status.error.is_some());
        }
    }
}

#[test]
fn color_receipts_cannot_authorize_matching_object_numbers_on_another_connection() {
    let first = Fixture::new("absent");
    let mut one = first.client();
    let ticket_one = first.configure(&mut one, 20);
    let receipt_one = one.color_receipt(&ticket_one).unwrap();
    let second = Fixture::new("absent");
    let mut two = second.client();
    let ticket_two = second.configure(&mut two, 20);
    assert_eq!(ticket_one.surface, ticket_two.surface);
    assert_eq!(ticket_one.generation, ticket_two.generation);
    assert!(two.present_color(&ticket_two, &receipt_one, &[]).is_err());
}
