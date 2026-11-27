//! Module: hex_toolkit.tests.verify_hex.h06.builder
//! Purpose: Prove UI definition parsing, atomic publication, typed construction and hookups.
//! Created: 2026-11-18
//! Architecture: Inline UI strings load through Builder; tests read the real concrete widgets
//! back with downcast_ref and connect named Rust callbacks whose typed events are recorded,
//! then mutate the widgets so every hook fires from an actual committed change.

use crate::hex_h06_support::Log;
use hex_toolkit::builder::{
    Builder, BuilderCallback, BuilderClass, BuilderError, BuilderFileOperation,
    BuilderSignalDetail, BuilderSignalEvent,
};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::drawing_area::DrawingArea;
use hex_toolkit::entry::Entry;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::expander::Expander;
use hex_toolkit::fixed::Fixed;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::level_bar::LevelBar;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::overlay::Overlay;
use hex_toolkit::progress_bar::ProgressBar;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::separator::Separator;
use hex_toolkit::spinner::Spinner;
use hex_toolkit::switch::Switch;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::{Button, ButtonRelief, Label, LabelJustification, ToggleButton};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::rc::Rc;

fn ui(objects: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><interface>{objects}</interface>")
}

fn load(objects: &str) -> Builder {
    Builder::from_string(&ui(objects)).expect("definition loads")
}

fn get<T: hex_toolkit::widget_object::WidgetObject + Clone>(builder: &Builder, id: &str) -> T {
    builder
        .get_widget(id)
        .unwrap_or_else(|| panic!("{id} published"))
        .downcast_ref::<T>()
        .unwrap_or_else(|| panic!("{id} concrete type"))
        .clone()
}

/// A callback that records "signal@object" and a short detail for every event.
fn recorder(log: &Log) -> BuilderCallback {
    let sink = log.clone();
    Rc::new(move |event: &BuilderSignalEvent| {
        let detail = match &event.detail {
            BuilderSignalDetail::Clicked => "clicked".to_owned(),
            BuilderSignalDetail::Toggled(change) => format!("{}", change.current),
            BuilderSignalDetail::LabelChanged(change) => change.after.label.to_string(),
            BuilderSignalDetail::WidgetNoShowAllChanged(change)
            | BuilderSignalDetail::WidgetFocusOnClickChanged(change)
            | BuilderSignalDetail::WidgetCanDefaultChanged(change)
            | BuilderSignalDetail::WidgetReceivesDefaultChanged(change)
            | BuilderSignalDetail::ButtonUseUnderlineChanged(change) => {
                format!("{}", change.current)
            }
            BuilderSignalDetail::ButtonAlignmentChanged(change) => {
                format!("{:?}={}", change.axis, change.current)
            }
            BuilderSignalDetail::ButtonReliefChanged(change) => format!("{:?}", change.current),
            BuilderSignalDetail::WindowChanged(_) => "window".to_owned(),
            BuilderSignalDetail::HeaderBarChanged(change) => format!("{:?}", change.kind),
            other => format!("{other:?}").chars().take(40).collect(),
        };
        sink.push(format!(
            "{}@{} {}",
            event.signal,
            event.object_id.clone().unwrap_or_default(),
            detail
        ));
    })
}

fn connect(builder: &Builder, log: &Log) -> Vec<hex_toolkit::builder::BuilderConnection> {
    builder
        .add_callback_symbol("record", recorder(log))
        .unwrap();
    builder.connect_signals().unwrap()
}

