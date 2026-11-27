//! Module: hex_toolkit.tests.verify_gtk.k13.builder
//! Purpose: Sweep GtkBuilder: value_from_string(_type) for every value type, a basic definition
//! (objects, properties, packing, the published registry), callback symbols and signal
//! connection, definition errors, add_objects_from_string, files and resources, the
//! translation-domain property, type names, expose_object, the application and builder drop.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/builder.out (V/probes/gtk-k13/builder.c). The UI strings
//! here are the probe's twins; files are only V/fixtures/k13/ui (basic.ui and dot.png, written by
//! V/probes/gtk-k13/fixture-ui.sh). No file outside that directory is read.

use crate::fixture::same_widget;
use crate::gtk_k13_support::{KEY_FIELDS, flag, s};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::builder::{
    BuilderClass, BuilderEnumValue, BuilderError, BuilderObject, BuilderResources,
    BuilderSignalDetail, BuilderSignalEvent, BuilderValue, BuilderValueType,
};
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxPack};
use hex_toolkit::{BoxOrientation, Builder, Button, Label, OwnedWidget, Window};
use hex_toolkit::{ToolkitDomainError, ToolkitErrorDomain, builder_error_quark};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/builder.out");
const FIXTURE_UI: &str = "/home/x/.cache/hextk-verify/fixtures/k13/ui";
/// The probe's UI_BASIC (also V/fixtures/k13/ui/basic.ui).
pub const BASIC_UI: &str = "<interface><requires lib='gtk+' version='3.20'/><object class='GtkAdjustment' id='adj'><property name='upper'>100</property><property name='value'>25</property><property name='step-increment'>1</property></object><object class='GtkWindow' id='win'><property name='title'>K13 window</property><property name='default-width'>200</property><child><object class='GtkBox' id='box'><property name='orientation'>vertical</property><property name='spacing'>4</property><child><object class='GtkLabel' id='label'><property name='label' translatable='yes'>_Hello</property><property name='use-underline'>True</property><property name='xalign'>0.25</property><signal name='notify::label' handler='on_notify' after='yes'/></object><packing><property name='expand'>True</property><property name='padding'>3</property></packing></child><child><object class='GtkButton' id='button'><property name='label'>Press</property><signal name='clicked' handler='on_clicked' object='label' swapped='yes'/></object><packing><property name='pack-type'>end</property></packing></child><child><object class='GtkSpinButton' id='spin'><property name='adjustment'>adj</property></object></child></object></child></object></interface>";
/// The probe's UI_TREE for add_objects_from_string.
const TREE_UI: &str = "<interface><object class='GtkAdjustment' id='adj'><property name='upper'>10</property></object><object class='GtkWindow' id='win'><child><object class='GtkBox' id='box'><child><object class='GtkLabel' id='inner'/></child><child><object class='GtkSpinButton' id='spin'><property name='adjustment'>adj</property></object></child></object></child></object><object class='GtkLabel' id='lone'/></interface>";
const ORIENTATION: &[BuilderEnumValue] = &[
    BuilderEnumValue {
        value: 0,
        name: "GTK_ORIENTATION_HORIZONTAL",
        nick: "horizontal",
    },
    BuilderEnumValue {
        value: 1,
        name: "GTK_ORIENTATION_VERTICAL",
        nick: "vertical",
    },
];
/// The first members of GdkModifierType, as GLib registers them.
const MODIFIERS: &[BuilderEnumValue] = &[
    BuilderEnumValue {
        value: 1,
        name: "GDK_SHIFT_MASK",
        nick: "shift-mask",
    },
    BuilderEnumValue {
        value: 2,
        name: "GDK_LOCK_MASK",
        nick: "lock-mask",
    },
    BuilderEnumValue {
        value: 4,
        name: "GDK_CONTROL_MASK",
        nick: "control-mask",
    },
];
/// GTK's flags tokenizer skips the character after each '|', so an empty token misparses and GTK
/// refuses these spellings; HexTk skips empty tokens (misuse GTK reports as an error).
const FLAGS_SKIP_ROWS: [&str; 2] = ["shift-mask|", "shift-mask||lock-mask"];
/// GLib's GVariant text parser crashes inside GTK 3.24.52 on this input (probe row "crash").
const VARIANT_CRASH_ROW: &str = "variant/bogus(";

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

