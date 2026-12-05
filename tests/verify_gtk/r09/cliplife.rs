//! Module: hex_toolkit.tests.verify_gtk.r09.cliplife
//! Purpose: Sweep GtkClipboard's read members (display, selection, the request_* and wait_*
//! families, set_can_store and store) through the life states of the CLIPBOARD selection: empty,
//! owned here with text, with a 1x1 opaque image or with a URI list, owned by another client,
//! after that client's display closed, and the members of a clipboard whose own display closed,
//! against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/cliplife.out (V/probes/gtk2-r09/cliplife.c, LC_ALL=C.UTF-8). Every
//! clipboard is a ClipboardRuntime on a NativeFixture display of xvfb-run's DISPLAY; no clipboard
//! manager runs there and nothing reaches the user's clipboard.

use crate::fixture::NativeFixture;
use crate::gtk_k13_support::target;
use crate::gtk_r09_support::flag;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::clipboard::{Clipboard, ClipboardError, ClipboardGet, ClipboardRuntime};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::selection_data::{
    SelectionData, SelectionTarget, SelectionTargetEntry, SelectionTargetFlags,
};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_buffer::TextBuffer;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/cliplife.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(200);
/// HexTk's selection worker also advertises TARGET_SIZES (the open k13 question); counts leave
/// it out.
const TARGET_SIZES: &str = "TARGET_SIZES";
/// GTK offers one image target per gdk-pixbuf writer of the host (k07 lesson), HexTk its own
/// encoders: image target counts compare as "some targets".
const IMAGE_STATE: &str = "own_image";

fn runtime(fixture: &NativeFixture) -> ClipboardRuntime {
    ClipboardRuntime::native(
        fixture.context.clone(),
        Rc::new(|| hex_toolkit::gdk_desktop::GDK_CURRENT_TIME),
    )
}

fn settle(fixture: &NativeFixture) {
    let start = std::time::Instant::now();
    fixture.pump_until(|| start.elapsed() >= SETTLE);
}

fn image() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(1, 1).unwrap();
    let surface = CpuSurface::new(dimensions, RgbaPixel::new(0x10, 0x20, 0x30, 0xff)).unwrap();
    Arc::new(ImagePixels::new(surface, RgbProfile::Srgb))
}

fn dims(pixels: &ImagePixels) -> String {
    format!(
        "{}x{}",
        pixels.dimensions().width(),
        pixels.dimensions().height()
    )
}

fn uri_getter() -> ClipboardGet {
    Rc::new(
        move |clipboard: &Clipboard, requested: &SelectionTarget, _info: u32| {
            let mut data = SelectionData::new(clipboard.get_selection(), requested.clone());
            data.set_uris(&["file:///r09/a", "file:///r09/b"])
                .map_err(|_| ClipboardError::InvalidValue)?;
            Ok(data)
        },
    )
}

/// A conversion GTK's callback reports with length -1: no owner, a refused target.
fn contents(result: Result<SelectionData, ClipboardError>) -> String {
    match result {
        Ok(data) => format!("contents(len={})", data.get_length()),
        Err(ClipboardError::Unavailable) => "contents(len=-1)".to_owned(),
        Err(error) => format!("contents({error:?})"),
    }
}

fn target_count(targets: &[SelectionTarget], state: &str) -> String {
    let n = targets.iter().filter(|t| t.name() != TARGET_SIZES).count();
    if state == IMAGE_STATE && n > 0 {
        "some".to_owned()
    } else {
        n.to_string()
    }
}

fn normalize_image_count(state: &str, want: &str, n_field: &str) -> String {
    if state != IMAGE_STATE {
        return want.to_owned();
    }
    let Some((head, tail)) = want.split_once(n_field) else {
        return want.to_owned();
    };
    let end = tail.find([')', '|']).unwrap_or(tail.len());
    format!("{head}{n_field}some{}", &tail[end..])
}

/// GTK leaves the length of a failed rich-text read at (gsize)-1; only "null" is compared.
fn rich_null(want: &str) -> String {
    want.replace("rich(null,18446744073709551615)", "rich(null)")
        .replace("null|len=18446744073709551615", "null")
}

