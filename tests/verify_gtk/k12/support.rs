//! Module: hex_toolkit.tests.verify_gtk.k12.support
//! Purpose: Share the gtk-k12 printing sweep helpers: the probe row key width, GTK's printf
//! forms for doubles and strings, the GTK enum numbers, the scratch output directory and the C
//! translation context for paper display names.
//! Created: 2026-11-24
//! Architecture: The probes (V/probes/gtk-k12/*.c) print doubles with "%.6f", absent strings as
//! "null" and enums as their C numbers; these helpers format HexTk's values the same way. Files
//! go only to the runner's scratch directory (CARGO_TARGET_TMPDIR under V); no test reaches a
//! printer, a CUPS server or the user's settings.

use hex_toolkit::localization::{MessageLanguages, TranslationContext};
use hex_toolkit::print_settings::{
    NumberUpLayout, PageOrientation, PageSetup, PaperDefaults, PrintDuplex, PrintPageSet,
    PrintPages, PrintQuality,
};
use hex_toolkit::printing::{PrintCoordinateUnit, PrintError, PrintResult, PrintStatus};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// The key fields of the gtk-k12 probe rows ("group|case|value").
pub const KEY_FIELDS: usize = 2;
const C_LOCALE: &str = "C";

/// A double as the probes' g_ascii_formatd("%.6f"), with -0 as 0.
pub fn d(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    let value = if value == 0.0 { 0.0 } else { value };
    format!("{value:.6}")
}

pub fn s(value: Option<&str>) -> String {
    value.unwrap_or("null").to_owned()
}

pub fn flag(value: bool) -> String {
    u8::from(value).to_string()
}

/// g_strescape of ASCII text: C escapes for the control characters, quote and backslash, octal
/// for other bytes outside printable ASCII.
pub fn strescape(value: &str) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        match byte {
            b'\x08' => output.push_str("\\b"),
            b'\x0c' => output.push_str("\\f"),
            b'\n' => output.push_str("\\n"),
            b'\r' => output.push_str("\\r"),
            b'\t' => output.push_str("\\t"),
            b'\x0b' => output.push_str("\\v"),
            b'\\' => output.push_str("\\\\"),
            b'"' => output.push_str("\\\""),
            b' '..=b'~' => output.push(char::from(byte)),
            other => output.push_str(&format!("\\{other:03o}")),
        }
    }
    output
}

pub fn orientation_number(value: PageOrientation) -> i32 {
    match value {
        PageOrientation::Portrait => 0,
        PageOrientation::Landscape => 1,
        PageOrientation::ReversePortrait => 2,
        PageOrientation::ReverseLandscape => 3,
    }
}

pub fn duplex_number(value: PrintDuplex) -> i32 {
    match value {
        PrintDuplex::Simplex => 0,
        PrintDuplex::Horizontal => 1,
        PrintDuplex::Vertical => 2,
    }
}

pub fn quality_number(value: PrintQuality) -> i32 {
    match value {
        PrintQuality::Low => 0,
        PrintQuality::Normal => 1,
        PrintQuality::High => 2,
        PrintQuality::Draft => 3,
    }
}

pub fn print_pages_number(value: PrintPages) -> i32 {
    match value {
        PrintPages::All => 0,
        PrintPages::Current => 1,
        PrintPages::Ranges => 2,
        PrintPages::Selection => 3,
    }
}

pub fn page_set_number(value: PrintPageSet) -> i32 {
    match value {
        PrintPageSet::All => 0,
        PrintPageSet::Even => 1,
        PrintPageSet::Odd => 2,
    }
}

/// GtkNumberUpLayout in C order.
pub const LAYOUTS: [NumberUpLayout; 8] = [
    NumberUpLayout::LeftToRightTopToBottom,
    NumberUpLayout::LeftToRightBottomToTop,
    NumberUpLayout::RightToLeftTopToBottom,
    NumberUpLayout::RightToLeftBottomToTop,
    NumberUpLayout::TopToBottomLeftToRight,
    NumberUpLayout::TopToBottomRightToLeft,
    NumberUpLayout::BottomToTopLeftToRight,
    NumberUpLayout::BottomToTopRightToLeft,
];

pub fn layout_number(value: NumberUpLayout) -> i32 {
    LAYOUTS
        .iter()
        .position(|layout| *layout == value)
        .expect("every layout is listed") as i32
}

pub const ORIENTATIONS: [PageOrientation; 4] = [
    PageOrientation::Portrait,
    PageOrientation::Landscape,
    PageOrientation::ReversePortrait,
    PageOrientation::ReverseLandscape,
];

/// A fresh directory for one test in the runner's scratch area (under V/target).
pub fn scratch_dir(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("gtk-k12")
        .join(name);
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).expect("scratch directory");
    directory
}

/// The A4 locale paper of the probes' C locale.
const A4_LOCALE_MM: (u32, u32) = (210, 297);

/// gtk_page_setup_new in the probes' C locale: A4 with its default margins.
pub fn a4_page_setup() -> PageSetup {
    PageSetup::new_with_defaults(&PaperDefaults::from_locale(
        Some(C_LOCALE),
        Some(A4_LOCALE_MM),
    ))
}

/// Messages in the C locale, as the probes run (LC_ALL=C): untranslated paper names.
pub fn c_translations() -> TranslationContext {
    let context = TranslationContext::new();
    context.set_languages(
        MessageLanguages::from_resolved(&[C_LOCALE]).expect("the C locale resolves"),
        C_LOCALE,
    );
    context
}

/// A shared log in the probe's "[a,b]" form.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    pub fn take(&self) -> String {
        let entries = std::mem::take(&mut *self.0.borrow_mut());
        format!("[{}]", entries.join(","))
    }
}

pub fn status_number(status: PrintStatus) -> i32 {
    match status {
        PrintStatus::Initial => 0,
        PrintStatus::Preparing => 1,
        PrintStatus::GeneratingData => 2,
        PrintStatus::SendingData => 3,
        PrintStatus::Pending => 4,
        PrintStatus::PendingIssue => 5,
        PrintStatus::Printing => 6,
        PrintStatus::Finished => 7,
        PrintStatus::FinishedAborted => 8,
    }
}

pub fn unit_number(unit: PrintCoordinateUnit) -> i32 {
    match unit {
        PrintCoordinateUnit::Pixels => 0,
        PrintCoordinateUnit::Points => 1,
        PrintCoordinateUnit::Inches => 2,
        PrintCoordinateUnit::Millimeters => 3,
    }
}

pub fn result_number(result: &Result<PrintResult, PrintError>) -> i32 {
    match result {
        Ok(PrintResult::Error) | Err(_) => 0,
        Ok(PrintResult::Apply) => 1,
        Ok(PrintResult::Cancel) => 2,
        Ok(PrintResult::InProgress) => 3,
    }
}