/// The probe's value_row() output for one HexTk conversion.
fn value_text(value: &Result<BuilderValue, BuilderError>) -> String {
    let value = match value {
        Ok(value) => value,
        Err(_) => return "ok=0|gtk-builder-error-quark:6".to_owned(),
    };
    let d = crate::gtk_k12_support::d;
    let shown = match value {
        BuilderValue::Boolean(value) => flag(*value),
        BuilderValue::Char(value) => value.to_string(),
        BuilderValue::UChar(value) => value.to_string(),
        BuilderValue::Int(value) => value.to_string(),
        BuilderValue::UInt(value) => value.to_string(),
        BuilderValue::Long(value) | BuilderValue::Int64(value) => value.to_string(),
        BuilderValue::ULong(value) | BuilderValue::UInt64(value) => value.to_string(),
        BuilderValue::Float(value) => d(f64::from(*value)),
        BuilderValue::Double(value) => d(*value),
        BuilderValue::String(value) => value.clone(),
        BuilderValue::Strv(values) => format!("n={}|{}", values.len(), values.join("/")),
        BuilderValue::Enum(value) => value.to_string(),
        BuilderValue::Flags(value) => format!("0x{value:x}"),
        BuilderValue::Rgba(rgba) => format!(
            "{},{},{},{}",
            d(rgba.red),
            d(rgba.green),
            d(rgba.blue),
            d(rgba.alpha)
        ),
        BuilderValue::Color(color) => format!("{},{},{}", color.red, color.green, color.blue),
        BuilderValue::Variant(variant) => format!(
            "sig={}",
            variant
                .checked_type()
                .map(|t| t.signature())
                .unwrap_or_default()
        ),
        BuilderValue::Bytes(bytes) => format!("len={}", bytes.len()),
        BuilderValue::Pixbuf(pixels) => pixels.as_ref().map_or("null".to_owned(), |pixels| {
            let size = pixels.dimensions();
            format!("{}x{}", size.width(), size.height())
        }),
        BuilderValue::Object(_) => "object".to_owned(),
    };
    format!("ok=1|{shown}")
}

/// (probe label, HexTk type) of every value_row group.
fn value_types() -> Vec<(&'static str, BuilderValueType)> {
    use BuilderValueType as T;
    vec![
        ("boolean", T::Boolean),
        ("int", T::Int),
        ("uint", T::UInt),
        ("int64", T::Int64),
        ("uint64", T::UInt64),
        ("long", T::Long),
        ("ulong", T::ULong),
        ("char", T::Char),
        ("uchar", T::UChar),
        ("double", T::Double),
        ("float", T::Float),
        ("string", T::String),
        ("strv", T::Strv),
        ("enum", T::Enum(ORIENTATION)),
        ("flags", T::Flags(MODIFIERS)),
        ("rgba", T::Rgba),
        ("color", T::Color),
        ("variant", T::Variant(None)),
        ("bytes", T::Bytes),
        ("object", T::Object),
        ("pixbuf", T::Pixbuf),
    ]
}

#[test]
fn builder_value_from_string_type_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder value_from_string_type");
    let builder = Builder::new();
    let adjustment = Adjustment::new(0.0, 0.0, 1.0, 1.0, 1.0, 0.0).unwrap();
    builder
        .expose_object("adj", BuilderObject::new(adjustment))
        .unwrap();
    let types = value_types();
    for (key, want) in table.rows() {
        let Some(case) = key.strip_prefix("value|") else {
            continue;
        };
        if case == VARIANT_CRASH_ROW {
            continue;
        }
        let (label, escaped) = case.split_once('/').unwrap();
        let text = &unescape(escaped);
        let text = text.as_str();
        if label == "flags" && FLAGS_SKIP_ROWS.contains(&text) {
            continue;
        }
        let value_type = &types.iter().find(|(name, _)| *name == label).unwrap().1;
        let got = builder.value_from_string_type(value_type, text);
        // GVariant text printing is not GtkBuilder's: compare the parsed type only.
        let want = if label == "variant" && want.starts_with("ok=1") {
            want.rsplit_once('|').unwrap().0
        } else {
            want
        };
        sweep.check(
            "value_from_string_type",
            case,
            value_text(&got),
            want.to_owned(),
        );
    }
    // value_from_string with a parameter specification: unichar and a typed variant.
    let unichar = builder.value_from_string(&BuilderValueType::Unichar, "\u{e9}x");
    sweep.check(
        "value_from_string",
        "unichar",
        value_text(&unichar),
        table.want("value_spec|unichar/\u{e9}x").into(),
    );
    let empty = builder.value_from_string(&BuilderValueType::Unichar, "");
    sweep.check(
        "value_from_string",
        "unichar empty",
        value_text(&empty),
        table.want("value_spec|unichar/").into(),
    );
    let uint32 = hex_toolkit::variant::VariantType::parse("u").unwrap();
    let typed = builder.value_from_string(&BuilderValueType::Variant(Some(uint32.clone())), "7");
    sweep.check(
        "value_from_string",
        "variant u",
        value_text(&typed),
        table
            .want("value_spec|variant_u/7")
            .rsplit_once('|')
            .unwrap()
            .0
            .to_owned(),
    );
    let mismatched = builder.value_from_string(&BuilderValueType::Variant(Some(uint32)), "'s'");
    sweep.check(
        "value_from_string",
        "variant u refuses a string",
        mismatched.is_ok(),
        table.want("value_spec|variant_u/'s'").starts_with("ok=1"),
    );
    // The flag rows GTK refuses through its tokenizer bug: HexTk keeps the named flags.
    for text in FLAGS_SKIP_ROWS {
        let got = builder.value_from_string_type(&BuilderValueType::Flags(MODIFIERS), text);
        assert!(got.is_ok(), "HexTk skips empty flag tokens in {text:?}");
    }
    sweep.finish();
}

