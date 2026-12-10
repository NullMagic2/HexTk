//! Module: hex_toolkit.tests.verify_wayland
//! Purpose: Qualify native Wayland admission, configured FD buffers and generation retirement.
//! Created: 2026-12-10
//! Architecture: Independent Python socket observations and geometry goldens use private roots;
//! no compositor library, live Wayland session or DISPLAY is used by these tests.
use hex_toolkit::wayland::{Client, Configure, Event, Geometry};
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
            "hextk-wayland-{}-{}",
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
                "/tests/wayland_fixture.py"
            ))
            .arg(&root)
            .arg(mode)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut ready = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready.trim(), "ready");
        Self { root, child }
    }
    fn client(&self) -> std::io::Result<Client> {
        Client::from_stream(
            UnixStream::connect(self.root.join("wayland-test")).unwrap(),
            self.root.clone(),
            Duration::from_secs(2),
        )
    }
    fn command(&self, value: serde_json::Value) {
        let temp = self.root.join("command.tmp");
        std::fs::write(&temp, value.to_string()).unwrap();
        std::fs::rename(temp, self.root.join("command.json")).unwrap();
    }
    fn configured(&self, c: &mut Client) -> Configure {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let mut latest = None;
            for e in c.poll().unwrap() {
                if let Event::Configure(ticket) = e {
                    latest = Some(ticket);
                }
            }
            if let Some(t) = latest {
                if c.is_current(&t) {
                    return t;
                }
            }
            assert!(Instant::now() < until, "configure did not arrive");
        }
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
fn wayland_geometry_scales_rounds_and_transforms_without_x11_coordinates() {
    for scale in [120, 150, 180, 210, 240] {
        for transform in 0..8 {
            let g = Geometry::new([8, 4], scale, transform, true).unwrap();
            let w = 8 * scale / 120;
            let h = 4 * scale / 120;
            assert_eq!(g.pixels, if transform % 2 == 1 { [h, w] } else { [w, h] });
            let mut points = std::collections::BTreeSet::new();
            for y in 0..h {
                for x in 0..w {
                    let p = g.buffer_point(x, y).unwrap();
                    assert!(p[0] < g.pixels[0] && p[1] < g.pixels[1]);
                    assert!(points.insert(p));
                }
            }
        }
    }
    assert_eq!(
        Geometry::new([101, 51], 150, 0, true).unwrap().pixels,
        [126, 64]
    );
    for args in [
        ([0, 1], 120, 0, true),
        ([1, 1], 0, 0, true),
        ([1, 1], 150, 0, false),
        ([1, 1], 120, 8, true),
        ([16384, 16384], 240, 0, true),
    ] {
        assert!(Geometry::new(args.0, args.1, args.2, args.3).is_err());
    }
}
#[test]
fn native_wayland_missing_required_protocol_is_refused_before_any_surface() {
    let f = Fixture::new("missing-layer");
    assert!(
        f.client()
            .err()
            .unwrap()
            .to_string()
            .contains("zwlr_layer_shell")
    );
    let v = std::fs::read_to_string(f.root.join("trace.json")).unwrap();
    assert!(!v.contains("zwlr_layer_surface"));
}
#[test]
fn native_wayland_configure_ack_fd_pixels_scales_and_stale_receipts_are_real() {
    let f = Fixture::new("normal");
    let mut c = f.client().unwrap();
    assert!(c.fractional_supported());
    assert_eq!(c.outputs()[0].logical_position, Some([-200, 0]));
    let surface = c.create_background(20).unwrap();
    let mut t = f.configured(&mut c);
    assert_eq!(surface, t.surface);
    for scale in [120, 150, 180, 210, 240] {
        if scale != 120 {
            f.command(serde_json::json!({"op":"scale","scale":scale}));
            let old = t;
            t = f.configured(&mut c);
            assert!(!c.is_current(&old));
            assert!(c.present(&old, &[]).is_err());
        }
        assert_eq!(t.geometry.scale_120, scale);
        let pixels =
            vec![0xff123456; t.geometry.pixels[0] as usize * t.geometry.pixels[1] as usize];
        c.present(&t, &pixels).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            c.poll().unwrap();
            let trace = std::fs::read_to_string(f.root.join("trace.json")).unwrap();
            let data: serde_json::Value = serde_json::from_str(&trace).unwrap();
            if data
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["commit"] == true && v["width"] == t.geometry.pixels[0])
            {
                assert!(trace.contains("563412ff"));
                break;
            }
            assert!(Instant::now() < until);
        }
    }
    f.command(serde_json::json!({"op":"configure","width":400,"height":200}));
    let old = t;
    t = f.configured(&mut c);
    assert!(!c.is_current(&old));
    assert_eq!(t.geometry.logical, [400, 200]);
    c.retire_surface(surface).unwrap();
    assert!(!c.is_current(&t));
    assert!(c.present(&t, &[]).is_err());
    c.shutdown();
    c.shutdown();
}
#[test]
fn native_wayland_integer_fallback_never_claims_fractional_negotiation() {
    let f = Fixture::new("integer");
    let mut c = f.client().unwrap();
    assert!(!c.fractional_supported());
    c.create_background(20).unwrap();
    let t = f.configured(&mut c);
    assert!(!t.geometry.fractional);
    assert_eq!(t.geometry.scale_120, 120);
    c.present(&t, &vec![0xff112233; 640 * 320]).unwrap();
}
#[test]
fn native_wayland_output_removal_closure_and_disconnect_retire_previous_buffers() {
    let f = Fixture::new("normal");
    let mut c = f.client().unwrap();
    c.create_background(20).unwrap();
    let t = f.configured(&mut c);
    f.command(serde_json::json!({"op":"remove"}));
    let until = Instant::now() + Duration::from_secs(2);
    while !c.outputs().is_empty() {
        c.poll().unwrap();
        assert!(Instant::now() < until);
    }
    assert!(!c.is_current(&t));
    assert!(c.present(&t, &[]).is_err());
    f.command(serde_json::json!({"op":"add"}));
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        c.poll().unwrap();
        if c.outputs().iter().any(|o| o.global == 21 && o.complete) {
            break;
        }
        assert!(Instant::now() < until);
    }
    c.create_background(21).unwrap();
    let t = f.configured(&mut c);
    f.command(serde_json::json!({"op":"close"}));
    let until = Instant::now() + Duration::from_secs(2);
    while c.is_current(&t) {
        c.poll().unwrap();
        assert!(Instant::now() < until);
    }
    f.command(serde_json::json!({"op":"disconnect"}));
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if c.poll().is_err() {
            break;
        }
        assert!(Instant::now() < until);
    }
    assert!(!c.is_current(&t));
}
#[test]
fn native_wayland_malformed_framing_is_a_recoverable_error() {
    let f = Fixture::new("normal");
    let mut c = f.client().unwrap();
    f.command(serde_json::json!({"op":"malformed"}));
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if let Err(error) = c.poll() {
            assert!(
                error.to_string().contains("frame") || error.to_string().contains("disconnected")
            );
            break;
        }
        assert!(Instant::now() < until);
    }
}

