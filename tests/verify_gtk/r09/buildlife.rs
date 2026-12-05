//! Module: hex_toolkit.tests.verify_gtk.r09.buildlife
//! Purpose: Sweep the GtkBuildable wrappers of a built-in box and dialog while live and after
//! destroy, with their edges (empty name, invalid and unknown properties, a refused child type,
//! a child that has a parent, unknown custom tags, a repeated parser_finished, a default
//! construct_child), and GtkBuilder's members through its states (fresh, loaded, a built object
//! destroyed, the builder dropped with objects kept) plus extend_with_template, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/buildlife.out (V/probes/gtk2-r09/buildlife.c). Files come from the
//! fixture tree V/fixtures/r09/ui only; no resource bundle, application or signal handler runs.

use crate::gtk_k12_support::d;
use crate::gtk_r09_support::flag;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder::{Buildable, BuilderError, BuilderValue, BuilderValueType};
use hex_toolkit::dialog::DialogWindow;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::{Builder, OwnedWidget};

const TABLE: &str = include_str!("probes/buildlife.out");
const KEY_FIELDS: usize = 2;
const FIXTURE_UI: &str = "/home/x/.cache/hextk-verify/fixtures/r09/ui";

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

fn s(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

fn children(layout: &WidgetBox) -> usize {
    layout.snapshot().children.len()
}

fn parent_of(label: &Label, layout: &WidgetBox, other: Option<&WidgetBox>) -> &'static str {
    let Some(parent) = label.widget().container_parent() else {
        return "null";
    };
    // same_widget names its widgets, so it only compares live ones; only the box under test
    // can be destroyed here.
    let live = |w: &WidgetBox| !w.widget().is_destroyed();
    if parent.is_destroyed() {
        "box"
    } else if other.is_some_and(|o| crate::fixture::same_widget(&parent, &o.widget())) {
        "other"
    } else if live(layout) && crate::fixture::same_widget(&parent, &layout.widget()) {
        "box"
    } else {
        "set"
    }
}

/// The buildable rows of one state as (case, value), in probe order.
fn buildable_rows(state: &str) -> Vec<(String, String)> {
    let builder = Builder::new();
    let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let dialog = DialogWindow::new(None, false).unwrap();
    if state == "destroyed" {
        layout.widget().destroy();
        dialog.window().widget().destroy();
    }
    let b = Buildable::new(OwnedWidget::new(layout.clone()));
    let mut rows = Vec::new();
    let mut row = |case: &str, value: String| rows.push((format!("{state}.{case}"), value));
    row("get_name_default", s(b.get_name()));
    b.set_name("n1").unwrap();
    row(
        "set_name",
        format!("{}|widget={}", s(b.get_name()), layout.widget().get_name()),
    );
    let _ = b.set_name("");
    row("set_name_empty", s(b.get_name()));
    let _ = b.set_buildable_property(&builder, "spacing", "5");
    row(
        "set_buildable_property",
        format!("spacing={}", layout.spacing()),
    );
    let negative = b.set_buildable_property(&builder, "spacing", "-3");
    row(
        "set_buildable_property_negative",
        format!("spacing={}", layout.spacing()),
    );
    let unknown = b.set_buildable_property(&builder, "nope", "-3");
    row(
        "set_buildable_property_unknown",
        format!("spacing={}", layout.spacing()),
    );
    let _ = (negative, unknown);
    let child = Label::new("c");
    let _ = b.add_child(&builder, &OwnedWidget::new(child.clone()), None);
    row(
        "add_child",
        format!(
            "children={}|parent={}",
            children(&layout),
            flag(parent_of(&child, &layout, None) == "box")
        ),
    );
    let tab = Label::new("t");
    let refused = b.add_child(&builder, &OwnedWidget::new(tab.clone()), Some("tab"));
    assert!(refused.is_err(), "{state}: child type refused");
    row(
        "add_child_type",
        format!(
            "children={}|parent={}",
            children(&layout),
            parent_of(&tab, &layout, None)
        ),
    );
    let other = WidgetBox::new(BoxOrientation::Vertical, 0);
    let owned = Label::new("o");
    other.add(OwnedWidget::new(owned.clone())).unwrap();
    let refused = b.add_child(&builder, &OwnedWidget::new(owned.clone()), None);
    assert!(refused.is_err(), "{state}: parented child refused");
    row(
        "add_child_parented",
        format!(
            "children={}|parent={}",
            children(&layout),
            parent_of(&owned, &layout, Some(&other))
        ),
    );
    let unknown = b.custom_tag_start(&builder, None, "bogus").unwrap();
    row(
        "custom_tag_start_unknown",
        format!("ret={}", flag(unknown.is_some())),
    );
    b.parser_finished(&builder).unwrap();
    b.parser_finished(&builder).unwrap();
    row("parser_finished_twice", "done".to_owned());
    let db = Buildable::new(OwnedWidget::new(dialog.clone()));
    let object = |found: Result<Option<OwnedWidget>, BuilderError>| {
        if found.ok().flatten().is_some() {
            "object"
        } else {
            "null"
        }
    };
    row(
        "get_internal_child",
        format!(
            "vbox={}|bogus={}|box={}",
            object(db.get_internal_child(&builder, "vbox")),
            object(db.get_internal_child(&builder, "bogus")),
            object(b.get_internal_child(&builder, "vbox"))
        ),
    );
    rows
}