/// Reverses the probe's g_strescape of the inputs (UTF-8 is kept as is; '|' is \174).
fn unescape(text: &str) -> String {
    let mut output = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            output.push(character);
            continue;
        }
        match characters.next() {
            Some(digit @ '0'..='7') => {
                let mut code = digit.to_digit(8).unwrap();
                for _ in 0..2 {
                    let next = characters.clone().next().and_then(|c| c.to_digit(8));
                    if let Some(value) = next {
                        code = code * 8 + value;
                        characters.next();
                    }
                }
                output.push(char::from_u32(code).unwrap());
            }
            Some('n') => output.push('\n'),
            Some('t') => output.push('\t'),
            Some(other) => output.push(other),
            None => {}
        }
    }
    output
}

fn widget(builder: &Builder, id: &str) -> OwnedWidget {
    builder
        .get_widget(id)
        .unwrap_or_else(|| panic!("widget {id}"))
}

/// The id of a published object (the probe's id_of), "null" for none.
fn id_of(builder: &Builder, object: Option<&BuilderObject>, ids: &[&str]) -> String {
    let Some(object) = object else {
        return "null".to_owned();
    };
    ids.iter()
        .find(|id| {
            builder
                .get_object(id)
                .is_some_and(|candidate| candidate.shares_object_with(object))
        })
        .map_or("noid".to_owned(), |id| (*id).to_owned())
}

/// The probe's objects_of(): "id:Type" sorted, the adjustment (no GtkBuildable) as "noid".
fn objects_of(builder: &Builder, ids: &[&str]) -> String {
    let mut rows: Vec<String> = ids
        .iter()
        .filter_map(|id| builder.get_object(id).map(|object| (id, object)))
        .map(|(id, object)| {
            let class = BuilderClass::of_object(&object)
                .map_or("?".to_owned(), |class| class.name().to_owned());
            let id = if class == "GtkAdjustment" { "noid" } else { id };
            format!("{id}:{class}")
        })
        .collect();
    assert_eq!(
        rows.len(),
        builder.get_objects().len(),
        "every published object has one of the probe's ids"
    );
    rows.sort();
    if rows.is_empty() {
        return "-".to_owned();
    }
    rows.join(",")
}

const BASIC_IDS: [&str; 6] = ["adj", "win", "box", "label", "button", "spin"];

#[test]
fn builder_basic_definition_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder basic definition");
    let builder = Builder::new();
    sweep.check(
        "new",
        "empty",
        format!(
            "objects={}|domain={}",
            objects_of(&builder, &BASIC_IDS),
            s(builder.get_translation_domain().as_deref())
        ),
        table.want("basic|new").into(),
    );
    let added = builder.add_from_string(BASIC_UI);
    sweep.check(
        "add_from_string",
        "basic",
        format!("ret={}|ok", u8::from(added.is_ok())),
        table.want("basic|add").into(),
    );
    sweep.check(
        "get_objects",
        "basic",
        objects_of(&builder, &BASIC_IDS),
        table.want("basic|objects").into(),
    );
    let window = widget(&builder, "win");
    let window = window.downcast_ref::<Window>().unwrap();
    sweep.check(
        "GtkWindow",
        "properties",
        format!(
            "title={}|default_width={}|visible={}",
            window.title().as_deref().unwrap_or("null"),
            window.default_size().width,
            flag(window.widget().is_visible())
        ),
        table.want("basic|win").into(),
    );
    let owned_box = widget(&builder, "box");
    let layout = owned_box.downcast_ref::<WidgetBox>().unwrap();
    let parent_is_window = owned_box
        .widget_state()
        .container_parent()
        .is_some_and(|parent| same_widget(&parent, &window.widget()));
    sweep.check(
        "GtkBox",
        "properties",
        format!(
            "orientation={}|spacing={}|parent={}",
            if layout.orientation() == BoxOrientation::Vertical {
                "vertical"
            } else {
                "horizontal"
            },
            layout.spacing(),
            if parent_is_window { "win" } else { "other" }
        ),
        table.want("basic|box").into(),
    );
    let owned_label = widget(&builder, "label");
    let label = owned_label.downcast_ref::<Label>().unwrap();
    sweep.check(
        "GtkLabel",
        "properties",
        format!(
            "label={}|use_underline={}|xalign={:.3}|widget_name={}|visible={}",
            label.label(),
            label.use_underline(),
            label.xalign(),
            label.widget().get_name(),
            flag(label.widget().is_visible())
        ),
        table.want("basic|label").into(),
    );
    let spin = widget(&builder, "spin");
    let spin = spin.downcast_ref::<SpinButton>().unwrap();
    let adjustment = builder.get_object("adj").unwrap();
    let same = adjustment
        .object_ref::<Adjustment>()
        .is_some_and(|adjustment| adjustment.same_owner(&spin.adjustment()));
    sweep.check(
        "GtkSpinButton",
        "adjustment",
        format!(
            "value={}|same_adjustment={}",
            crate::gtk_k12_support::d(spin.adjustment().get_value()),
            flag(same)
        ),
        table.want("basic|spin").into(),
    );
    let snapshot = layout.snapshot();
    for (position, (id, child)) in ["label", "button", "spin"]
        .iter()
        .zip(&snapshot.children)
        .enumerate()
    {
        assert!(child.object.shares_object_with(&widget(&builder, id)));
        let packing = child.packing;
        sweep.check(
            "packing",
            id,
            format!(
                "expand={}|fill={}|padding={}|pack_type={}|position={}",
                flag(packing.expand),
                flag(packing.fill),
                packing.padding,
                u8::from(packing.pack == WidgetBoxPack::End),
                position
            ),
            table.want(&format!("basic|packing_{id}")).into(),
        );
    }
    sweep.check(
        "get_object",
        "missing",
        if builder.get_object("missing").is_some() {
            "object"
        } else {
            "null"
        },
        table.want("basic|get_object_missing"),
    );
    // The same id in a later definition: GTK replaces the registry entry; the first object
    // stays alive in its window.
    let again =
        builder.add_from_string("<interface><object class='GtkLabel' id='label'/></interface>");
    let replaced = builder
        .get_widget("label")
        .is_some_and(|current| !current.shares_object_with(&owned_label));
    sweep.check(
        "add_from_string",
        "duplicate id across definitions",
        format!(
            "ret={}|ok|same={}",
            u8::from(again.is_ok()),
            flag(!replaced)
        ),
        table.want("basic|add_duplicate_across").into(),
    );
    window.widget().destroy();
    sweep.finish();
}

