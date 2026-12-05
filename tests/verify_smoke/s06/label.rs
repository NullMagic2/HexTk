//! Module: hex_toolkit.tests.verify_smoke.s06.label
//! Purpose: Smoke Label: constructors, GTK 3.24 defaults, setter round trips with notify
//! counts, text sources, selection, mnemonic widget and the offscreen lifecycle.
//! Created: 2026-11-16
//! Architecture: Notifications come from the label's canonical property-notify signal; the
//! layout getters run after the shared offscreen host has given the label text services.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::keysym::KEYVAL_VOID_SYMBOL;
use hex_toolkit::progress_bar::ProgressBarEllipsize;
use hex_toolkit::text_attributes::TextTagStyle;
use hex_toolkit::widget::{
    Label, LabelAttribute, LabelAttributes, LabelClassError, LabelJustification, LabelPolicyError,
    LabelPropertyValue, LabelWrapMode,
};
use hex_toolkit::widget_object::OwnedWidget;

const LABEL_ANGLE: f64 = 90.0;
const OVERFLOW_ANGLE: f64 = 450.0;
const LABEL_XALIGN: f32 = 0.25;
const LABEL_YALIGN: f32 = 0.75;
const LABEL_LINES: i32 = 3;
const LABEL_WIDTH_CHARS: i32 = 12;
const LABEL_MAX_WIDTH_CHARS: i32 = 20;
const SELECTION_END: i32 = 5;
const KEYVAL_LOWER_S: u32 = 0x73;
const KEYVAL_LOWER_G: u32 = 0x67;

fn label_log(label: &Label) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    label.connect_property_notify(move |name| sink.push(name));
    log
}

#[test]
fn label_defaults_match_gtk() {
    let label = Label::new("");
    assert_eq!(label.label(), "");
    assert_eq!(label.text(), "");
    assert_eq!(label.angle(), 0.0);
    assert!(label.attributes().is_none());
    assert_eq!(label.cursor_position(), 0);
    assert_eq!(label.selection_bound(), 0);
    assert_eq!(label.ellipsize(), ProgressBarEllipsize::None);
    assert_eq!(label.justify(), LabelJustification::Left);
    assert_eq!(label.lines(), -1);
    assert_eq!(label.width_chars(), -1);
    assert_eq!(label.max_width_chars(), -1);
    assert_eq!(label.mnemonic_keyval(), KEYVAL_VOID_SYMBOL);
    assert!(label.get_mnemonic_widget().is_none());
    assert!(!label.selectable() && !label.single_line_mode());
    assert!(label.track_visited_links());
    assert!(!label.use_markup() && !label.use_underline());
    assert!(!label.line_wrap());
    assert_eq!(label.line_wrap_mode(), LabelWrapMode::Word);
    assert_eq!(label.xalign(), 0.5);
    assert_eq!(label.yalign(), 0.5);
    assert!(label.selection_bounds().is_none());
    assert!(label.get_current_uri().is_none());
    assert_eq!(&*label.widget().get_name(), "GtkLabel");
    assert_eq!(
        label.property("track-visited-links"),
        Some(LabelPropertyValue::Bool(true))
    );
    assert_eq!(
        label.property("mnemonic-keyval"),
        Some(LabelPropertyValue::Keyval(KEYVAL_VOID_SYMBOL))
    );
    assert!(label.property("pattern").is_none(), "pattern is write-only");
    assert!(label.property("missing").is_none());

    let plain = Label::new("Plain _text");
    assert_eq!(plain.text(), "Plain _text", "new does not parse mnemonics");
    assert_eq!(plain.mnemonic_keyval(), KEYVAL_VOID_SYMBOL);
    let mnemonic = Label::new_with_mnemonic("_Save").unwrap();
    assert_eq!(mnemonic.label(), "_Save");
    assert_eq!(mnemonic.text(), "Save");
    assert!(mnemonic.use_underline());
    assert_eq!(mnemonic.mnemonic_keyval(), KEYVAL_LOWER_S);
    let empty = Label::new_with_mnemonic("").unwrap();
    assert!(
        !empty.use_underline(),
        "an empty mnemonic label keeps the defaults"
    );
    assert_eq!(empty.mnemonic_keyval(), KEYVAL_VOID_SYMBOL);
}