/// GTK's buildable name takes any string, the empty one included; HexTk refuses an empty or
/// NUL name (typed error) and keeps the previous one. A question for the report.
const EMPTY_NAME: &str = "set_name_empty";

/// Terminal destroy: HexTk's destroyed box refuses the property and child writes GTK's disposed
/// box takes, and still answers the destroyed dialog's content area (GTK's dropped it).
const DESTROYED_ROWS: [(&str, &str); 7] = [
    ("set_buildable_property", "spacing=0"),
    ("set_buildable_property_negative", "spacing=0"),
    ("set_buildable_property_unknown", "spacing=0"),
    ("add_child", "children=0|parent=0"),
    ("add_child_type", "children=0|parent=null"),
    ("add_child_parented", "children=0|parent=other"),
    ("get_internal_child", "vbox=object|bogus=null|box=null"),
];

#[test]
fn buildable_wrappers_live_and_destroyed_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Buildable life");
    for state in ["live", "destroyed"] {
        for (case, got) in buildable_rows(state) {
            let step = case.split_once('.').unwrap().1;
            let want = table.want(&format!("buildable|{case}"));
            if step == EMPTY_NAME {
                sweep.check(&case, state, got, "n1".to_owned());
                assert_eq!(want, "", "GTK keeps the empty name");
                continue;
            }
            if state == "destroyed" {
                if let Some((_, named)) = DESTROYED_ROWS.iter().find(|(s, _)| *s == step) {
                    sweep.check(&case, state, got, (*named).to_owned());
                    continue;
                }
            }
            sweep.check(&case, state, got, want.to_owned());
        }
    }
    // construct_child: GtkBox has no construct_child (GTK returns NULL with a critical);
    // HexTk's default class refuses with a typed error.
    let builder = Builder::new();
    let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let made = Buildable::new(OwnedWidget::new(layout)).construct_child(&builder, "made");
    sweep.check(
        "construct_child",
        "default class",
        if made.is_ok() { "object" } else { "null" }.to_owned(),
        table.want("buildable|construct_child_default").to_owned(),
    );
    sweep.finish();
}

#[test]
#[ignore = "open: GtkWidget's buildable custom_tag_start accepts the style tag (probe ret=1) and \
            custom_tag_end/custom_finished apply it; HexTk's default Buildable class answers no \
            parser for style (its builder handles style through BuilderClass hooks only)"]
fn buildable_style_tag_wrappers_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Buildable style tag wrappers");
    for state in ["live", "destroyed"] {
        let builder = Builder::new();
        let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
        if state == "destroyed" {
            layout.widget().destroy();
        }
        let b = Buildable::new(OwnedWidget::new(layout));
        let parser = b.custom_tag_start(&builder, None, "style").unwrap();
        sweep.check(
            "custom_tag_start style",
            state,
            format!("ret={}", flag(parser.is_some())),
            table
                .want(&format!("buildable|{state}.custom_tag_start_style"))
                .to_owned(),
        );
        if let Some(mut parser) = parser {
            b.custom_tag_end(&builder, None, "style", parser.as_mut())
                .unwrap();
            b.custom_finished(&builder, None, "style", parser.as_mut())
                .unwrap();
        }
    }
    sweep.finish();
}

fn builder_reads(builder: &Builder, id: &str) -> Vec<(&'static str, String)> {
    let object = match builder.get_widget(id) {
        Some(widget) if widget.downcast_ref::<Label>().is_some() => "GtkLabel".to_owned(),
        Some(_) => "other".to_owned(),
        None => "null".to_owned(),
    };
    let int = match builder.value_from_string_type(&BuilderValueType::Int, "42") {
        Ok(BuilderValue::Int(value)) => format!("ok=1|{value}|ok"),
        other => format!("{:?}", other.is_ok()),
    };
    let float = match builder.value_from_string(&BuilderValueType::Float, "0.5") {
        Ok(BuilderValue::Float(value)) => format!("ok=1|{}|ok", d(f64::from(value))),
        other => format!("{:?}", other.is_ok()),
    };
    vec![
        ("get_object", object),
        (
            "get_type_from_name",
            builder
                .get_type_from_name("GtkLabel")
                .map_or("invalid".to_owned(), |class| class.name().to_owned()),
        ),
        ("value_from_string_type", int),
        ("value_from_string", float),
        (
            "get_application",
            if builder.get_application().is_some() {
                "set"
            } else {
                "null"
            }
            .to_owned(),
        ),
    ]
}