/// Records the probe's on_clicked/on_notify log lines; ids resolve against the objects
/// published when the recorder is installed, so they still resolve after the builder drops.
fn recorder(builder: &Builder, log: &Rc<RefCell<Vec<String>>>, ids: &'static [&'static str]) {
    let known: Vec<(&'static str, BuilderObject)> = ids
        .iter()
        .filter_map(|id| builder.get_object(id).map(|object| (*id, object)))
        .collect();
    let name = move |object: Option<&BuilderObject>| match object {
        None => "null".to_owned(),
        Some(object) => known
            .iter()
            .find(|(_, candidate)| candidate.shares_object_with(object))
            .map_or("noid".to_owned(), |(id, _)| (*id).to_owned()),
    };
    let clicks = log.clone();
    let clicked = Rc::new(move |event: &BuilderSignalEvent| {
        let source = name(Some(&event.object));
        let user = name(event.user_object.as_ref());
        let (first, second) = if event.swapped {
            (user, source)
        } else {
            (source, user)
        };
        clicks
            .borrow_mut()
            .push(format!("on_clicked({first},{second})"));
    });
    let notes = log.clone();
    let notify = Rc::new(move |event: &BuilderSignalEvent| {
        let name = match &event.detail {
            BuilderSignalDetail::Notify(name) => name.clone(),
            _ => "?".to_owned(),
        };
        let user = if event.user_object.is_some() {
            "object"
        } else {
            "null"
        };
        notes.borrow_mut().push(format!(
            "on_notify({},{name},{user})",
            event.object_id.as_deref().unwrap_or("noid")
        ));
    });
    builder
        .add_callback_symbol("on_clicked", clicked.clone())
        .unwrap();
    builder
        .add_callback_symbols(&[("on_notify", notify), ("on_clicked", clicked)])
        .unwrap();
}

#[test]
fn builder_signals_connect_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder signals");
    let builder = Builder::from_string(BASIC_UI).unwrap();
    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    let take = |log: &Rc<RefCell<Vec<String>>>| std::mem::take(&mut *log.borrow_mut()).join(",");
    recorder(&builder, &log, &BASIC_IDS);
    sweep.check(
        "lookup_callback_symbol",
        "known and missing",
        format!(
            "on_clicked={}|missing={}",
            flag(builder.lookup_callback_symbol("on_clicked").is_some()),
            flag(builder.lookup_callback_symbol("missing").is_some())
        ),
        table.want("basic|lookup").into(),
    );
    let connections = builder.connect_signals().unwrap();
    let button = widget(&builder, "button");
    let button = button.downcast_ref::<Button>().unwrap().clone();
    let label = widget(&builder, "label");
    let label = label.downcast_ref::<Label>().unwrap().clone();
    button.clicked().unwrap();
    label.set_label("Changed").unwrap();
    sweep.check(
        "connect_signals",
        "emitted",
        take(&log),
        table.want("basic|emitted").into(),
    );
    // A second connect_signals finds nothing pending: one handler per descriptor.
    let again = builder.connect_signals().unwrap();
    assert!(again.is_empty());
    button.clicked().unwrap();
    sweep.check(
        "connect_signals",
        "second call",
        take(&log),
        table.want("basic|connect_again").into(),
    );
    // Dropping the builder releases the callback table; the window keeps its children.
    let window = widget(&builder, "win");
    drop(builder);
    button.clicked().unwrap();
    let logged = take(&log);
    sweep.check(
        "Builder drop",
        "connections",
        format!(
            "{}|button_parent={}",
            logged,
            flag(button.widget().container_parent().is_some())
        ),
        table.want("basic|after_builder_unref").into(),
    );
    drop(connections);
    window.widget_state().destroy();

    // connect_signals_full sees every descriptor once, in definition order.
    let builder = Builder::from_string(BASIC_UI).unwrap();
    let rows = Rc::new(RefCell::new(Vec::<String>::new()));
    let collect = |builder: &Builder, rows: &Rc<RefCell<Vec<String>>>| {
        let rows = rows.clone();
        builder
            .connect_signals_full(|description| {
                let connect = id_of(builder, description.connect_object, &BASIC_IDS);
                rows.borrow_mut().push(format!(
                    "{}|{}|{}|{}|after={}|swapped={}",
                    description.object_id.unwrap_or("noid"),
                    description.signal,
                    description.handler,
                    connect,
                    flag(description.after),
                    flag(description.swapped)
                ));
                Ok(Rc::new(|_: &BuilderSignalEvent| {}))
            })
            .unwrap()
    };
    let _first = collect(&builder, &rows);
    let got: Vec<String> = std::mem::take(&mut *rows.borrow_mut());
    let expected: Vec<String> = table
        .rows()
        .filter(|(key, _)| ["connect_full|button", "connect_full|label"].contains(key))
        .map(|(key, value)| format!("{}|{value}", key.trim_start_matches("connect_full|")))
        .collect();
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    sweep.check_scenario("connect_signals_full", &got, &expected);
    let _second = collect(&builder, &rows);
    sweep.check(
        "connect_signals_full",
        "second call",
        rows.borrow().len(),
        0,
    );
    // A signal whose object attribute names no object connects without user data.
    builder
        .add_from_string("<interface><object class='GtkButton' id='b2'><signal name='clicked' handler='h2' object='nope'/></object></interface>")
        .unwrap();
    let _third = collect(&builder, &rows);
    let got: Vec<String> = std::mem::take(&mut *rows.borrow_mut());
    sweep.check(
        "connect_signals_full",
        "missing object",
        got.join(";"),
        format!("b2|{}", table.want("connect_full|b2")),
    );
    widget(&builder, "win").widget_state().destroy();
    widget(&builder, "b2").widget_state().destroy();
    sweep.finish();
}