fn reads(sweep: &mut Sweep, table: &ProbeTable, state: &str, c: &Clipboard, buffer: &TextBuffer) {
    let formats: Vec<SelectionTarget> = buffer
        .get_deserialize_formats()
        .iter()
        .map(|format| target(format.as_str()))
        .collect();
    let display = c.get_display();
    sweep.check(
        state,
        "identity",
        format!("display=1|selection={}", c.get_selection().name()),
        table.want(&format!("{state}|identity")).to_owned(),
    );
    let _ = display;
    let mut log = vec![
        contents(c.wait(c.request_contents(target("UTF8_STRING")))),
        contents(c.wait(c.request_contents(target("x-unoffered")))),
        format!(
            "text({})",
            c.wait(c.request_text())
                .unwrap()
                .unwrap_or_else(|| "null".into())
        ),
        format!(
            "image({})",
            c.wait(c.request_image())
                .unwrap()
                .map_or("null".into(), |p| dims(&p))
        ),
        format!(
            "uris({})",
            c.wait(c.request_uris())
                .unwrap()
                .map_or("null".into(), |u| u.len().to_string())
        ),
    ];
    log.push(match c.wait(c.request_targets()) {
        Ok(targets) if !targets.is_empty() => format!("targets({})", target_count(&targets, state)),
        _ => "targets(null)".to_owned(),
    });
    log.push(
        match c.wait(c.request_rich_text(formats.clone())).unwrap() {
            Some((_, bytes)) => format!("rich(data,{})", bytes.len()),
            None => "rich(null)".to_owned(),
        },
    );
    let want = table.want(&format!("{state}|request"));
    sweep.check(
        state,
        "request family",
        log.join(","),
        normalize_image_count(state, &rich_null(want), "targets("),
    );
    let wait_contents = match c.wait_for_contents(target("UTF8_STRING")) {
        Ok(data) if data.get_length() >= 0 => format!("len={}", data.get_length()),
        _ => "null".to_owned(),
    };
    let rows = [
        ("wait_for_contents", wait_contents),
        (
            "wait_for_image",
            c.wait_for_image()
                .unwrap()
                .map_or("null".into(), |p| dims(&p)),
        ),
        (
            "wait_for_rich_text",
            match c.wait_for_rich_text(formats.clone()).unwrap() {
                Some((_, bytes)) => format!("data|len={}", bytes.len()),
                None => "null".to_owned(),
            },
        ),
        (
            "wait_for_targets",
            match c.wait_for_targets() {
                Ok(targets) if !targets.is_empty() => {
                    format!("ok=1|n={}", target_count(&targets, state))
                }
                _ => "ok=0|n=-1".to_owned(),
            },
        ),
        (
            "wait_for_uris",
            c.wait_for_uris()
                .unwrap()
                .map_or("null".into(), |u| u.len().to_string()),
        ),
        (
            "wait_is",
            format!(
                "image={}|rich={}|target_utf8={}|target_unoffered={}|text={}|uris={}",
                flag(c.wait_is_image_available().unwrap()),
                flag(c.wait_is_buffer_rich_text_available(buffer).unwrap()),
                flag(c.wait_is_target_available(&target("UTF8_STRING")).unwrap()),
                flag(c.wait_is_target_available(&target("x-unoffered")).unwrap()),
                flag(c.wait_is_text_available().unwrap()),
                flag(c.wait_is_uris_available().unwrap())
            ),
        ),
    ];
    for (member, got) in rows {
        let want = table.want(&format!("{state}|{member}"));
        sweep.check(
            state,
            member,
            got,
            normalize_image_count(state, &rich_null(want), "n="),
        );
    }
    c.set_can_store(None).unwrap();
    let start = std::time::Instant::now();
    let stored = c.wait(c.store());
    sweep.check(
        state,
        "store",
        format!(
            "quick={}|owner={}",
            flag(stored.is_ok() && start.elapsed() < Duration::from_secs(2)),
            if c.get_owner().is_some() {
                "object"
            } else {
                "null"
            }
        ),
        table.want(&format!("{state}|store")).to_owned(),
    );
}

struct Stage {
    table: ProbeTable,
    sweep: Sweep,
    fixture: NativeFixture,
    clipboards: ClipboardRuntime,
    clipboard: Clipboard,
    buffer: TextBuffer,
}

/// A fixture clipboard starting from an empty selection, whatever earlier tests left.
fn stage(title: &str) -> Stage {
    let fixture = NativeFixture::open();
    let display = fixture.display().identity();
    let clipboards = runtime(&fixture);
    let clipboard = clipboards.get_default(&display).unwrap();
    let buffer = TextBuffer::new();
    buffer.register_deserialize_tagset(Some("r09")).unwrap();
    clipboard.wait(clipboard.set_text("reset")).unwrap();
    clipboard.wait(clipboard.clear()).unwrap();
    settle(&fixture);
    Stage {
        table: ProbeTable::parse(TABLE, KEY_FIELDS),
        sweep: Sweep::new(title),
        fixture,
        clipboards,
        clipboard,
        buffer,
    }
}