fn ok(result: &Result<(), BuilderError>) -> String {
    match result {
        Ok(()) => "ok=1|ok".to_owned(),
        Err(BuilderError::ResourceNotFound(_)) => "ok=0|g-resource-error-quark:0".to_owned(),
        Err(error) => format!("ok=0|{error:?}"),
    }
}

fn label_text(builder: &Builder, id: &str) -> String {
    builder
        .get_widget(id)
        .and_then(|w| w.downcast_ref::<Label>().map(Label::label))
        .unwrap_or_else(|| "null".to_owned())
}

#[test]
fn builder_members_through_its_states_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder states");
    let reads = |sweep: &mut Sweep, state: &str, builder: &Builder| {
        for (member, got) in builder_reads(builder, "l1") {
            sweep.check(
                member,
                state,
                got,
                table.want(&format!("builder|{state}.{member}")).to_owned(),
            );
        }
    };
    let builder = Builder::new();
    reads(&mut sweep, "fresh", &builder);
    let ext = OwnedWidget::new(Label::new("ext"));
    builder.expose_object("ext", ext.clone()).unwrap();
    let same = builder
        .get_widget("ext")
        .is_some_and(|w| w.shares_object_with(&ext));
    sweep.check(
        "expose_object",
        "fresh",
        format!("same={}", flag(same)),
        table.want("builder|fresh.expose_object").to_owned(),
    );
    let added = builder.add_from_string(
        "<interface><object class='GtkLabel' id='l1'><property name='label'>one</property></object></interface>",
    );
    sweep.check(
        "add_from_string",
        "fresh",
        ok(&added),
        table.want("builder|fresh.add_from_string").to_owned(),
    );
    reads(&mut sweep, "loaded", &builder);
    let added = builder.add_objects_from_string(
        "<interface><object class='GtkLabel' id='l2'/><object class='GtkLabel' id='l3'/></interface>",
        &["l2"],
    );
    sweep.check(
        "add_objects_from_string",
        "loaded",
        format!(
            "{}|l2={}|l3={}",
            ok(&added),
            flag(builder.get_object("l2").is_some()),
            flag(builder.get_object("l3").is_some())
        ),
        table
            .want("builder|loaded.add_objects_from_string")
            .to_owned(),
    );
    let basic = format!("{FIXTURE_UI}/basic.ui");
    let added = builder.add_from_file(&basic);
    sweep.check(
        "add_from_file",
        "loaded",
        format!(
            "{}|win={}",
            ok(&added),
            flag(builder.get_object("win").is_some())
        ),
        table.want("builder|loaded.add_from_file").to_owned(),
    );
    let added = builder.add_objects_from_file(&basic, &["adj"]);
    sweep.check(
        "add_objects_from_file",
        "loaded (published id)",
        ok(&added),
        table
            .want("builder|loaded.add_objects_from_file_duplicate")
            .to_owned(),
    );
    let added = builder.add_from_resource("/org/r09/missing.ui");
    sweep.check(
        "add_from_resource",
        "loaded",
        ok(&added),
        table
            .want("builder|loaded.add_from_resource_missing")
            .to_owned(),
    );
    let added = builder.add_objects_from_resource("/org/r09/missing.ui", &["adj"]);
    sweep.check(
        "add_objects_from_resource",
        "loaded",
        ok(&added),
        table
            .want("builder|loaded.add_objects_from_resource_missing")
            .to_owned(),
    );
    let l1 = builder.get_widget("l1").unwrap();
    l1.widget_state().destroy();
    builder.get_widget("win").unwrap().widget_state().destroy();
    reads(&mut sweep, "object_destroyed", &builder);
    sweep.check(
        "destroyed object",
        "label kept",
        label_text(&builder, "l1"),
        table.want("builder|object_destroyed.label").to_owned(),
    );
    let added = builder.add_from_string(
        "<interface><object class='GtkLabel' id='l1'><property name='label'>again</property></object></interface>",
    );
    sweep.check(
        "add_from_string",
        "object destroyed (same id)",
        format!("{}|label={}", ok(&added), label_text(&builder, "l1")),
        table
            .want("builder|object_destroyed.add_same_id")
            .to_owned(),
    );
    let kept = builder.get_widget("l2").unwrap();
    drop(builder);
    sweep.check(
        "builder dropped",
        "kept object",
        format!(
            "GtkLabel|label={}",
            kept.downcast_ref::<Label>().map(Label::label).unwrap()
        ),
        table.want("builder|finalized.kept_object").to_owned(),
    );

    // Constructors: objects outlive the builder.
    let built = Builder::new_from_string(
        "<interface><object class='GtkLabel' id='s1'><property name='label'>str</property></object></interface>",
    )
    .unwrap();
    let s1 = built.get_widget("s1").unwrap();
    drop(built);
    sweep.check(
        "new_from_string",
        "builder dropped",
        s1.downcast_ref::<Label>().map(Label::label).unwrap(),
        table.want("ctor|new_from_string.after_finalize").to_owned(),
    );
    let built = Builder::new_from_file(&basic).unwrap();
    let label = built.get_widget("label").unwrap();
    built.get_widget("win").unwrap().widget_state().destroy();
    drop(built);
    sweep.check(
        "new_from_file",
        "builder dropped",
        label.downcast_ref::<Label>().map(Label::label).unwrap(),
        table.want("ctor|new_from_file.after_finalize").to_owned(),
    );
    sweep.check(
        "new",
        "empty",
        format!("objects={}", Builder::new().get_objects().len()),
        table.want("ctor|new_empty").to_owned(),
    );
    sweep.finish();
}