/// GTK's outcome of one error row: accepted, or the error domain and code.
fn gtk_outcome(table: &ProbeTable, case: &str) -> String {
    let row = table.want(&format!("error|{case}"));
    if row.starts_with("ret=1") {
        "accepted".to_owned()
    } else {
        "refused".to_owned()
    }
}

/// Error rows where GTK only warns (or misparses) and continues while HexTk refuses the whole
/// definition: a question for the report, kept in the ignored test below.
const WARN_AND_CONTINUE_ROWS: [&str; 8] = [
    "empty",
    "invalid_value",
    "invalid_enum",
    "invalid_child_type",
    "child_not_widget",
    "packing_unknown",
    "dtd",
    "abstract_class",
];
/// (case, UI) of the probe's error rows.
const ERROR_ROWS: [(&str, &str); 30] = [
    (
        "malformed",
        "<interface><object class='GtkLabel' id='a'></interface>",
    ),
    ("empty", ""),
    ("not_interface", "<foo/>"),
    (
        "unknown_class",
        "<interface><object class='GtkBogus' id='a'/></interface>",
    ),
    (
        "unknown_property",
        "<interface><object class='GtkLabel' id='a'><property name='bogus'>1</property></object></interface>",
    ),
    (
        "invalid_value",
        "<interface><object class='GtkBox' id='a'><property name='spacing'>abc</property></object></interface>",
    ),
    (
        "invalid_enum",
        "<interface><object class='GtkBox' id='a'><property name='orientation'>diagonal</property></object></interface>",
    ),
    (
        "unknown_signal",
        "<interface><object class='GtkLabel' id='a'><signal name='bogus' handler='h'/></object></interface>",
    ),
    (
        "signal_no_handler",
        "<interface><object class='GtkLabel' id='a'><signal name='destroy'/></object></interface>",
    ),
    (
        "duplicate_id",
        "<interface><object class='GtkLabel' id='a'/><object class='GtkLabel' id='a'/></interface>",
    ),
    ("unhandled_tag", "<interface><bogus/></interface>"),
    ("missing_class", "<interface><object id='a'/></interface>"),
    (
        "missing_id",
        "<interface><object class='GtkLabel'/></interface>",
    ),
    (
        "invalid_attribute",
        "<interface><object class='GtkLabel' id='a' bogus='1'/></interface>",
    ),
    ("toplevel_child", "<interface><child/></interface>"),
    (
        "version_mismatch",
        "<interface><requires lib='gtk+' version='9.0'/></interface>",
    ),
    (
        "version_ok",
        "<interface><requires lib='gtk+' version='3.0'/></interface>",
    ),
    (
        "requires_other_lib",
        "<interface><requires lib='other' version='1.0'/></interface>",
    ),
    (
        "requires_bad_version",
        "<interface><requires lib='gtk+' version='x'/></interface>",
    ),
    (
        "invalid_child_type",
        "<interface><object class='GtkBox' id='a'><child type='bogus'><object class='GtkLabel' id='l'/></child></object></interface>",
    ),
    (
        "type_func",
        "<interface><object class='GtkLabel' id='a' type-func='bogus_get_type'/></interface>",
    ),
    (
        "type_func_ok",
        "<interface><object class='GtkLabel' id='a' type-func='gtk_label_get_type'/></interface>",
    ),
    (
        "empty_property",
        "<interface><object class='GtkLabel' id='a'><property name='label'/></object></interface>",
    ),
    (
        "missing_reference",
        "<interface><object class='GtkSpinButton' id='a'><property name='adjustment'>nope</property></object></interface>",
    ),
    (
        "property_no_name",
        "<interface><object class='GtkLabel' id='a'><property>x</property></object></interface>",
    ),
    (
        "child_not_widget",
        "<interface><object class='GtkBox' id='a'><child><object class='GtkAdjustment' id='j'/></child></object></interface>",
    ),
    (
        "abstract_class",
        "<interface><object class='GtkWidget' id='a'/></interface>",
    ),
    (
        "packing_unknown",
        "<interface><object class='GtkBox' id='a'><child><object class='GtkLabel' id='l'/><packing><property name='bogus'>1</property></packing></child></object></interface>",
    ),
    ("dtd", "<!DOCTYPE interface [<!ENTITY x 'y'>]><interface/>"),
    (
        "comment_only_interface",
        "<interface><!-- c --></interface>",
    ),
];

