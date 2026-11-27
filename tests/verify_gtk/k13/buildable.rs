//! Module: hex_toolkit.tests.verify_gtk.k13.buildable
//! Purpose: Sweep GtkBuildable: a box subclass overriding every vfunc, loaded from a definition
//! (vfunc order and arguments, the custom parser callbacks), the public wrappers called directly,
//! the buildable name versus the widget name, Dialog internal children and the GtkWidget style
//! tag with its errors.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/buildable.out (V/probes/gtk-k13/buildable.c). HexTk
//! applies the same description through apply_buildable to a WidgetBox with a logging class;
//! the C definition's nested children are published first and referenced by id.

use crate::gtk_k13_support::{KEY_FIELDS, flag, s};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder::{Buildable, BuildableClass, BuildableParser, BuilderError};
use hex_toolkit::dialog::DialogWindow;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::{Builder, OwnedWidget};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/buildable.out");
/// The probe's object, in HexTk's buildable grammar (children by reference).
const OBJECT: &str = "<object id='pb'><property name='spacing'>2</property><property name='homogeneous'>True</property><child internal-child='inner'/><child ref='c2' type='tab'/><child ref='c3'/><mytag><item a='1' b='two'>text</item></mytag></object>";
/// The child objects the C definition nests, published beforehand.
const CHILDREN: &str =
    "<interface><object class='GtkLabel' id='c2'/><object class='GtkLabel' id='c3'/></interface>";
/// GMarkup reports the empty text runs between elements; HexTk's parser gets only text.
const EMPTY_TEXT: &str = "text()";

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    let rows = std::mem::take(&mut *log.borrow_mut());
    if rows.is_empty() {
        "-".to_owned()
    } else {
        rows.join(",")
    }
}

