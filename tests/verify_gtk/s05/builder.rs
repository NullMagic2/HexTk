//! Module: hex_toolkit.tests.verify_gtk.s05.builder
//! Purpose: Sweep the GtkBuildable wrappers and class methods construct_child, custom_tag_end,
//! custom_finished and set_name on live and destroyed boxes with edge tags and names, and
//! GtkBuilder's constructor edges, set_application through the builder states and
//! new_from_resource through the built objects' and the builder's life, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/builder5.out (V/probes/gtk3-s05/builder5.c; ui/s05.ui
//! compiled into s05res.c). The probe's S5Box and a BuildableClass here log and chain up.
//! Resources are an explicit BuilderResources bundle ("unregistered" lacks the path). No
//! application is registered and no signal handler runs.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{KEY_FIELDS, Log, Rows};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::application::{Application, ApplicationFlags, ApplicationRuntime};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder::{
    Buildable, BuildableClass, BuildableParser, BuilderError, BuilderObject, BuilderResources,
};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::{Builder, OwnedWidget};
use std::collections::BTreeMap;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/builder5.out");
const S05_UI: &str = "<interface><object class='GtkWindow' id='win'><child><object \
     class='GtkLabel' id='label'><property name='label'>one</property></object></child></object>\
     <object class='GtkAdjustment' id='adj'><property name='upper'>10</property><property \
     name='value'>3</property></object></interface>";
const UI2: &str = "<interface><object class='GtkLabel' id='l'><property name='label'>x</property>\
     </object></interface>";
const RESOURCE: &str = "/org/s05/s05.ui";
/// GTK aborts (g_error "failed to add UI") when the resource is not registered; HexTk returns
/// the typed ResourceNotFound error.
const UNREGISTERED: &str = "refused";

/// GTK passes NULL parser data for an unknown tag; this parser accepts and ignores everything.
struct Quiet;

impl BuildableParser for Quiet {
    fn start_element(
        &mut self,
        _name: &str,
        _attributes: &BTreeMap<String, String>,
    ) -> Result<(), BuilderError> {
        Ok(())
    }

    fn text(&mut self, _text: &str) -> Result<(), BuilderError> {
        Ok(())
    }

    fn end_element(&mut self, _name: &str) -> Result<(), BuilderError> {
        Ok(())
    }
}

struct Default_;
impl BuildableClass for Default_ {}

/// The probe's S5Box: construct_child, custom_tag_end, custom_finished and set_name log.
struct Logging(Log);

fn named(child: Option<&OwnedWidget>) -> String {
    child.map_or("null".to_owned(), |child| {
        child.widget_state().get_name().to_string()
    })
}

impl BuildableClass for Logging {
    fn construct_child(
        &self,
        _object: &Buildable,
        _builder: &Builder,
        name: &str,
    ) -> Result<OwnedWidget, BuilderError> {
        self.0.push(format!("construct_child({name})"));
        let label = Label::new(name);
        label.widget().set_name(Some(name)).unwrap();
        Ok(OwnedWidget::new(label))
    }

    fn custom_tag_end(
        &self,
        object: &Buildable,
        builder: &Builder,
        child: Option<&OwnedWidget>,
        tag: &str,
        parser: &mut dyn BuildableParser,
    ) -> Result<(), BuilderError> {
        self.0
            .push(format!("custom_tag_end({},{tag})", named(child)));
        Default_.custom_tag_end(object, builder, child, tag, parser)
    }

    fn custom_finished(
        &self,
        object: &Buildable,
        builder: &Builder,
        child: Option<&OwnedWidget>,
        tag: &str,
        parser: &mut dyn BuildableParser,
    ) -> Result<(), BuilderError> {
        self.0
            .push(format!("custom_finished({},{tag})", named(child)));
        Default_.custom_finished(object, builder, child, tag, parser)
    }

    fn set_name(&self, object: &Buildable, name: &str) -> Result<(), BuilderError> {
        self.0.push(format!("set_name({name})"));
        Default_.set_name(object, name)
    }
}

#[test]
fn buildable_wrappers_and_class_methods_take_edge_tags_and_names_live_and_destroyed_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("buildable wrappers and class methods");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        for vfunc in [false, true] {
            for destroyed in [false, true] {
                let who = format!(
                    "{} {}",
                    if vfunc { "vfunc" } else { "box" },
                    if destroyed { "destroyed" } else { "live" }
                );
                let builder = Builder::new();
                let layout = WidgetBox::new(BoxOrientation::Horizontal, 0);
                if destroyed {
                    layout.widget().destroy();
                }
                let object = OwnedWidget::new(layout.clone());
                let b = if vfunc {
                    Buildable::with_class(object, Rc::new(Logging(log.clone())))
                } else {
                    Buildable::new(object)
                };
                log.clear();
                let row = |rows: &mut Rows, call: &str, value: String| {
                    rows.check("bable", &who, call, format!("{value}|{}", log.take()));
                };
                if vfunc {
                    let made = b
                        .construct_child(&builder, "made")
                        .map_or("null".to_owned(), |w| {
                            w.widget_state().style_class().get_type_name().to_owned()
                        });
                    row(&mut rows, "construct_child made", made);
                }
                let label = Label::new("c");
                label.widget().set_name(Some("c")).unwrap();
                let child = OwnedWidget::new(label);
                for (call, child) in [
                    ("custom_tag_end bogus no child", None),
                    ("custom_tag_end bogus child", Some(&child)),
                ] {
                    let _ = b.custom_tag_end(&builder, child, "bogus", &mut Quiet);
                    row(&mut rows, call, "done".to_owned());
                }
                for (call, child) in [
                    ("custom_finished bogus no child", None),
                    ("custom_finished bogus child", Some(&child)),
                ] {
                    let _ = b.custom_finished(&builder, child, "bogus", &mut Quiet);
                    row(&mut rows, call, "done".to_owned());
                }
                for (call, name) in [
                    ("set_name spaces", "a name with spaces"),
                    ("set_name utf8", "\u{fc}n\u{ef}"),
                ] {
                    let _ = b.set_name(name);
                    let got = b.get_name().unwrap_or_else(|| "null".to_owned());
                    row(&mut rows, call, got);
                }
            }
        }
        sweep.finish();
    });
}