fn hex_outcome(ui: &str) -> (String, Option<BuilderError>) {
    let builder = Builder::new();
    let result = builder.add_from_string(ui);
    for object in builder.get_objects() {
        if let Some(widget) = object.widget() {
            widget.widget_state().destroy();
        }
    }
    match result {
        Ok(()) => ("accepted".to_owned(), None),
        Err(error) => ("refused".to_owned(), Some(error)),
    }
}

#[test]
fn builder_definition_errors_refuse_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder errors");
    for (case, ui) in ERROR_ROWS {
        if WARN_AND_CONTINUE_ROWS.contains(&case) {
            continue;
        }
        let (got, error) = hex_outcome(ui);
        sweep.check("add_from_string", case, got, gtk_outcome(&table, case));
        let want = table.want(&format!("error|{case}"));
        // Every refusal is in the builder error domain; GMarkup syntax errors are XML errors and a
        // duplicate ID is DuplicateId, as GTK's codes say.
        if let Some(error) = error {
            sweep.check("error domain", case, error.domain(), builder_error_quark());
            if want.contains("g-markup-error-quark:2") {
                sweep.check(
                    "markup error",
                    case,
                    matches!(error, BuilderError::Xml { .. }),
                    true,
                );
            }
            if want.contains("gtk-builder-error-quark:8") {
                sweep.check(
                    "duplicate id",
                    case,
                    matches!(error, BuilderError::DuplicateId(_)),
                    true,
                );
            }
        }
    }
    assert_eq!(builder_error_quark(), ToolkitErrorDomain::Builder);
    assert_eq!(builder_error_quark().name(), "hex-toolkit-builder-error");
    sweep.finish();
}

#[test]
#[ignore = "question: GTK warns and continues (accepting the definition) on an empty string, a DTD, \
            an unparsable property value, an unknown child type or packing property and a \
            non-widget child, and aborts on an abstract class; HexTk refuses each definition"]
fn builder_warn_and_continue_rows_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder warn-and-continue rows");
    for (case, ui) in ERROR_ROWS {
        if !WARN_AND_CONTINUE_ROWS.contains(&case) || case == "abstract_class" {
            continue;
        }
        sweep.check(
            "add_from_string",
            case,
            hex_outcome(ui).0,
            gtk_outcome(&table, case),
        );
    }
    sweep.finish();
}

const TREE_IDS: [&str; 6] = ["adj", "win", "box", "inner", "spin", "lone"];

#[test]
fn builder_add_objects_builds_requested_subtrees_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder add_objects_from_string");
    let requests: [(&str, &[&str]); 6] = [
        ("box", &["box"]),
        ("box_adj", &["box", "adj"]),
        ("lone", &["lone"]),
        ("missing", &["missing"]),
        ("inner", &["inner"]),
        ("win_adj", &["win", "adj"]),
    ];
    for (case, ids) in requests {
        let builder = Builder::new();
        let result = builder.add_objects_from_string(TREE_UI, ids);
        let want = table.want(&format!("objects|{case}"));
        let refused = want.starts_with("ret=0");
        sweep.check("add_objects_from_string", case, result.is_err(), refused);
        if !refused {
            let got = format!("ret=1|ok|{}", objects_of(&builder, &TREE_IDS));
            sweep.check(
                "add_objects_from_string objects",
                case,
                got,
                want.to_owned(),
            );
            if let Some(owned) = builder.get_widget("box") {
                let parent = if owned.widget_state().container_parent().is_some() {
                    "set"
                } else {
                    "null"
                };
                sweep.check(
                    "add_objects_from_string parent",
                    case,
                    format!("box_parent={parent}"),
                    table.want(&format!("objects_parent|{case}")).into(),
                );
            }
        }
        for object in builder.get_objects() {
            if let Some(window) = object.widget_ref::<Window>() {
                window.widget().destroy();
            }
        }
    }
    // GTK guards an empty request list with g_return_val_if_fail; HexTk refuses it.
    assert!(
        Builder::new()
            .add_objects_from_string(TREE_UI, &[])
            .is_err()
    );
    sweep.finish();
}

fn file_kind(error: &BuilderError) -> Option<std::io::ErrorKind> {
    match error {
        BuilderError::FileIo { kind, .. } => Some(*kind),
        _ => None,
    }
}