#[test]
fn label_setters_round_trip_and_notify_once() {
    let label = Label::new("Round trip");
    let log = label_log(&label);
    for _ in 0..2 {
        label.set_angle(LABEL_ANGLE).unwrap();
        label.set_xalign(LABEL_XALIGN).unwrap();
        label.set_yalign(LABEL_YALIGN).unwrap();
        label.set_line_wrap(true).unwrap();
        label.set_line_wrap_mode(LabelWrapMode::Character).unwrap();
        label.set_single_line_mode(true).unwrap();
        label.set_ellipsize(ProgressBarEllipsize::End).unwrap();
        label.set_lines(LABEL_LINES).unwrap();
        label.set_width_chars(LABEL_WIDTH_CHARS).unwrap();
        label.set_max_width_chars(LABEL_MAX_WIDTH_CHARS).unwrap();
        label.set_justify(LabelJustification::Center).unwrap();
        label.set_track_visited_links(false).unwrap();
        label.set_use_markup(true).unwrap();
        label.set_use_underline(true).unwrap();
        label.set_selectable(true).unwrap();
    }
    assert_eq!(label.angle(), LABEL_ANGLE);
    assert_eq!(label.xalign(), LABEL_XALIGN);
    assert_eq!(label.yalign(), LABEL_YALIGN);
    assert!(label.line_wrap());
    assert_eq!(label.line_wrap_mode(), LabelWrapMode::Character);
    assert!(label.single_line_mode());
    assert_eq!(label.ellipsize(), ProgressBarEllipsize::End);
    assert_eq!(label.lines(), LABEL_LINES);
    assert_eq!(label.width_chars(), LABEL_WIDTH_CHARS);
    assert_eq!(label.max_width_chars(), LABEL_MAX_WIDTH_CHARS);
    assert_eq!(label.justify(), LabelJustification::Center);
    assert!(!label.track_visited_links());
    assert!(label.use_markup() && label.use_underline() && label.selectable());
    for name in [
        "angle",
        "xalign",
        "yalign",
        "wrap",
        "wrap-mode",
        "single-line-mode",
        "ellipsize",
        "lines",
        "width-chars",
        "max-width-chars",
        "justify",
        "track-visited-links",
        "use-markup",
        "use-underline",
        "selectable",
    ] {
        assert_eq!(log.count(name), 1, "{name}");
    }

    label.set_angle(OVERFLOW_ANGLE).unwrap();
    assert_eq!(
        label.angle(),
        LABEL_ANGLE,
        "angles canonicalize into [0, 360]"
    );
    assert!(matches!(
        label.set_angle(f64::NAN),
        Err(LabelPolicyError::NonfiniteAngle)
    ));
    label.set_xalign(2.0).unwrap();
    label.set_yalign(-1.0).unwrap();
    assert_eq!((label.xalign(), label.yalign()), (1.0, 0.0));

    log.clear();
    let attributes = LabelAttributes::new(&[LabelAttribute {
        start_byte: 0,
        end_byte: 5,
        style: TextTagStyle::default(),
    }]);
    label.set_attributes(Some(&attributes)).unwrap();
    assert_eq!(label.attributes(), Some(attributes));
    label.set_attributes(None).unwrap();
    assert!(label.attributes().is_none());
    assert!(log.count("attributes") >= 1);
    label
        .set_property(
            "pattern",
            LabelPropertyValue::Pattern(Some("__".to_owned())),
        )
        .unwrap();
    // GTK probe (gtk2-r03 label_bounds): the write-only pattern property never notifies.
    assert_eq!(log.count("pattern"), 0);
    label
        .set_property("lines", LabelPropertyValue::Number(-1))
        .unwrap();
    assert_eq!(label.lines(), -1);
    assert!(matches!(
        label.set_property("lines", LabelPropertyValue::Bool(true)),
        Err(LabelClassError::WrongProperty)
    ));
}