#[test]
fn xml_entities_and_declarations_parse_strictly_and_failures_publish_nothing() {
    let builder = load(
        r#"<object class="GtkLabel" id="text"><property name="label">a&amp;b &#65;&#x42; &lt;&quot;&gt;</property></object>"#,
    );
    assert_eq!(get::<Label>(&builder, "text").label(), "a&b AB <\">");
    for (bad, label) in [
        (
            "<?xml version=\"1.0\"?><!DOCTYPE interface [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><interface/>",
            "external entity",
        ),
        (
            "<interface><object class=\"GtkLabel\" id=\"a\"></interface>",
            "bad nesting",
        ),
        (
            "<interface><object class=\"GtkLabel\" id=\"a\"><property name=\"label\">&bogus;</property></object></interface>",
            "unknown entity",
        ),
        (
            "<interface><object class=\"GtkLabel\" id=\"a\"><property name=\"label\">&#0;</property></object></interface>",
            "NUL character",
        ),
        ("<?xml version=\"2.0\"?><interface/>", "declaration version"),
        ("<interface a=\"1\" a=\"2\"/>", "duplicate attribute"),
        (
            "<interface><object class=\"GtkLabel\" id=\"a\" bogus=\"1\"/></interface>",
            "unknown attribute",
        ),
        ("<interface><widget/></interface>", "unknown element"),
        ("<interface><object id=\"x\"/></interface>", "missing class"),
    ] {
        let fresh = Builder::new();
        let error = fresh.add_from_string(bad).expect_err(label);
        assert!(
            matches!(
                error,
                BuilderError::Xml { .. } | BuilderError::Invalid(_) | BuilderError::Unsupported(_)
            ),
            "{label}: {error:?}"
        );
        assert!(fresh.get_objects().is_empty(), "{label} publishes nothing");
        fresh
            .add_from_string(&ui(r#"<object class="GtkLabel" id="after"/>"#))
            .expect("a failed addition leaves the builder usable");
        assert!(fresh.get_widget("after").is_some());
    }
}

#[test]
fn additions_stage_completely_before_atomic_publication() {
    let builder = load(
        r#"<object class="GtkLabel" id="first"><property name="label">one</property></object>"#,
    );
    let original = builder.get_widget("first").unwrap();
    // One definition must not repeat an ID (GTK's DUPLICATE_ID); a later definition may reuse
    // a published one, which replaces it as in GTK.
    let duplicate = builder.add_from_string(&ui(
        r#"<object class="GtkButton" id="fresh"/><object class="GtkLabel" id="dup"/><object class="GtkLabel" id="dup"/>"#,
    ));
    assert!(matches!(duplicate, Err(BuilderError::DuplicateId(ref id)) if id == "dup"));
    assert!(
        builder.get_widget("fresh").is_none(),
        "earlier staged objects are dropped"
    );
    let unknown = builder.add_from_string(&ui(
        r#"<object class="GtkButton" id="fresh"/><object class="GtkLabel" id="bad"><property name="colour">red</property></object>"#,
    ));
    assert!(unknown.is_err());
    assert!(builder.get_widget("fresh").is_none() && builder.get_widget("bad").is_none());
    let unknown_class = builder.add_from_string(&ui(r#"<object class="GtkNoSuchThing" id="n"/>"#));
    assert!(unknown_class.is_err());
    assert!(
        builder
            .get_widget("first")
            .unwrap()
            .shares_object_with(&original)
    );
    assert_eq!(builder.get_objects().len(), 1);
    builder
        .add_from_string(&ui(r#"<object class="GtkButton" id="fresh"/>"#))
        .unwrap();
    assert_eq!(builder.get_objects().len(), 2);
}

#[test]
fn published_objects_stay_owned_by_callers_after_the_builder_drops() {
    let builder = load(
        r#"<object class="GtkBox" id="row"><child><object class="GtkLabel" id="named"/></child><child><object class="GtkLabel"/></child></object>"#,
    );
    let row = builder.get_widget("row").unwrap();
    assert!(
        builder
            .get_object("row")
            .unwrap()
            .shares_object_with(&builder.get_object("row").unwrap())
    );
    let weak = builder.downgrade();
    let outside = Label::new("outside");
    builder
        .expose_object(
            "outside",
            hex_toolkit::builder::BuilderObject::Widget(OwnedWidget::new(outside.clone())),
        )
        .unwrap();
    let exposed = builder.get_widget("outside").unwrap();
    assert_eq!(exposed.downcast_ref::<Label>().unwrap().label(), "outside");
    drop(builder);
    assert!(weak.upgrade().is_none());
    let children = row.children().unwrap();
    assert_eq!(
        children.len(),
        2,
        "anonymous children stay owned by their parent"
    );
    assert_eq!(
        children[0]
            .downcast_ref::<Label>()
            .map(|label| label.label()),
        Some(String::new())
    );
    let weak_row = row.downgrade();
    drop(children);
    drop(row);
    assert!(
        weak_row.upgrade().is_none(),
        "the caller held the last strong handle"
    );
}

#[test]
fn named_callbacks_connect_once_to_real_signals_and_disconnect_exactly() {
    let builder = load(
        r#"<object class="GtkButton" id="press"><property name="label">Go</property><signal name="clicked" handler="record"/></object>
           <object class="GtkToggleButton" id="flip"><signal name="toggled" handler="record"/></object>
           <object class="GtkButton" id="orphan"><signal name="clicked" handler="missing"/></object>
           <object class="GtkButton" id="gone"><signal name="clicked" handler="record"/></object>"#,
    );
    get::<Button>(&builder, "gone").widget().destroy();
    let log = Log::default();
    let connections = connect(&builder, &log);
    assert_eq!(
        connections.len(),
        2,
        "missing handlers and destroyed sources are skipped"
    );
    assert!(
        builder.connect_signals().unwrap().is_empty(),
        "descriptors connect once"
    );
    get::<Button>(&builder, "press").clicked().unwrap();
    get::<ToggleButton>(&builder, "flip")
        .set_active(true)
        .unwrap();
    get::<Button>(&builder, "orphan").clicked().unwrap();
    assert_eq!(log.take(), ["clicked@press clicked", "toggled@flip true"]);
    // GTK connects later objects first (gtk-k13 probe): flip, then press.
    assert!(connections[1].disconnect());
    assert!(
        !connections[1].disconnect(),
        "a second disconnect removes nothing"
    );
    get::<Button>(&builder, "press").clicked().unwrap();
    assert!(log.take().is_empty());
    let first = Log::default();
    let second = Log::default();
    assert!(
        builder
            .add_callback_symbols(&[("a", recorder(&first)), ("", recorder(&first))])
            .is_err()
    );
    assert!(
        builder.lookup_callback_symbol("a").is_none(),
        "an invalid batch admits nothing"
    );
    builder
        .add_callback_symbols(&[("a", recorder(&first)), ("a", recorder(&second))])
        .unwrap();
    builder
        .add_from_string(&ui(
            r#"<object class="GtkButton" id="late"><signal name="clicked" handler="a"/></object>"#,
        ))
        .unwrap();
    builder.connect_signals().unwrap();
    get::<Button>(&builder, "late").clicked().unwrap();
    assert!(first.take().is_empty());
    assert_eq!(
        second.take(),
        ["clicked@late clicked"],
        "the last duplicate wins"
    );
}

#[test]
fn resolvers_see_exact_descriptions_and_errors_restore_pending_hooks() {
    let builder = load(
        r#"<object class="GtkButton" id="a"><signal name="clicked" handler="first" object="b" swapped="yes"/></object>
           <object class="GtkLabel" id="b"><signal name="notify::label" handler="second" after="yes"/></object>"#,
    );
    let seen = Log::default();
    let sink = seen.clone();
    let refused = builder.connect_signals_full(|description| {
        sink.push(format!(
            "{:?} {} {} after={} swapped={} object={}",
            description.object_id,
            description.signal,
            description.handler,
            description.after,
            description.swapped,
            description.connect_object.is_some()
        ));
        Err(BuilderError::MissingCallback(
            description.handler.to_owned(),
        ))
    });
    assert!(refused.is_err());
    // GTK offers the last object's signals first (gtk-k13 probe), so b's hook is refused first.
    assert_eq!(
        seen.take(),
        ["Some(\"b\") notify::label second after=true swapped=false object=false"]
    );
    let log = Log::default();
    let connections = builder
        .connect_signals_full(|_| Ok(recorder(&log)))
        .expect("restored descriptors connect");
    assert_eq!(connections.len(), 2);
    get::<Button>(&builder, "a").clicked().unwrap();
    get::<Label>(&builder, "b").set_label("changed").unwrap();
    assert_eq!(
        log.take(),
        ["clicked@a clicked", "notify::label@b Notify(\"label\")"]
    );
}

#[test]
fn files_and_object_selections_load_with_owned_diagnostics() {
    let directory = std::path::PathBuf::from("/home/x/.cache/hextk-verify/work-hex-h06");
    std::fs::create_dir_all(&directory).unwrap();
    let missing = directory.join("missing.ui");
    match Builder::new().add_from_file(&missing) {
        Err(BuilderError::FileIo {
            path,
            operation,
            kind,
            ..
        }) => {
            assert_eq!(path, missing);
            assert_eq!(operation, BuilderFileOperation::Open);
            assert_eq!(kind, std::io::ErrorKind::NotFound);
        }
        other => panic!("missing file: {other:?}"),
    }
    assert!(
        Builder::new().add_from_file(&directory).is_err(),
        "directories refuse"
    );
    let invalid = directory.join("invalid-utf8.ui");
    std::fs::write(&invalid, b"<interface>\xff</interface>").unwrap();
    assert!(Builder::new().add_from_file(&invalid).is_err());
    let valid = directory.join("selection.ui");
    std::fs::write(
        &valid,
        ui(r#"<object class="GtkLabel" id="one"/><object class="GtkBox" id="two"><child><object class="GtkLabel" id="inner"/></child></object><object class="GtkButton" id="three"/>"#),
    )
    .unwrap();
    let whole = Builder::new_from_file(&valid).unwrap();
    assert_eq!(whole.get_objects().len(), 4);
    let selected = Builder::new();
    selected
        .add_objects_from_file(&valid, &["two", "absent"])
        .unwrap();
    assert!(selected.get_widget("two").is_some() && selected.get_widget("inner").is_some());
    assert!(selected.get_widget("one").is_none() && selected.get_widget("three").is_none());
    assert!(selected.add_objects_from_file(&valid, &[]).is_err());
    let none = Builder::new();
    none.add_objects_from_string(&std::fs::read_to_string(&valid).unwrap(), &["absent"])
        .unwrap();
    assert!(none.get_objects().is_empty(), "missing ids add nothing");
    let class = BuilderClass::builtin("GtkLabel").unwrap();
    assert_eq!(class.name(), "GtkLabel");
    assert!(Builder::new().get_type_from_name("GtkLabel").is_some());
    assert!(Builder::new().get_type_from_name("GtkNotAClass").is_none());
}

#[test]
fn labels_apply_ordered_properties_and_typed_notify_hooks() {
    let builder = load(
        r#"<object class="GtkLabel" id="l">
             <property name="label">_Open</property>
             <property name="use-underline">True</property>
             <property name="xalign">0.25</property>
             <property name="justify">GTK_JUSTIFY_CENTER</property>
             <property name="ellipsize">end</property>
             <property name="width-chars">5</property>
             <property name="max-width-chars">-1</property>
             <property name="single-line-mode">yes</property>
             <property name="selectable">1</property>
             <signal name="notify::justify" handler="record"/>
             <signal name="notify::ellipsize" handler="record"/>
             <signal name="notify::selectable" handler="record"/>
           </object>"#,
    );
    let label = get::<Label>(&builder, "l");
    assert_eq!(label.text(), "Open");
    assert_eq!(label.xalign(), 0.25);
    assert_eq!(label.justify(), LabelJustification::Center);
    assert_eq!(label.ellipsize(), TextEllipsizeMode::End);
    assert_eq!((label.width_chars(), label.max_width_chars()), (5, -1));
    assert!(label.single_line_mode() && label.selectable());
    let log = Log::default();
    connect(&builder, &log);
    label.set_justify(LabelJustification::Center).unwrap();
    label.set_justify(LabelJustification::Right).unwrap();
    label.set_ellipsize(TextEllipsizeMode::Start).unwrap();
    label.set_xalign(0.5).unwrap();
    assert_eq!(
        log.take(),
        ["notify::justify@l _Open", "notify::ellipsize@l _Open"]
    );
    for (property, value) in [
        ("xalign", "abc"),
        ("xalign", "inf"),
        ("justify", "sideways"),
        ("ellipsize", "PANGO_ELLIPSIZE_NOWHERE"),
        ("width-chars", "-2"),
        ("single-line-mode", "maybe"),
    ] {
        let fresh = Builder::new();
        let xml = ui(&format!(
            r#"<object class="GtkLabel" id="x"><property name="{property}">{value}</property></object>"#
        ));
        assert!(
            fresh.add_from_string(&xml).is_err(),
            "{property}={value} refuses"
        );
        assert!(fresh.get_widget("x").is_none());
    }
    for (spelling, expected) in [
        ("PANGO_ELLIPSIZE_MIDDLE", TextEllipsizeMode::Middle),
        ("1", TextEllipsizeMode::Start),
        ("none", TextEllipsizeMode::None),
    ] {
        let fresh = load(&format!(
            r#"<object class="GtkLabel" id="x"><property name="ellipsize">{spelling}</property></object>"#
        ));
        assert_eq!(
            get::<Label>(&fresh, "x").ellipsize(),
            expected,
            "{spelling}"
        );
    }
}

#[test]
fn buttons_apply_alignment_relief_caption_and_base_policies() {
    let builder = load(
        r#"<object class="GtkButton" id="b">
             <property name="label">_Save</property>
             <property name="use-underline">True</property>
             <property name="xalign">0</property>
             <property name="yalign">1</property>
             <property name="relief">GTK_RELIEF_NONE</property>
             <property name="focus-on-click">False</property>
             <property name="can-default">True</property>
             <property name="receives-default">False</property>
             <property name="no-show-all">True</property>
             <signal name="notify::xalign" handler="record"/>
             <signal name="notify::relief" handler="record"/>
             <signal name="notify::use-underline" handler="record"/>
             <signal name="notify::focus-on-click" handler="record"/>
             <signal name="notify::can-default" handler="record"/>
             <signal name="notify::no-show-all" handler="record"/>
           </object>"#,
    );
    let button = get::<Button>(&builder, "b");
    let alignment = button.alignment_snapshot();
    assert_eq!((alignment.xalign, alignment.yalign), (0.0, 1.0));
    assert_eq!(button.relief(), ButtonRelief::None);
    assert_eq!(button.capture_caption().text, "Save");
    assert!(!button.focus_on_click());
    assert!(button.widget().can_default() && !button.widget().receives_default());
    assert!(button.widget().no_show_all());
    let log = Log::default();
    let connections = connect(&builder, &log);
    button.set_xalign(0.75).unwrap();
    button.set_relief(ButtonRelief::Normal).unwrap();
    button.set_use_underline(false).unwrap();
    button.set_focus_on_click(true).unwrap();
    button.widget().set_can_default(false).unwrap();
    button.widget().set_no_show_all(false).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify::xalign@b X=0.75",
            "notify::relief@b Normal",
            "notify::use-underline@b false",
            "notify::focus-on-click@b true",
            "notify::can-default@b false",
            "notify::no-show-all@b false",
        ]
    );
    for connection in &connections {
        assert!(connection.disconnect());
    }
    button.widget().set_can_default(true).unwrap();
    assert!(
        log.take().is_empty(),
        "every hook disconnected from its own registry"
    );
    for spelling in ["none", "2", "GTK_RELIEF_HALF"] {
        let fresh = load(&format!(
            r#"<object class="GtkButton" id="x"><property name="relief">{spelling}</property></object>"#
        ));
        let expected = if spelling == "GTK_RELIEF_HALF" {
            ButtonRelief::Normal
        } else {
            ButtonRelief::None
        };
        assert_eq!(get::<Button>(&fresh, "x").relief(), expected, "{spelling}");
    }
    assert!(Builder::new()
        .add_from_string(&ui(r#"<object class="GtkButton" id="x"><property name="relief">flat</property></object>"#))
        .is_err());
}

#[test]
fn entries_apply_display_length_progress_input_and_mask_properties() {
    let builder = load(
        r#"<object class="GtkEntry" id="e">
             <property name="text">secret</property>
             <property name="max-length">4</property>
             <property name="placeholder-text"></property>
             <property name="xalign">1</property>
             <property name="width-chars">8</property>
             <property name="has-frame">False</property>
             <property name="progress-fraction">0.5</property>
             <property name="input-purpose">password</property>
             <property name="input-hints">spellcheck|lowercase</property>
             <property name="caps-lock-warning">False</property>
             <property name="activates-default">True</property>
             <property name="visibility">False</property>
             <property name="invisible-char">42</property>
             <signal name="notify::max-length" handler="record"/>
             <signal name="notify::placeholder-text" handler="record"/>
             <signal name="notify::progress-fraction" handler="record"/>
             <signal name="notify::caps-lock-warning" handler="record"/>
             <signal name="notify::activates-default" handler="record"/>
             <signal name="notify::visibility" handler="record"/>
             <signal name="delete-from-cursor" handler="record"/>
           </object>"#,
    );
    let entry = get::<Entry>(&builder, "e");
    assert_eq!(
        entry.get_text().unwrap(),
        "secr",
        "max-length applies after text in source order"
    );
    assert_eq!(entry.get_max_length().unwrap(), 4);
    assert_eq!(
        entry.placeholder_text().as_deref(),
        Some(""),
        "empty differs from omitted"
    );
    assert_eq!(entry.alignment(), 1.0);
    assert_eq!(entry.width_chars(), 8);
    assert!(!entry.has_frame());
    assert_eq!(entry.get_progress_fraction(), 0.5);
    assert!(!entry.get_caps_lock_warning() && entry.activates_default());
    assert!(!entry.get_visibility());
    assert_eq!(entry.get_invisible_char(), '*');
    let log = Log::default();
    connect(&builder, &log);
    entry.set_max_length(2).unwrap();
    entry.set_progress_fraction(0.75).unwrap();
    entry.set_caps_lock_warning(true);
    entry.set_activates_default(false);
    entry.set_visibility(true);
    let names: Vec<String> = log
        .take()
        .into_iter()
        .map(|entry| entry.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "notify::max-length@e",
            "notify::progress-fraction@e",
            "notify::caps-lock-warning@e",
            "notify::activates-default@e",
            "notify::visibility@e",
        ]
    );
    for (property, value) in [
        ("max-length", "65536"),
        ("max-length", "-1"),
        ("progress-fraction", "NaN"),
        ("input-purpose", "telepathy"),
        ("width-chars", "-2"),
        ("caps-lock-warning", "2"),
    ] {
        let xml = ui(&format!(
            r#"<object class="GtkEntry" id="x"><property name="{property}">{value}</property></object>"#
        ));
        assert!(
            Builder::new().add_from_string(&xml).is_err(),
            "{property}={value}"
        );
    }
    let maximum = load(
        r#"<object class="GtkEntry" id="x"><property name="max-length">65535</property></object>"#,
    );
    assert_eq!(get::<Entry>(&maximum, "x").get_max_length().unwrap(), 65535);
}

#[test]
fn toggles_switches_progress_separators_and_radio_groups_construct_concretely() {
    let builder = load(
        r#"<object class="GtkCheckButton" id="check"><property name="active">True</property><property name="inconsistent">True</property><property name="draw-indicator">False</property></object>
           <object class="GtkSwitch" id="switch"><property name="active">True</property><signal name="notify::active" handler="record"/></object>
           <object class="GtkProgressBar" id="progress"><property name="fraction">0.25</property><property name="text">x</property><property name="show-text">True</property><property name="inverted">True</property><property name="ellipsize">middle</property><signal name="notify::fraction" handler="record"/></object>
           <object class="GtkSeparator" id="sep"><property name="orientation">vertical</property></object>
           <object class="GtkRadioButton" id="r1"><property name="group">r3</property><signal name="toggled" handler="record"/></object>
           <object class="GtkRadioButton" id="r2"><property name="group">r1</property><property name="active">True</property></object>
           <object class="GtkRadioButton" id="r3"/>"#,
    );
    let check = get::<CheckButton>(&builder, "check");
    assert!(check.is_active());
    assert!(check.presentation().inconsistent && !check.presentation().draw_indicator);
    assert!(get::<Switch>(&builder, "switch").is_active());
    let progress = get::<ProgressBar>(&builder, "progress");
    assert_eq!(progress.fraction(), 0.25);
    assert!(progress.show_text() && progress.inverted());
    assert_eq!(
        get::<Separator>(&builder, "sep").orientation(),
        hex_toolkit::box_layout::BoxOrientation::Vertical
    );
    let r2 = get::<RadioButton>(&builder, "r2");
    let r1 = get::<RadioButton>(&builder, "r1");
    let r3 = get::<RadioButton>(&builder, "r3");
    assert_eq!(
        r2.members().unwrap().len(),
        1,
        "the deferred forward join of r1 leaves r2 alone, as GTK's delayed group property"
    );
    assert_eq!(r1.members().unwrap().len(), 2);
    assert_eq!(r3.members().unwrap().len(), 2);
    assert!(r2.is_active(), "a lone radio button is active");
    assert!(
        r1.is_active() != r3.is_active(),
        "exactly one of the joined pair is active"
    );
    let log = Log::default();
    connect(&builder, &log);
    get::<Switch>(&builder, "switch").set_active(false).unwrap();
    progress.set_fraction(0.5).unwrap();
    if r1.is_active() {
        r3.set_active(true).unwrap();
    } else {
        r1.set_active(true).unwrap();
    }
    let names: Vec<String> = log
        .take()
        .into_iter()
        .map(|entry| entry.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "notify::active@switch",
            "notify::fraction@progress",
            "toggled@r1"
        ]
    );
    for bad in [
        r#"<object class="GtkProgressBar" id="x"><property name="fraction">inf</property></object>"#,
        r#"<object class="GtkRadioButton" id="x"><property name="group">nowhere</property></object>"#,
        r#"<object class="GtkRadioButton" id="x"><property name="group">l</property></object><object class="GtkLabel" id="l"/>"#,
        r#"<object class="GtkSeparator" id="x"><property name="orientation">diagonal</property></object>"#,
    ] {
        let fresh = Builder::new();
        assert!(fresh.add_from_string(&ui(bad)).is_err(), "{bad}");
        assert!(fresh.get_objects().is_empty());
    }
}

#[test]
fn containers_admit_typed_children_and_validated_packing() {
    let builder = load(
        r#"<object class="GtkFixed" id="fixed"><property name="border-width">3</property>
             <child><object class="GtkLabel" id="placed"/><packing><property name="x">-4</property><property name="y">9</property></packing></child></object>
           <object class="GtkOverlay" id="overlay">
             <child><object class="GtkLabel" id="main"/></child>
             <child type="overlay"><object class="GtkLabel" id="top"/><packing><property name="pass-through">True</property></packing></child></object>
           <object class="GtkEventBox" id="events"><property name="visible-window">False</property><property name="above-child">True</property><child><object class="GtkLabel"/></child></object>
           <object class="GtkDrawingArea" id="canvas"><property name="width-request">40</property><property name="height-request">30</property></object>
           <object class="GtkBox" id="box"><child type="center"><object class="GtkLabel" id="middle"/></child><child><object class="GtkLabel" id="side"/><packing><property name="expand">True</property><property name="padding">2</property></packing></child></object>
           <object class="GtkExpander" id="expander"><property name="expanded">True</property><property name="spacing">6</property><child><object class="GtkLabel" id="content"/></child><child type="label"><object class="GtkLabel" id="title"/></child></object>
           <object class="GtkSpinner" id="spinner"><property name="active">True</property></object>"#,
    );
    let fixed = get::<Fixed>(&builder, "fixed");
    assert_eq!(fixed.border_width(), 3);
    let placed = fixed.children();
    assert_eq!(placed.len(), 1);
    let id = fixed.child_id(&placed[0]).unwrap();
    assert_eq!(fixed.child_position(id).unwrap(), (-4, 9));
    let overlay = get::<Overlay>(&builder, "overlay");
    let stack = overlay.snapshot();
    assert!(
        stack
            .main()
            .unwrap()
            .object
            .shares_object_with(&builder.get_widget("main").unwrap())
    );
    assert_eq!(stack.overlays().len(), 1);
    assert!(stack.overlays()[0].pass_through);
    let events = get::<EventBox>(&builder, "events");
    assert!(!events.visible_window() && events.above_child());
    assert!(events.child().is_some());
    let canvas = get::<DrawingArea>(&builder, "canvas");
    let request = canvas.widget().size_request();
    assert_eq!((request.width(), request.height()), (Some(40), Some(30)));
    let row = get::<WidgetBox>(&builder, "box");
    assert!(
        row.center_widget()
            .unwrap()
            .shares_object_with(&builder.get_widget("middle").unwrap())
    );
    let expander = get::<Expander>(&builder, "expander");
    assert!(expander.expanded());
    assert_eq!(expander.spacing(), 6);
    assert!(
        expander
            .label_widget()
            .unwrap()
            .shares_object_with(&builder.get_widget("title").unwrap())
    );
    assert!(get::<Spinner>(&builder, "spinner").active_property());
    for bad in [
        r#"<object class="GtkFixed" id="f"><child><object class="GtkLabel"/><packing><property name="x">a</property></packing></child></object>"#,
        r#"<object class="GtkOverlay" id="o"><child type="sideways"><object class="GtkLabel"/></child></object>"#,
        r#"<object class="GtkEventBox" id="e"><child><object class="GtkLabel"/></child><child><object class="GtkLabel"/></child></object>"#,
        r#"<object class="GtkExpander" id="x"><child type="label"><object class="GtkLabel"/></child><child type="label"><object class="GtkLabel"/></child></object>"#,
        r#"<object class="GtkBox" id="b"><child type="unknown"><object class="GtkLabel"/></child></object>"#,
        r#"<object class="GtkDrawingArea" id="d"><property name="width-request">-2</property></object>"#,
        r#"<object class="GtkSpinner" id="s"><child><object class="GtkLabel"/></child></object>"#,
    ] {
        let fresh = Builder::new();
        assert!(fresh.add_from_string(&ui(bad)).is_err(), "{bad}");
        assert!(fresh.get_objects().is_empty(), "{bad} publishes nothing");
    }
}

#[test]
fn windows_and_header_bars_build_titlebars_with_ordered_policies_and_hooks() {
    let builder = load(
        r#"<object class="GtkWindow" id="win">
             <property name="title">Editor</property>
             <property name="default-width">320</property>
             <property name="default-height">0</property>
             <property name="resizable">False</property>
             <property name="deletable">False</property>
             <property name="accept-focus">False</property>
             <signal name="notify::title" handler="record"/>
             <signal name="notify::resizable" handler="record"/>
             <child><object class="GtkLabel" id="content"/></child>
             <child type="titlebar"><object class="GtkHeaderBar" id="bar">
               <property name="title">Bar</property>
               <property name="subtitle">Sub</property>
               <property name="show-close-button">True</property>
               <property name="decoration-layout">menu:close</property>
               <signal name="notify::subtitle" handler="record"/>
               <child><object class="GtkButton" id="end1"/><packing><property name="pack-type">end</property></packing></child>
               <child><object class="GtkButton" id="start1"/></child>
               <child><object class="GtkButton" id="start0"/><packing><property name="position">0</property></packing></child>
             </object></child>
           </object>"#,
    );
    let window = get::<Window>(&builder, "win");
    assert!(
        window
            .child()
            .unwrap()
            .shares_object_with(&builder.get_widget("content").unwrap())
    );
    assert!(
        window
            .titlebar()
            .unwrap()
            .shares_object_with(&builder.get_widget("bar").unwrap())
    );
    assert!(!window.resizable() && !window.deletable() && !window.accept_focus());
    let size = window.default_size();
    assert_eq!(
        (size.width, size.height),
        (320, 1),
        "zero normalizes to one"
    );
    let bar = get::<HeaderBar>(&builder, "bar");
    assert_eq!(bar.subtitle().as_deref(), Some("Sub"));
    assert!(bar.show_close_button());
    assert_eq!(bar.decoration_layout().as_deref(), Some("menu:close"));
    assert_eq!(
        window.title().as_deref(),
        Some("Bar"),
        "the admitted header bar title is adopted"
    );
    let log = Log::default();
    connect(&builder, &log);
    window.set_resizable(true);
    bar.set_subtitle(Some("Other")).unwrap();
    bar.set_subtitle(Some("Other")).unwrap();
    let names: Vec<String> = log
        .take()
        .into_iter()
        .map(|entry| entry.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "notify::resizable@win",
            "notify::subtitle@bar",
            "notify::subtitle@bar"
        ],
        "GTK notifies subtitle on every write"
    );
    for bad in [
        r#"<object class="GtkWindow" id="w"><child><object class="GtkLabel"/></child><child><object class="GtkLabel"/></child></object>"#,
        r#"<object class="GtkWindow" id="w"><child type="titlebar"><object class="GtkLabel"/></child><child type="titlebar"><object class="GtkLabel"/></child></object>"#,
        r#"<object class="GtkWindow" id="w"><child><object class="GtkLabel"/><packing><property name="x">1</property></packing></child></object>"#,
        r#"<object class="GtkWindow" id="w"><property name="default-width">-5</property></object>"#,
        r#"<object class="GtkHeaderBar" id="h"><child><object class="GtkLabel"/><packing><property name="pack-type">middle</property></packing></child></object>"#,
    ] {
        let fresh = Builder::new();
        assert!(fresh.add_from_string(&ui(bad)).is_err(), "{bad}");
        assert!(fresh.get_objects().is_empty());
    }
}

#[test]
fn notebooks_level_bars_and_link_buttons_finalize_before_publication() {
    let builder = load(
        r#"<object class="GtkNotebook" id="book">
             <child><object class="GtkLabel" id="page1"><property name="visible">True</property></object></child>
             <child type="tab"><object class="GtkLabel" id="tab1"><property name="label">One</property></object></child>
             <child><object class="GtkLabel" id="page2"><property name="visible">True</property></object><packing><property name="tab-label">Two</property><property name="tab-expand">True</property></packing></child>
             <signal name="switch-page" handler="record"/>
           </object>
           <object class="GtkLevelBar" id="level">
             <property name="min-value">0</property><property name="max-value">10</property><property name="value">4</property>
             <offsets><offset name="low" value="2"/><offset name="high" value="8"/></offsets>
             <signal name="offset-changed::high" handler="record"/>
           </object>
           <object class="GtkLinkButton" id="link"><property name="uri">https://example.org/</property><property name="label">Site</property><property name="visited">True</property></object>"#,
    );
    let book = get::<Notebook>(&builder, "book");
    assert_eq!(book.n_pages(), 2);
    let level = get::<LevelBar>(&builder, "level");
    assert_eq!(
        (level.min_value(), level.max_value(), level.value()),
        (0.0, 10.0, 4.0)
    );
    let offsets: Vec<_> = level
        .offsets()
        .into_iter()
        .map(|offset| {
            (
                offset.name.as_deref().unwrap_or_default().to_owned(),
                offset.value,
            )
        })
        .collect();
    assert!(
        offsets.contains(&("low".to_owned(), 2.0)) && offsets.contains(&("high".to_owned(), 8.0))
    );
    let link = get::<hex_toolkit::link_button::LinkButton>(&builder, "link");
    assert_eq!(&*link.get_uri(), "https://example.org/");
    assert!(link.get_visited());
    let log = Log::default();
    connect(&builder, &log);
    let target = if book.current_page() == 0 { 1 } else { 0 };
    book.set_current_page(target).unwrap();
    level.add_offset_value(Some("low"), 3.0).unwrap();
    level.add_offset_value(Some("high"), 9.0).unwrap();
    let names: Vec<String> = log
        .take()
        .into_iter()
        .map(|entry| entry.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["switch-page@book", "offset-changed::high@level"]);
    for bad in [
        r#"<object class="GtkLevelBar" id="x"><offsets><offset name="a" value="NaN"/></offsets></object>"#,
        r#"<object class="GtkLevelBar" id="x"><property name="value">-1</property></object>"#,
        r#"<object class="GtkNotebook" id="x"><child type="tab"><object class="GtkLabel"/></child></object>"#,
    ] {
        let fresh = Builder::new();
        assert!(fresh.add_from_string(&ui(bad)).is_err(), "{bad}");
        assert!(fresh.get_objects().is_empty());
    }
}