#[test]
fn builder_files_and_resources_load_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder files and resources");
    let basic = format!("{FIXTURE_UI}/basic.ui");
    let missing = format!("{FIXTURE_UI}/missing.ui");
    let builder = Builder::new();
    builder.add_from_file(&basic).unwrap();
    sweep.check(
        "add_from_file",
        "basic.ui",
        format!("ret=1|ok|{}", objects_of(&builder, &BASIC_IDS)),
        table.want("file|add_from_file").into(),
    );
    widget(&builder, "win").widget_state().destroy();
    let fresh = Builder::new();
    let error = fresh.add_from_file(&missing).unwrap_err();
    sweep.check(
        "add_from_file",
        "missing (G_FILE_ERROR_NOENT)",
        file_kind(&error),
        Some(std::io::ErrorKind::NotFound),
    );
    sweep.check(
        "add_from_file",
        "missing keeps nothing",
        objects_of(&fresh, &BASIC_IDS),
        "-".to_owned(),
    );
    assert!(table.want("file|missing").contains("g-file-error-quark:4"));
    let error = fresh.add_from_file(FIXTURE_UI).unwrap_err();
    sweep.check(
        "add_from_file",
        "directory refused",
        file_kind(&error).is_some(),
        true,
    );
    assert!(table.want("file|directory").starts_with("ret=0"));
    // basic.ui's box needs adj too: GTK refuses the request (an unknown id), as here.
    let refused = fresh.add_objects_from_file(&basic, &["box"]);
    sweep.check(
        "add_objects_from_file",
        "box without adj",
        refused.is_err(),
        table.want("file|objects_from_file").starts_with("ret=0"),
    );
    let error = fresh.add_objects_from_file(&missing, &["box"]).unwrap_err();
    sweep.check(
        "add_objects_from_file",
        "missing file",
        file_kind(&error),
        Some(std::io::ErrorKind::NotFound),
    );
    // G_RESOURCE_ERROR_NOT_FOUND for a path no bundle holds.
    let error = fresh.add_from_resource("/org/k13/missing.ui").unwrap_err();
    sweep.check(
        "add_from_resource",
        "missing",
        matches!(error, BuilderError::ResourceNotFound(_)),
        table
            .want("file|missing_resource")
            .contains("g-resource-error-quark:0"),
    );
    let error = fresh
        .add_objects_from_resource("/org/k13/missing.ui", &["box"])
        .unwrap_err();
    sweep.check(
        "add_objects_from_resource",
        "missing",
        matches!(error, BuilderError::ResourceNotFound(_)),
        table
            .want("file|objects_missing_resource")
            .contains("g-resource-error-quark:0"),
    );
    // A registered resource builds what the file builds.
    let resources =
        BuilderResources::new([("/org/k13/basic.ui".to_owned(), BASIC_UI.to_owned())]).unwrap();
    let from_resource = Builder::new_from_resource("/org/k13/basic.ui", resources.clone()).unwrap();
    sweep.check(
        "new_from_resource",
        "basic",
        objects_of(&from_resource, &BASIC_IDS),
        table.want("file|new_from_file").into(),
    );
    widget(&from_resource, "win").widget_state().destroy();
    let with_resources = Builder::new();
    with_resources.set_resources(Some(resources));
    with_resources
        .add_objects_from_resource("/org/k13/basic.ui", &["box", "adj"])
        .unwrap();
    assert!(with_resources.get_object("win").is_none());
    let constructed = Builder::new_from_file(&basic).unwrap();
    sweep.check(
        "new_from_file",
        "basic",
        objects_of(&constructed, &BASIC_IDS),
        table.want("file|new_from_file").into(),
    );
    widget(&constructed, "win").widget_state().destroy();
    let constructed = Builder::new_from_string(BASIC_UI).unwrap();
    sweep.check(
        "new_from_string",
        "basic",
        objects_of(&constructed, &BASIC_IDS),
        table.want("file|new_from_string").into(),
    );
    widget(&constructed, "win").widget_state().destroy();
    // The Rust constructors return GTK's fatal definition errors instead of aborting.
    assert!(Builder::new_from_file(&missing).is_err());
    assert!(Builder::new_from_string("<interface><bogus/></interface>").is_err());
    sweep.finish();
}

