//! Module: hex_toolkit.tests.verify_gtk.r01.templates
//! Purpose: Verify composite widget templates: template children, bound callbacks, lookups by
//! unknown name or foreign class, in every lifecycle phase and for a later instance.
//! Created: 2026-11-25
//! Architecture: A TplBox class derived from GtkBox's class sets a template with a label and a
//! button whose clicked signal names a bound callback, binds both children, and each instance
//! runs init_template, as the probe's instance init does. Rows are compared with
//! probes/templates.out from V/probes/gtk2-r01/templates.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::widget::{Button, Label, WidgetStyleClass, WidgetTemplateCallback};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::WidgetPathTypes;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/templates.out");
const KEY_FIELDS: usize = 2;
const XML: &str = "<interface><template class=\"TplBox\" parent=\"GtkBox\">\
    <child><object class=\"GtkLabel\" id=\"label\"><property name=\"label\">hi</property></object></child>\
    <child><object class=\"GtkButton\" id=\"button\"><signal name=\"clicked\" handler=\"on_clicked\"/></object></child>\
    </template></interface>";
const SECOND: &str = "second instance";

struct Template {
    class: WidgetStyleClass,
    foreign: WidgetStyleClass,
    clicks: Rc<Cell<u32>>,
}

fn template() -> Template {
    let foreign = WidgetBox::new(BoxOrientation::Vertical, 0)
        .widget()
        .style_class();
    let types = WidgetPathTypes::new();
    let class = WidgetStyleClass::new(&types, "TplBox", "box", Some(&foreign)).unwrap();
    class.set_template(XML).unwrap();
    class
        .bind_template_child_full("label", false, None)
        .unwrap();
    class
        .bind_template_child_full("button", false, None)
        .unwrap();
    let clicks = Rc::new(Cell::new(0));
    let counter = clicks.clone();
    let callback: WidgetTemplateCallback = Rc::new(move |_, _| counter.set(counter.get() + 1));
    class
        .bind_template_callback_full("on_clicked", callback)
        .unwrap();
    Template {
        class,
        foreign,
        clicks,
    }
}

fn rows(
    template: &Template,
    instance: &WidgetBox,
    label: &str,
    sweep: &mut Sweep,
    table: &ProbeTable,
) {
    let widget = instance.widget();
    let child = |name: &str| {
        widget
            .get_template_child(&template.class, name)
            .ok()
            .flatten()
    };
    let text = child("label")
        .and_then(|object| object.widget_ref::<Label>().map(Label::text))
        .unwrap_or_else(|| "null".to_owned());
    let button = child("button").and_then(|object| object.widget_ref::<Button>().cloned());
    template.clicks.set(0);
    if let Some(button) = &button {
        let _ = button.clicked();
    }
    let found = |present: bool| if present { "found" } else { "null" }.to_owned();
    let foreign = widget
        .get_template_child(&template.foreign, "label")
        .ok()
        .flatten()
        .is_some();
    let children = instance.snapshot().children.len();
    let got = [
        ("label", text),
        ("button", found(button.is_some())),
        ("clicked", template.clicks.get().to_string()),
        ("missing", found(child("missing").is_some())),
        ("foreign class", found(foreign)),
        ("children", children.to_string()),
    ];
    for (step, value) in got {
        sweep.check(
            step,
            label,
            value.as_str(),
            table.want(&format!("{label}|{step}")),
        );
    }
}

#[test]
fn template_children_callbacks_and_lookups_follow_gtk_in_every_phase_and_for_later_instances() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let template = template();
        let mut sweep = Sweep::new("templates");
        for phase in Phase::WITH_OWNER_DROP {
            let instance =
                WidgetBox::with_style_class(BoxOrientation::Vertical, 0, template.class.clone());
            instance
                .widget()
                .init_template()
                .expect("the template initializes");
            let _placed = scene.place(&OwnedWidget::new(instance.clone()), phase);
            rows(&template, &instance, phase.label(), &mut sweep, &table);
        }
        let again =
            WidgetBox::with_style_class(BoxOrientation::Vertical, 0, template.class.clone());
        again
            .widget()
            .init_template()
            .expect("a later instance initializes");
        rows(&template, &again, SECOND, &mut sweep, &table);
        sweep.finish();
    });
}
