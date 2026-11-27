//! Module: hex_toolkit.tests.verify_gtk.k07.support
//! Purpose: Share the gtk-k07 row comparison and value printers of the style, theming,
//! settings, icon and painting sweeps.
//! Created: 2026-11-23
//! Architecture: The probes (V/probes/gtk-k07/*.c) print "member|step|value" rows. A test
//! builds the same rows from HexTk and compares each with the probe row of the same key, so a
//! missing probe row fails loudly. Values print the way the probes print them: booleans as
//! true/false, none as "null", lists as "[a,b]", flags as 0x-hex.

use crate::sweep::{ProbeTable, Sweep};

/// The key fields of every gtk-k07 probe row: member and step.
pub const KEY_FIELDS: usize = 2;

pub fn flag(value: bool) -> String {
    value.to_string()
}

pub fn text(value: Option<&str>) -> String {
    value.unwrap_or("null").to_owned()
}

pub fn list<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    format!("[{}]", items.join(","))
}

/// Collects "member|step" rows built from HexTk.
#[derive(Default)]
pub struct Rows(Vec<(String, String)>);

impl Rows {
    pub fn push(&mut self, member: &str, step: &str, value: impl Into<String>) {
        self.0.push((format!("{member}|{step}"), value.into()));
    }

    /// The built rows as (key, value).
    pub fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// Compares every row with the probe row of the same key.
    pub fn compare(&self, sweep: &mut Sweep, table: &ProbeTable) {
        for (key, got) in &self.0 {
            let want = table
                .values(key)
                .first()
                .copied()
                .unwrap_or("<no probe row>");
            sweep.check(key, "probe", got.as_str(), want);
        }
    }

    /// Fails for every probe row of these members that this test did not build (the skipped
    /// keys are rows the test checks another way, named next to its table).
    pub fn covers(&self, sweep: &mut Sweep, table: &ProbeTable, members: &[&str], skip: &[&str]) {
        let keys = rows_of(table, members);
        self.covers_keys(sweep, keys.into_iter().filter(|key| !skip.contains(key)));
    }

    /// Fails for every one of these probe keys that this test did not build.
    pub fn covers_keys<'a>(&self, sweep: &mut Sweep, keys: impl Iterator<Item = &'a str>) {
        for key in keys {
            let built = self.0.iter().any(|(candidate, _)| candidate == key);
            sweep.check(key, "built", built, true);
        }
    }
}

/// Every probe row whose member is one of these, so a test can prove it covered them all.
pub fn rows_of<'a>(table: &'a ProbeTable, members: &[&str]) -> Vec<&'a str> {
    table
        .rows()
        .filter(|(key, _)| {
            key.split('|')
                .next()
                .is_some_and(|member| members.contains(&member))
        })
        .map(|(key, _)| key)
        .collect()
}

const RGBA_CHANNEL: f64 = 255.0;
/// gdk_rgba_to_string writes rgb() above this alpha and rgba() with %g otherwise.
const OPAQUE_ALPHA: f64 = 0.999;

/// gdk_rgba_to_string of channels and alpha.
pub fn rgba_string(channels: [f64; 3], alpha: f64) -> String {
    let channel = |value: f64| (0.5 + value.clamp(0.0, 1.0) * RGBA_CHANNEL) as i32;
    let [r, g, b] = channels.map(channel);
    if alpha > OPAQUE_ALPHA {
        format!("rgb({r},{g},{b})")
    } else {
        format!("rgba({r},{g},{b},{alpha})")
    }
}

/// gdk_rgba_to_string of a CSS colour.
pub fn show_color(color: &hex_toolkit::color::ProfiledColor) -> String {
    rgba_string(color.channels(), color.alpha())
}

/// "l,r,t,b" of a GtkBorder.
pub fn show_border(border: &hex_toolkit::widget_layout::Border) -> String {
    format!(
        "{},{},{},{}",
        border.left, border.right, border.top, border.bottom
    )
}