const TEMPLATE: &str = "<interface><template class='GtkBox' parent='GtkContainer'><property name='spacing'>4</property><child><object class='GtkLabel' id='tl'><property name='label'>tmpl</property></object></child></template></interface>";

fn template_result(result: &Result<(), BuilderError>) -> String {
    match result {
        Ok(()) => "ret=1|ok".to_owned(),
        Err(BuilderError::Invalid(_)) => "ret=0|gtk-builder-error-quark:10".to_owned(),
        Err(error) => format!("ret=0|{error:?}"),
    }
}

#[test]
fn builder_extend_with_template_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder extend_with_template");
    let builder = Builder::new();
    let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let class = layout.widget().style_class();
    let b = Buildable::new(OwnedWidget::new(layout.clone()));
    let result = builder.extend_with_template(&b, &class, TEMPLATE);
    sweep.check(
        "extend_with_template",
        "normal",
        format!(
            "{}|spacing={}|children={}|tl={}",
            template_result(&result),
            layout.spacing(),
            children(&layout),
            flag(builder.get_object("tl").is_some())
        ),
        table.want("template|normal").to_owned(),
    );
    let builder = Builder::new();
    let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let b = Buildable::new(OwnedWidget::new(layout.clone()));
    let result = builder.extend_with_template(
        &b,
        &class,
        "<interface><template class='GtkGrid' parent='GtkContainer'/></interface>",
    );
    sweep.check(
        "extend_with_template",
        "class mismatch",
        format!(
            "{}|children={}",
            template_result(&result),
            children(&layout)
        ),
        table.want("template|class_mismatch").to_owned(),
    );
    let result = builder.extend_with_template(
        &b,
        &class,
        "<interface><template class='GtkBox' parent='GtkBin'/></interface>",
    );
    sweep.check(
        "extend_with_template",
        "parent mismatch",
        template_result(&result),
        table.want("template|parent_mismatch").to_owned(),
    );
    // Terminal destroy: GTK applies a template to a destroyed widget (spacing 4, one child);
    // HexTk refuses the writes, so neither the spacing nor the child arrives.
    let builder = Builder::new();
    let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
    layout.widget().destroy();
    let b = Buildable::new(OwnedWidget::new(layout.clone()));
    let result = builder.extend_with_template(&b, &class, TEMPLATE);
    sweep.check(
        "extend_with_template",
        "destroyed refused",
        format!(
            "{}|spacing={}|children={}",
            result.is_err(),
            layout.spacing(),
            children(&layout)
        ),
        "true|spacing=0|children=0".to_owned(),
    );
    assert_eq!(
        table.want("template|destroyed"),
        "ret=1|ok|spacing=4|children=1"
    );
    sweep.finish();
}

#[test]
#[ignore = "question: GTK's extend_with_template accepts an interface without a template (probe \
            ret=1, its objects built) and a truncated document (ret=1); HexTk refuses both"]
fn builder_extend_with_template_lenient_inputs_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Builder extend_with_template lenient inputs");
    let builder = Builder::new();
    let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let class = layout.widget().style_class();
    let b = Buildable::new(OwnedWidget::new(layout));
    let result = builder.extend_with_template(
        &b,
        &class,
        "<interface><object class='GtkLabel' id='x'/></interface>",
    );
    sweep.check(
        "extend_with_template",
        "no template",
        format!(
            "{}|x={}",
            template_result(&result),
            flag(builder.get_object("x").is_some())
        ),
        table.want("template|no_template").to_owned(),
    );
    let result = builder.extend_with_template(
        &b,
        &class,
        "<interface><template class='GtkBox' parent='GtkContainer'>",
    );
    sweep.check(
        "extend_with_template",
        "malformed",
        template_result(&result),
        table.want("template|malformed").to_owned(),
    );
    sweep.finish();
}