#[test]
fn label_text_sources_and_mnemonics() {
    let label = Label::new("Start");
    let log = label_log(&label);
    label.set_markup("<b>Bold</b>").unwrap();
    assert_eq!(label.label(), "<b>Bold</b>");
    assert_eq!(label.text(), "Bold");
    assert!(label.use_markup() && !label.use_underline());
    assert!(log.count("label") >= 1 && log.count("use-markup") == 1);

    label.set_markup_with_mnemonic("<i>_Go</i>").unwrap();
    assert_eq!(label.text(), "Go");
    assert!(label.use_markup() && label.use_underline());
    assert_eq!(label.mnemonic_keyval(), KEYVAL_LOWER_G);

    label.set_text_with_mnemonic("_Save").unwrap();
    assert_eq!(label.text(), "Save");
    assert!(!label.use_markup() && label.use_underline());
    assert_eq!(label.mnemonic_keyval(), KEYVAL_LOWER_S);

    label.set_text("<b>_Literal</b>").unwrap();
    assert_eq!(label.text(), "<b>_Literal</b>");
    assert!(!label.use_markup() && !label.use_underline());
    assert_eq!(label.mnemonic_keyval(), KEYVAL_VOID_SYMBOL);

    label.set_use_underline(true).unwrap();
    label.set_label("_Keep flags").unwrap();
    assert_eq!(label.text(), "Keep flags", "set_label keeps use-underline");
    assert_eq!(label.label(), "_Keep flags");

    assert!(
        label.set_markup("<b>unclosed").is_err(),
        "invalid markup is refused"
    );
    let _ = (label.text(), label.take_markup_error());

    let target = Label::new("Target");
    log.clear();
    label.set_mnemonic_widget(Some(target.widget())).unwrap();
    label.set_mnemonic_widget(Some(target.widget())).unwrap();
    assert!(same_widget(
        &label.get_mnemonic_widget().expect("mnemonic widget"),
        target.widget()
    ));
    assert_eq!(
        log.count("mnemonic-widget"),
        2,
        "gtk_label_set_mnemonic_widget notifies on every call"
    );
    label.set_mnemonic_widget(None).unwrap();
    assert!(label.get_mnemonic_widget().is_none());
}

#[test]
fn label_selection_layout_and_offscreen_lifecycle() {
    on_scenario_stack(|| {
        let label = Label::new("Hello world");
        label.select_region(0, SELECTION_END).unwrap();
        assert!(
            label.selection_bounds().is_none(),
            "a nonselectable label ignores select_region"
        );
        label.set_selectable(true).unwrap();
        let log = label_log(&label);
        label.select_region(0, SELECTION_END).unwrap();
        assert_eq!(label.selection_bounds(), Some(0..SELECTION_END as usize));
        assert_eq!(label.cursor_position(), SELECTION_END as usize);
        assert_eq!(label.selection_bound(), 0);
        assert_eq!(label.selected_text().unwrap().as_deref(), Some("Hello"));
        assert!(log.count("cursor-position") >= 1);
        label.select_region(SELECTION_END, -1).unwrap();
        assert_eq!(
            label.selection_bounds(),
            Some(SELECTION_END as usize..label.text().chars().count()),
            "a negative offset means the end of the text"
        );
        label.select_region(0, i32::MAX).unwrap();
        assert_eq!(label.selection_bounds(), Some(0..label.text().len()));
        label.set_selectable(false).unwrap();
        assert!(label.selection_bounds().is_none());
        assert_eq!((label.cursor_position(), label.selection_bound()), (0, 0));

        let owned = OwnedWidget::new(label.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert!(label.get_layout().is_ok(), "a mapped label lays out");
        let (x, y) = label.get_layout_offsets().unwrap();
        assert!(x >= 0 && y >= 0);
        let allocation = label.widget().allocation();
        assert!(allocation.width > 0 && allocation.height > 0);
        host.unmap_and_destroy(&owned);
        assert!(label.widget().is_destroyed());
        let _ = (label.text(), label.angle(), label.selection_bounds());
        let _ = label.get_layout();
    });
}