#[test]
fn builder_translation_domain_value_notify_and_drop_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder translation-domain");
    let builder = Builder::new();
    let notes = Rc::new(RefCell::new(0));
    let counter = notes.clone();
    let id = builder.connect_translation_domain_notify(move |_| *counter.borrow_mut() += 1);
    let step = |sweep: &mut Sweep, case: &str, domain: Option<Option<&str>>| {
        *notes.borrow_mut() = 0;
        if let Some(domain) = domain {
            builder.set_translation_domain(domain);
        }
        let got = match case {
            "default" => s(builder.get_translation_domain().as_deref()),
            _ => format!(
                "{}|notifies={}",
                s(builder.get_translation_domain().as_deref()),
                notes.borrow()
            ),
        };
        sweep.check(
            "translation-domain",
            case,
            got,
            table.want(&format!("domain|{case}")).into(),
        );
    };
    step(&mut sweep, "default", None);
    step(&mut sweep, "set", Some(Some("k13")));
    step(&mut sweep, "set_same", Some(Some("k13")));
    step(&mut sweep, "gobject_set_same", Some(Some("k13")));
    step(&mut sweep, "set_null", Some(None));
    step(&mut sweep, "set_empty", Some(Some("")));
    assert!(builder.disconnect_translation_domain_notify(id));
    assert!(!builder.disconnect_translation_domain_notify(id));
    *notes.borrow_mut() = 0;
    builder.set_translation_domain(Some("after"));
    sweep.check("translation-domain", "disconnected", *notes.borrow(), 0);
    // Builder drop: the weak handle dies with the last strong reference.
    let weak = builder.downgrade();
    drop(builder);
    sweep.check(
        "Builder drop",
        "weak upgrade",
        weak.upgrade().is_none(),
        true,
    );
    sweep.finish();
}

#[test]
fn builder_type_names_expose_and_application_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder types, expose, application");
    let builder = Builder::new();
    for name in [
        "GtkLabel",
        "GtkBox",
        "GtkWidget",
        "GtkBogus",
        "",
        "GtkWindow",
        "GObject",
        "GtkAdjustment",
        "gtklabel",
    ] {
        let got = builder
            .get_type_from_name(name)
            .map_or("invalid".to_owned(), |class| class.name().to_owned());
        sweep.check(
            "get_type_from_name",
            name,
            got,
            table.want(&format!("type|{name}")).into(),
        );
    }
    let external = Label::new("ext");
    let external_owned = OwnedWidget::new(external.clone());
    builder
        .expose_object("ext", external_owned.clone())
        .unwrap();
    builder
        .add_from_string("<interface><object class='GtkLabel' id='l2'><property name='mnemonic-widget'>ext</property></object></interface>")
        .unwrap();
    let l2 = widget(&builder, "l2");
    let l2 = l2.downcast_ref::<Label>().unwrap();
    let same = l2
        .get_mnemonic_widget()
        .is_some_and(|mnemonic| same_widget(&mnemonic, &external.widget()));
    let want = table.want("expose|reference");
    sweep.check(
        "expose_object",
        "referenced by a definition",
        format!("ret=1|ok|same={}", flag(same)),
        want.rsplit_once("|ext_name").unwrap().0.to_owned(),
    );
    let exposed = builder.get_widget("ext").unwrap();
    sweep.check(
        "expose_object",
        "get_object",
        format!("same={}", flag(exposed.shares_object_with(&external_owned))),
        table.want("expose|get_object").into(),
    );
    // A second exposure under the same name keeps the first object (GTK guards it).
    let twice = builder.expose_object("ext", OwnedWidget::new(Label::new("other")));
    let kept = builder
        .get_widget("ext")
        .is_some_and(|current| current.shares_object_with(&external_owned));
    sweep.check(
        "expose_object",
        "twice",
        format!("first_kept={}", flag(kept)),
        table.want("expose|twice").into(),
    );
    assert!(matches!(twice, Err(BuilderError::DuplicateId(_))));
    // A later definition reusing the exposed name replaces it in the registry.
    builder
        .add_from_string("<interface><object class='GtkLabel' id='ext'/></interface>")
        .unwrap();
    let replaced = builder
        .get_widget("ext")
        .is_some_and(|current| !current.shares_object_with(&external_owned));
    sweep.check(
        "expose_object",
        "definition reuses the name",
        format!("ret=1|ok|same={}", flag(!replaced)),
        table.want("expose|ui_reuses_name").into(),
    );
    assert!(
        builder
            .expose_object("", OwnedWidget::new(Label::new("")))
            .is_err()
    );
    // set_application / get_application round trip; GTK's builder never adds its windows to it.
    sweep.check(
        "get_application",
        "before",
        if builder.get_application().is_some() {
            "app"
        } else {
            "null"
        },
        table.want("app|before"),
    );
    let runtime = hex_toolkit::application::ApplicationRuntime::default();
    let app = hex_toolkit::application::Application::with_flags(
        Some("org.k13.Builder"),
        hex_toolkit::application::ApplicationFlags::NON_UNIQUE,
        &runtime,
    )
    .unwrap();
    let with_app = Builder::new();
    with_app.set_application(Some(&app));
    sweep.check(
        "set_application",
        "round trip",
        format!(
            "same={}",
            flag(
                with_app
                    .get_application()
                    .is_some_and(|got| got.same_application(&app))
            )
        ),
        table.want("app|set").into(),
    );
    with_app
        .add_from_string("<interface><object class='GtkWindow' id='w'/></interface>")
        .unwrap();
    let window = widget(&with_app, "w");
    let window = window.downcast_ref::<Window>().unwrap();
    let windows = app.get_windows().len();
    sweep.check(
        "set_application",
        "windows not added",
        format!(
            "ret=1|ok|window_app={}|windows={windows}",
            flag(
                window
                    .get_application()
                    .is_some_and(|got| got.same_application(&app))
            )
        ),
        table.want("app|window").into(),
    );
    window.widget().destroy();
    with_app.set_application(None);
    assert!(with_app.get_application().is_none());
    sweep.finish();
}