fn adjustment_value(builder: &Builder) -> String {
    match builder.get_object("adj") {
        Some(BuilderObject::Object(object)) => object
            .downcast_ref::<Adjustment>()
            .map_or("?".to_owned(), |a| format!("{:.1}", a.get_value())),
        _ => "null".to_owned(),
    }
}

fn label_text(widget: &OwnedWidget) -> String {
    widget
        .downcast_ref::<Label>()
        .map_or("?".to_owned(), Label::text)
}

#[test]
fn builder_constructor_application_and_resource_builds_follow_their_states_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("builder states");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let b = Builder::new();
        let present = |found: bool| if found { "object" } else { "null" };
        rows.check(
            "builder",
            "new",
            "get_object empty",
            present(b.get_object("").is_some()),
        );
        rows.check(
            "builder",
            "new",
            "get_object unknown",
            present(b.get_object("nosuch").is_some()),
        );
        rows.check(
            "builder",
            "new",
            "get_objects",
            b.get_objects().len().to_string(),
        );
        rows.check(
            "builder",
            "new",
            "translation domain",
            b.get_translation_domain()
                .unwrap_or_else(|| "null".to_owned()),
        );
        rows.check(
            "builder",
            "new",
            "application",
            if b.get_application().is_some() {
                "app"
            } else {
                "null"
            },
        );
        let runtime = ApplicationRuntime::default();
        let app_named = |id: &str| {
            Application::with_flags(Some(id), ApplicationFlags::NON_UNIQUE, &runtime).unwrap()
        };
        for state in ["fresh", "loaded", "object_destroyed"] {
            let bb = Builder::new();
            if state != "fresh" {
                bb.add_from_string(UI2).unwrap();
            }
            if state == "object_destroyed" {
                bb.get_widget("l").unwrap().widget_state().destroy();
            }
            let app = app_named("org.s05.Builder");
            let same = |bb: &Builder, app: &Application| {
                if bb
                    .get_application()
                    .is_some_and(|got| got.same_application(app))
                {
                    "same"
                } else {
                    "other"
                }
            };
            bb.set_application(Some(&app));
            rows.check("builder", state, "set_application", same(&bb, &app));
            let kept = app.clone();
            drop(app);
            rows.check(
                "builder",
                state,
                "application after app unref",
                same(&bb, &kept),
            );
            let other = app_named("org.s05.Other");
            bb.set_application(Some(&other));
            rows.check("builder", state, "replace application", same(&bb, &other));
        }
        let resources = BuilderResources::new([(RESOURCE.to_owned(), S05_UI.to_owned())]).unwrap();
        let r = Builder::new_from_resource(RESOURCE, resources.clone()).unwrap();
        let label = r.get_widget("label").expect("the label is built");
        rows.check(
            "builder",
            "resource",
            "built",
            format!(
                "{} {} {}",
                label_text(&label),
                if r.get_widget("win").is_some() {
                    "win"
                } else {
                    "null"
                },
                adjustment_value(&r)
            ),
        );
        let adj = r.get_object("adj");
        r.get_widget("win").unwrap().widget_state().destroy();
        rows.check(
            "builder",
            "resource",
            "window destroyed",
            format!(
                "{} {}",
                if r.get_widget("label").is_some() {
                    "label"
                } else {
                    "null"
                },
                if r.get_widget("win").is_some() {
                    "win"
                } else {
                    "null"
                }
            ),
        );
        drop(r);
        let value = match &adj {
            Some(BuilderObject::Object(object)) => object
                .downcast_ref::<Adjustment>()
                .map_or("?".to_owned(), |a| format!("{:.1}", a.get_value())),
            _ => "null".to_owned(),
        };
        rows.check(
            "builder",
            "resource",
            "builder dropped",
            format!("{} {value}", label_text(&label)),
        );
        let again = Builder::new_from_resource(RESOURCE, resources).unwrap();
        let fresh = again
            .get_widget("label")
            .is_some_and(|other| !other.shares_object_with(&label));
        rows.check(
            "builder",
            "resource",
            "built again",
            if fresh { "new" } else { "same" },
        );
        let empty = BuilderResources::new(Vec::<(String, String)>::new()).unwrap();
        let unregistered = match Builder::new_from_resource(RESOURCE, empty) {
            Err(BuilderError::ResourceNotFound(_)) => UNREGISTERED,
            Err(_) => "error",
            Ok(_) => "builder",
        };
        rows.check_named(
            "builder",
            "resource",
            "unregistered",
            unregistered,
            UNREGISTERED,
        );
        sweep.finish();
    });
}