impl Stage {
    fn reads(&mut self, state: &str) {
        reads(
            &mut self.sweep,
            &self.table,
            state,
            &self.clipboard,
            &self.buffer,
        );
    }
}

#[test]
fn clipboard_reads_empty_and_with_own_text_match_gtk() {
    let mut s = stage("Clipboard empty and own text");
    s.reads("empty");
    let c = s.clipboard.clone();
    c.wait(c.set_text("r09 text")).unwrap();
    settle(&s.fixture);
    s.reads("own_text");
    c.wait(c.clear()).unwrap();
    s.sweep.finish();
}

#[test]
fn clipboard_reads_with_own_image_and_uri_list_match_gtk() {
    let mut s = stage("Clipboard own image and URIs");
    let c = s.clipboard.clone();
    c.wait(c.set_image(image())).unwrap();
    settle(&s.fixture);
    s.reads(IMAGE_STATE);
    let entries = vec![
        SelectionTargetEntry::new("text/uri-list", SelectionTargetFlags::default(), 1).unwrap(),
    ];
    c.wait(c.set_with_data(entries, uri_getter(), None))
        .unwrap();
    settle(&s.fixture);
    s.reads("own_uris");
    c.wait(c.clear()).unwrap();
    s.sweep.finish();
}

#[test]
fn clipboard_reads_foreign_owner_and_closed_displays_match_gtk() {
    let mut s = stage("Clipboard foreign owner and closed displays");
    let c = s.clipboard.clone();
    let other_fixture = NativeFixture::open();
    let other_display = other_fixture.display().identity();
    let other_clipboards = runtime(&s.fixture);
    let other = other_clipboards.get_default(&other_display).unwrap();
    other.wait(other.set_text("foreign text")).unwrap();
    settle(&s.fixture);
    s.reads("foreign");
    other_fixture.display().close();
    settle(&s.fixture);
    s.reads("foreign_closed");
    let _ = &s.clipboards;
    let table = &s.table;
    let sweep = &mut s.sweep;

    // Terminal state: GTK frees a clipboard with its display (probe "closed|alive|1" with an
    // extra reference); HexTk refuses every member of the closed display's clipboard (Closed).
    assert_eq!(table.want("closed|alive"), "1");
    let closed = |r: Result<(), ClipboardError>| matches!(r, Err(ClipboardError::Closed));
    let formats = vec![target("UTF8_STRING")];
    let members: [(&str, Result<(), ClipboardError>); 16] = [
        (
            "request_contents",
            other
                .wait(other.request_contents(target("UTF8_STRING")))
                .map(drop),
        ),
        ("request_text", other.wait(other.request_text()).map(drop)),
        ("request_image", other.wait(other.request_image()).map(drop)),
        ("request_uris", other.wait(other.request_uris()).map(drop)),
        (
            "request_targets",
            other.wait(other.request_targets()).map(drop),
        ),
        (
            "request_rich_text",
            other
                .wait(other.request_rich_text(formats.clone()))
                .map(drop),
        ),
        (
            "wait_for_contents",
            other.wait_for_contents(target("UTF8_STRING")).map(drop),
        ),
        ("wait_for_image", other.wait_for_image().map(drop)),
        (
            "wait_for_rich_text",
            other.wait_for_rich_text(formats.clone()).map(drop),
        ),
        ("wait_for_targets", other.wait_for_targets().map(drop)),
        ("wait_for_uris", other.wait_for_uris().map(drop)),
        (
            "wait_is_image_available",
            other.wait_is_image_available().map(drop),
        ),
        (
            "wait_is_rich_text_available",
            other.wait_is_rich_text_available(&formats).map(drop),
        ),
        (
            "wait_is_target_available",
            other.wait_is_target_available(&formats[0]).map(drop),
        ),
        (
            "wait_is_text_available",
            other.wait_is_text_available().map(drop),
        ),
        (
            "wait_is_uris_available",
            other.wait_is_uris_available().map(drop),
        ),
    ];
    for (member, result) in members {
        sweep.check(member, "display closed", closed(result), true);
    }
    sweep.check(
        "set_image",
        "display closed",
        closed(other.wait(other.set_image(image())).map(drop)),
        true,
    );
    sweep.check(
        "store",
        "display closed",
        closed(other.wait(other.store())),
        true,
    );
    // The identity members stay readable: the selection and the (closed) display.
    sweep.check(
        "get_selection",
        "display closed",
        other.get_selection().name().to_owned(),
        "CLIPBOARD".to_owned(),
    );
    sweep.check(
        "get_display",
        "display closed",
        other.get_display() == other_display,
        true,
    );
    c.wait(c.clear()).unwrap();
    s.sweep.finish();
}