#[test]
#[ignore = "requires an explicitly provisioned private headless Sway compositor"]
fn native_wayland_private_compositor_accepts_background_pixels_and_fractional_reconfiguration() {
    assert_eq!(std::env::var("HEXTK_WAYLAND_PRIVATE").as_deref(), Ok("1"));
    assert!(std::env::var_os("DISPLAY").is_none());
    let mut client = Client::connect_environment(Duration::from_secs(2)).unwrap();
    assert!(client.fractional_supported());
    let outputs = client.outputs();
    assert_eq!(outputs.len(), 2);
    for output in &outputs {
        client.create_background(output.global).unwrap();
    }
    let mut tickets = std::collections::BTreeMap::new();
    let until = Instant::now() + Duration::from_secs(5);
    while tickets.len() != 2 {
        for event in client.poll().unwrap() {
            if let Event::Configure(t) = event {
                tickets.insert(t.output, t);
            }
        }
        assert!(Instant::now() < until);
    }
    let mut changed = std::collections::BTreeSet::new();
    for ticket in tickets.values() {
        if client.is_current(ticket) {
            let pixels = vec![
                0xff3a8c52;
                ticket.geometry.pixels[0] as usize
                    * ticket.geometry.pixels[1] as usize
            ];
            client.present(ticket, &pixels).unwrap();
            changed.insert(ticket.geometry.scale_120);
        }
    }
    assert!(changed.contains(&120) && changed.contains(&180));
    let swaymsg = std::env::var("HEXTK_SWAYMSG").unwrap();
    let output_id = outputs
        .iter()
        .find(|o| o.name == "HEADLESS-1")
        .unwrap()
        .global;
    let mut serial = 0;
    for (scale, transform) in [
        ("1.25", "normal"),
        ("1.5", "90"),
        ("1.75", "180"),
        ("2", "270"),
        ("1.25", "flipped-90"),
    ] {
        let old = tickets.values().cloned().collect::<Vec<_>>();
        let status = Command::new(&swaymsg)
            .args([
                "output",
                "HEADLESS-1",
                "scale",
                scale,
                "transform",
                transform,
            ])
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        let until = Instant::now() + Duration::from_secs(5);
        let desired = (scale.parse::<f64>().unwrap() * 120.0).round() as u32;
        loop {
            for event in client.poll().unwrap() {
                if let Event::Configure(t) = event {
                    tickets.insert(t.output, t);
                }
            }
            let candidate = tickets
                .values()
                .find(|t| {
                    t.output == output_id
                        && t.geometry.scale_120 == desired
                        && t.generation > serial
                        && client.is_current(t)
                })
                .cloned();
            if let Some(t) = candidate {
                serial = t.generation;
                let g = &t.geometry;
                let [w, h] = if g.transform % 2 == 1 {
                    [g.pixels[1], g.pixels[0]]
                } else {
                    g.pixels
                };
                let mut pixels = vec![0; g.pixels[0] as usize * g.pixels[1] as usize];
                for y in 0..h {
                    for x in 0..w {
                        let point = g.buffer_point(x, y).unwrap();
                        pixels[point[1] as usize * g.pixels[0] as usize + point[0] as usize] =
                            if x < w / 2 { 0xffff0000 } else { 0xff00ff00 };
                    }
                }
                client.present(&t, &pixels).unwrap();
                let screenshot = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap())
                    .join("verify-output.png");
                let captured = Command::new(std::env::var("HEXTK_GRIM").unwrap())
                    .args(["-o", "HEADLESS-1", "-s", "1"])
                    .arg(&screenshot)
                    .output()
                    .unwrap();
                assert!(
                    captured.status.success(),
                    "{}",
                    String::from_utf8_lossy(&captured.stderr)
                );
                let png = hex_toolkit::png::decode_png_rgba(
                    &std::fs::read(&screenshot).unwrap(),
                    hex_toolkit::png::PngDecodeOptions::pixbuf(),
                )
                .unwrap();
                let dimensions = png.dimensions();
                let y = dimensions.height() / 2;
                let left = png.pixels()[(y * dimensions.width() + dimensions.width() / 4) as usize];
                let right =
                    png.pixels()[(y * dimensions.width() + dimensions.width() * 3 / 4) as usize];
                assert_eq!(
                    [left.red, left.green, left.blue],
                    [255, 0, 0],
                    "left at {scale}/{transform}"
                );
                assert_eq!(
                    [right.red, right.green, right.blue],
                    [0, 255, 0],
                    "right at {scale}/{transform}"
                );
                break;
            }
            assert!(
                Instant::now() < until,
                "Compositor scale not observed: {desired}"
            );
        }
        assert!(old.iter().any(|t| !client.is_current(t)));
    }
    client.shutdown();
}
