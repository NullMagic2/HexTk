//! Module: hex_toolkit.tests.verify_gtk.r04.support
//! Purpose: Share the gtk2-r04 step recorder, row builder and destroyed-row lookup of the tree,
//! icon view and layout container edge sweeps.
//! Created: 2026-11-27
//! Architecture: The probes (V/probes/gtk2-r04/*.c) print "state|member|steps", a step being a
//! value followed by the notify names it caused ("1[name]"). Steps collects the same string;
//! destroyed rows that differ only by HexTk's terminal-destroy rule come from a named table.

use crate::sweep::Notes;
use std::fmt::Display;

/// The key fields (state, member) of every gtk2-r04 probe row.
pub const KEY_FIELDS: usize = 2;

/// Records a row's steps as the probes print them: values joined by spaces, a step carrying
/// the notify names recorded since the previous one.
pub struct Steps {
    out: Vec<String>,
    notes: Option<Notes>,
}

impl Steps {
    pub fn new(notes: Option<Notes>) -> Self {
        Self {
            out: Vec::new(),
            notes,
        }
    }

    /// A plain value with no notify names.
    pub fn add(&mut self, value: impl Display) {
        self.out.push(value.to_string());
    }

    /// A value followed by the notify names since the last step.
    pub fn step(&mut self, value: impl Display) {
        let names = self.take();
        self.out.push(format!("{value}{names}"));
    }

    /// Drops the notify names recorded so far.
    pub fn take(&mut self) -> String {
        self.notes
            .as_ref()
            .map_or_else(|| "[]".to_owned(), Notes::take)
    }

    pub fn finish(self) -> String {
        self.out.join(" ")
    }
}

pub fn bit(value: bool) -> u8 {
    u8::from(value)
}

/// The row a destroyed member must give under terminal destroy, or GTK's own row.
pub fn destroyed_or<'a>(named: &'a [(&str, &str)], member: &str, gtk: &'a str) -> &'a str {
    named
        .iter()
        .find(|(name, _)| *name == member)
        .map_or(gtk, |(_, row)| row)
}