/// Splits a probe log at the commas outside parentheses.
fn split_calls(row: &str) -> Vec<String> {
    let mut calls = Vec::new();
    let mut depth = 0_i32;
    let mut current = String::new();
    for character in row.chars() {
        match character {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                calls.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    calls.push(current);
    calls
}

struct TagParser(Log);

impl BuildableParser for TagParser {
    fn start_element(
        &mut self,
        name: &str,
        attributes: &BTreeMap<String, String>,
    ) -> Result<(), BuilderError> {
        let pairs: Vec<String> = attributes.iter().map(|(k, v)| format!("{k}={v}")).collect();
        self.0
            .borrow_mut()
            .push(format!("start({name},{})", pairs.join(";")));
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), BuilderError> {
        if !text.is_empty() {
            self.0.borrow_mut().push(format!("text({text})"));
        }
        Ok(())
    }

    fn end_element(&mut self, name: &str) -> Result<(), BuilderError> {
        self.0.borrow_mut().push(format!("end({name})"));
        Ok(())
    }
}

/// The probe's ProbeBox interface: every hook logs, then defers to the default.
struct Logging {
    log: Log,
    inner: OwnedWidget,
    names: RefCell<Vec<(String, OwnedWidget)>>,
}

impl Logging {
    fn name_of(&self, child: Option<&OwnedWidget>) -> String {
        let Some(child) = child else {
            return "null".to_owned();
        };
        self.names
            .borrow()
            .iter()
            .find(|(_, widget)| widget.shares_object_with(child))
            .map_or("(null)".to_owned(), |(name, _)| name.clone())
    }

    fn push(&self, row: String) {
        self.log.borrow_mut().push(row);
    }
}

struct Default_;

impl BuildableClass for Default_ {}

impl BuildableClass for Logging {
    fn set_name(&self, object: &Buildable, name: &str) -> Result<(), BuilderError> {
        self.push(format!("set_name({name})"));
        Default_.set_name(object, name)
    }

    fn set_buildable_property(
        &self,
        object: &Buildable,
        builder: &Builder,
        name: &str,
        value: &str,
    ) -> Result<(), BuilderError> {
        // GLib's g_strdup_value_contents prints a boolean as TRUE/FALSE.
        let shown = match value {
            "True" | "true" | "yes" | "1" => "TRUE",
            other => other,
        };
        self.push(format!("set_buildable_property({name},{shown})"));
        Default_.set_buildable_property(object, builder, name, value)
    }

    fn add_child(
        &self,
        object: &Buildable,
        builder: &Builder,
        child: &OwnedWidget,
        kind: Option<&str>,
    ) -> Result<(), BuilderError> {
        self.push(format!(
            "add_child({},{})",
            self.name_of(Some(child)),
            s(kind)
        ));
        let parent = object.object();
        let layout = parent.downcast_ref::<WidgetBox>().expect("box");
        layout
            .add(child.clone())
            .map_err(|e| BuilderError::Construction(format!("{e:?}")))?;
        let _ = builder;
        Ok(())
    }

    fn construct_child(
        &self,
        _object: &Buildable,
        _builder: &Builder,
        name: &str,
    ) -> Result<OwnedWidget, BuilderError> {
        self.push(format!("construct_child({name})"));
        Ok(OwnedWidget::new(Label::new(name)))
    }

    fn get_internal_child(
        &self,
        object: &Buildable,
        builder: &Builder,
        name: &str,
    ) -> Result<Option<OwnedWidget>, BuilderError> {
        self.push(format!("get_internal_child({name})"));
        if name == "inner" {
            return Ok(Some(self.inner.clone()));
        }
        Default_.get_internal_child(object, builder, name)
    }

    fn custom_tag_start(
        &self,
        _object: &Buildable,
        _builder: &Builder,
        child: Option<&OwnedWidget>,
        tag: &str,
    ) -> Result<Option<Box<dyn BuildableParser>>, BuilderError> {
        self.push(format!("custom_tag_start({},{tag})", self.name_of(child)));
        Ok((tag == "mytag")
            .then(|| Box::new(TagParser(self.log.clone())) as Box<dyn BuildableParser>))
    }

    fn custom_tag_end(
        &self,
        _object: &Buildable,
        _builder: &Builder,
        child: Option<&OwnedWidget>,
        tag: &str,
        _parser: &mut dyn BuildableParser,
    ) -> Result<(), BuilderError> {
        self.push(format!("custom_tag_end({},{tag})", self.name_of(child)));
        Ok(())
    }

    fn custom_finished(
        &self,
        _object: &Buildable,
        _builder: &Builder,
        child: Option<&OwnedWidget>,
        tag: &str,
        _parser: &mut dyn BuildableParser,
    ) -> Result<(), BuilderError> {
        self.push(format!("custom_finished({},{tag})", self.name_of(child)));
        Ok(())
    }

    fn parser_finished(&self, _object: &Buildable, _builder: &Builder) -> Result<(), BuilderError> {
        self.push("parser_finished".into());
        Ok(())
    }
}

struct Loaded {
    builder: Builder,
    buildable: Buildable,
    layout: WidgetBox,
    inner: OwnedWidget,
    log: Log,
}

fn load() -> (Loaded, Result<(), BuilderError>) {
    let builder = Builder::from_string(CHILDREN).unwrap();
    let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let inner = OwnedWidget::new(Label::new("inner default"));
    layout.add(inner.clone()).unwrap();
    let log: Log = Rc::default();
    let names = vec![
        ("c2".to_owned(), builder.get_widget("c2").unwrap()),
        ("c3".to_owned(), builder.get_widget("c3").unwrap()),
        ("inner".to_owned(), inner.clone()),
    ];
    let class = Rc::new(Logging {
        log: log.clone(),
        inner: inner.clone(),
        names: RefCell::new(names),
    });
    let buildable = Buildable::with_class(OwnedWidget::new(layout.clone()), class);
    let result = builder.apply_buildable(&buildable, OBJECT);
    (
        Loaded {
            builder,
            buildable,
            layout,
            inner,
            log,
        },
        result,
    )
}

#[test]
fn buildable_vfuncs_run_in_gtks_order_when_loaded() {
    let table = table();
    let mut sweep = Sweep::new("Buildable load");
    let (loaded, result) = load();
    let want = table.want("load|vfuncs");
    let (ret, rows) = want.split_once('|').unwrap();
    let want_rows: Vec<String> = split_calls(rows)
        .into_iter()
        .filter(|row| row != EMPTY_TEXT)
        .collect();
    let want_rows: Vec<&str> = want_rows.iter().map(String::as_str).collect();
    sweep.check(
        "apply_buildable",
        "result",
        format!("ret={}", u8::from(result.is_ok())),
        ret.to_owned(),
    );
    sweep.check_scenario(
        "apply_buildable vfuncs",
        &loaded.log.borrow().clone(),
        &want_rows,
    );
    let snapshot = loaded.layout.snapshot();
    sweep.check(
        "state",
        "after load",
        format!(
            "name={}|spacing={}|homogeneous={}|children={}",
            s(loaded.buildable.get_name().as_deref()),
            loaded.layout.spacing(),
            flag(snapshot.homogeneous),
            snapshot.children.len()
        ),
        table
            .want("load|state")
            .rsplit_once("|inner_name")
            .unwrap()
            .0
            .to_owned(),
    );
    sweep.finish();
}

#[test]
fn buildable_wrappers_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Buildable wrappers");
    let (loaded, result) = load();
    result.unwrap();
    take(&loaded.log);
    let buildable = &loaded.buildable;
    let builder = &loaded.builder;
    buildable.set_name("renamed").unwrap();
    sweep.check(
        "set_name",
        "wrapper",
        format!(
            "{}|get={}|widget_name={}|builder_lookup={}",
            take(&loaded.log),
            s(buildable.get_name().as_deref()),
            loaded.layout.widget().get_name(),
            if builder.get_object("renamed").is_some() {
                "found"
            } else {
                "null"
            }
        ),
        table
            .want("wrapper|set_name")
            .replace("widget_name=ProbeBox", "widget_name=GtkBox"),
    );
    buildable
        .set_buildable_property(builder, "spacing", "7")
        .unwrap();
    sweep.check(
        "set_buildable_property",
        "wrapper",
        format!("{}|spacing={}", take(&loaded.log), loaded.layout.spacing()),
        table.want("wrapper|set_buildable_property").into(),
    );
    let extra = OwnedWidget::new(Label::new("extra"));
    buildable.add_child(builder, &extra, None).unwrap();
    sweep.check(
        "add_child",
        "wrapper",
        format!(
            "{}|children={}",
            take(&loaded.log),
            loaded.layout.snapshot().children.len()
        ),
        table.want("wrapper|add_child").into(),
    );
    let made = buildable.construct_child(builder, "made").unwrap();
    sweep.check(
        "construct_child",
        "wrapper",
        format!(
            "{}|type={}",
            take(&loaded.log),
            if made.downcast_ref::<Label>().is_some() {
                "GtkLabel"
            } else {
                "other"
            }
        ),
        table.want("wrapper|construct_child").into(),
    );
    let inner = buildable.get_internal_child(builder, "inner").unwrap();
    sweep.check(
        "get_internal_child",
        "known",
        format!(
            "{}|same={}",
            take(&loaded.log),
            flag(inner.is_some_and(|inner| inner.shares_object_with(&loaded.inner)))
        ),
        table.want("wrapper|get_internal_child").into(),
    );
    let missing = buildable.get_internal_child(builder, "nothing").unwrap();
    sweep.check(
        "get_internal_child",
        "missing",
        format!(
            "{}|{}",
            take(&loaded.log),
            if missing.is_some() { "object" } else { "null" }
        ),
        table.want("wrapper|get_internal_child_missing").into(),
    );
    buildable.parser_finished(builder).unwrap();
    sweep.check(
        "parser_finished",
        "wrapper",
        take(&loaded.log),
        table.want("wrapper|parser_finished").into(),
    );
    // An invalid name is refused (GTK's set_name takes any string; HexTk names are nonempty).
    assert!(buildable.set_name("").is_err());
    sweep.finish();
}

#[test]
fn builtin_buildables_names_internal_children_and_style_tags_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("built-in buildables");
    let builder = Builder::new();
    let label = Label::new("x");
    let buildable = Buildable::new(OwnedWidget::new(label.clone()));
    let names = |buildable: &Buildable, label: &Label| {
        format!(
            "{}|widget={}",
            s(buildable.get_name().as_deref()),
            label.widget().get_name()
        )
    };
    sweep.check(
        "get_name",
        "default",
        names(&buildable, &label),
        table.want("builtin|label_name_default").into(),
    );
    buildable.set_name("lbl").unwrap();
    sweep.check(
        "set_name",
        "buildable only",
        names(&buildable, &label),
        table.want("builtin|label_name_set").into(),
    );
    label.widget().set_name(Some("wname")).unwrap();
    sweep.check(
        "set_name",
        "widget only",
        names(&buildable, &label),
        table.want("builtin|widget_name_set").into(),
    );
    let dialog = DialogWindow::new(None, false).unwrap();
    let dialog_buildable = Buildable::new(OwnedWidget::new(dialog.clone()));
    let vbox = dialog_buildable
        .get_internal_child(&builder, "vbox")
        .unwrap();
    let area = dialog_buildable
        .get_internal_child(&builder, "action_area")
        .unwrap();
    let bogus = dialog_buildable
        .get_internal_child(&builder, "bogus")
        .unwrap();
    let content = OwnedWidget::new(dialog.get_content_area());
    sweep.check(
        "get_internal_child",
        "dialog",
        format!(
            "vbox={}|action_area={}|bogus={}",
            flag(vbox.is_some_and(|vbox| {
                crate::fixture::same_widget(&vbox.widget_state(), &content.widget_state())
            })),
            flag(area.is_some()),
            if bogus.is_some() { "object" } else { "null" }
        ),
        table.want("builtin|dialog_internal").into(),
    );
    let plain = Buildable::new(OwnedWidget::new(Label::new("y")));
    sweep.check(
        "get_internal_child",
        "label",
        if plain
            .get_internal_child(&builder, "vbox")
            .unwrap()
            .is_some()
        {
            "object"
        } else {
            "null"
        },
        table.want("builtin|label_internal"),
    );
    let styled = Builder::new();
    let result = styled.add_from_string("<interface><object class='GtkLabel' id='l'><style><class name='k13'/><class name='second'/></style></object></interface>");
    let context = styled
        .get_widget("l")
        .map(|l| l.widget_state().get_style_context().unwrap());
    sweep.check(
        "style tag",
        "classes",
        format!(
            "ret={}|k13={}|second={}",
            u8::from(result.is_ok()),
            flag(context.as_ref().is_some_and(|c| c.has_class("k13"))),
            flag(context.as_ref().is_some_and(|c| c.has_class("second")))
        ),
        table.want("builtin|style_tag").into(),
    );
    let bad = styled.add_from_string(
        "<interface><object class='GtkLabel' id='l2'><style><bogus/></style></object></interface>",
    );
    sweep.check(
        "style tag",
        "unknown item",
        bad.is_err(),
        table.want("builtin|style_tag_bad").starts_with("ret=0"),
    );
    let unknown = styled.add_from_string(
        "<interface><object class='GtkLabel' id='l3'><unknowntag/></object></interface>",
    );
    sweep.check(
        "custom tag",
        "unknown",
        unknown.is_err(),
        table
            .want("builtin|unknown_custom_tag")
            .starts_with("ret=0"),
    );
    sweep.finish();
}
