//! Module: hex_toolkit.tests.verify_gtk.s01.props
//! Purpose: Sweep the property lifecycle leftovers of the simple controls against GTK 3.24:
//! Actionable action-target, Misc yalign, ModelButton icon, RadioButton group, ScaleButton
//! adjustment and Expander label-widget, read and written twice in every phase.
//! Created: 2026-11-30
//! Architecture: probes/props3.out (V/probes/gtk3-s01/props3.c, the gtk-k08 property row format:
//! default|after|first notifies|equal-write notifies). The write-only radio group shows its group
//! length; the scale button adjustment shows its upper bound. Destroyed rows are terminal destroy.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, refused};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::action::{Actionable, ActionableProperty, ActionablePropertyValue};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::expander::{Expander, ExpanderProperty, ExpanderPropertyValue};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::image::ImageGicon;
use hex_toolkit::misc::{Arrow, ArrowType, MiscValue};
use hex_toolkit::model_button::{ModelButton, ModelButtonValue};
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::scale_button::{ScaleButton, ScaleButtonValue};
use hex_toolkit::variant::VariantValue;
use hex_toolkit::widget::{Button, Label, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/props3.out");
const ICON_NAME: &str = "document-open";
const BUTTON_ICON_SIZE: i32 = 4;
/// GTK crashes writing a destroyed expander's label widget; the destroy cascade already removed
/// that child (gtk_container_destroy), so HexTk's refused row reads none.
const DESTROYED_EXPANDER: &str = "null|null|[]|[]";
const PROPERTIES: [(&str, &str); 6] = [
    ("actionable", "action-target"),
    ("misc", "yalign"),
    ("model", "icon"),
    ("radio", "group"),
    ("scale-button", "adjustment"),
    ("expander", "label-widget"),
];

enum Subject {
    Actionable(Button),
    Misc(Arrow),
    Model(ModelButton),
    Radio(RadioButton, RadioButton),
    ScaleButton(ScaleButton, Adjustment),
    Expander(Expander, Label),
}

impl Subject {
    fn make(class: &str) -> Self {
        match class {
            "actionable" => Self::Actionable(Button::new("Go")),
            "misc" => Self::Misc(Arrow::new(ArrowType::Up, FrameShadowType::Out)),
            "model" => Self::Model(ModelButton::new().unwrap()),
            "radio" => Self::Radio(RadioButton::new("R"), RadioButton::new("O")),
            "scale-button" => Self::ScaleButton(
                ScaleButton::new(BUTTON_ICON_SIZE, 0.0, 100.0, 2.0, &[], None).unwrap(),
                Adjustment::new(5.0, 0.0, 50.0, 1.0, 5.0, 0.0).unwrap(),
            ),
            _ => Self::Expander(Expander::new(Some("E")).unwrap(), Label::new("L")),
        }
    }

    fn widget(&self) -> WidgetState {
        match self {
            Self::Actionable(w) => w.widget().clone(),
            Self::Misc(w) => w.widget(),
            Self::Model(w) => w.widget(),
            Self::Radio(w, _) => w.widget(),
            Self::ScaleButton(w, _) => w.widget(),
            Self::Expander(w, _) => w.widget(),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Actionable(w) => OwnedWidget::new(w.clone()),
            Self::Misc(w) => OwnedWidget::new(w.clone()),
            Self::Model(w) => OwnedWidget::new(w.button()),
            Self::Radio(w, _) => OwnedWidget::new(w.clone()),
            Self::ScaleButton(w, _) => OwnedWidget::new(w.clone()),
            Self::Expander(w, _) => OwnedWidget::new(w.clone()),
        }
    }

    fn show(&self) -> String {
        match self {
            Self::Actionable(b) => {
                let target = b.get_action_target_value();
                match target
                    .as_ref()
                    .and_then(|t| t.downcast_ref::<VariantValue>())
                {
                    Some(value) => value.to_canonical_text().unwrap_or_else(|_| "?".to_owned()),
                    None => "null".to_owned(),
                }
            }
            Self::Misc(a) => format!("{:.3}", a.misc().get_alignment().1),
            Self::Model(m) => match m.get_property("icon") {
                Ok(ModelButtonValue::Icon(Some(_))) => "object".to_owned(),
                _ => "null".to_owned(),
            },
            Self::Radio(r, _) => r
                .get_group()
                .and_then(|group| group.members())
                .map_or(0, |members| members.len())
                .to_string(),
            Self::ScaleButton(s, _) => format!("{:.1}", s.get_adjustment().get_upper()),
            Self::Expander(e, _) => match e.label_widget() {
                Some(_) => "object".to_owned(),
                None => "null".to_owned(),
            },
        }
    }

    fn write(&self) {
        match self {
            Self::Actionable(b) => {
                let target: Rc<dyn std::any::Any> = Rc::new(VariantValue::Int32(7));
                let value = ActionablePropertyValue::Target(Some(target));
                let _ = b.set_action_property(ActionableProperty::ActionTarget, value);
            }
            Self::Misc(a) => {
                let _ = a.misc().set_property("yalign", MiscValue::Fraction(0.25));
            }
            Self::Model(m) => {
                let icon = Arc::new(ImageGicon::Themed(Arc::from([Arc::<str>::from(ICON_NAME)])));
                let _ = m.set_property("icon", ModelButtonValue::Icon(Some(icon)));
            }
            Self::Radio(r, other) => {
                if let Ok(group) = other.get_group() {
                    let _ = r.set_group(Some(&group));
                }
            }
            Self::ScaleButton(s, adjustment) => {
                let _ = s.set_property(
                    "adjustment",
                    ScaleButtonValue::Adjustment(adjustment.clone()),
                );
            }
            Self::Expander(e, label) => {
                let value = ExpanderPropertyValue::Widget(Some(OwnedWidget::new(label.clone())));
                let _ = e.set_property(ExpanderProperty::LabelWidget, value);
            }
        }
    }
}

#[test]
fn control_property_leftovers_read_write_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("control property lifecycle");
        for phase in Phase::ALL {
            for (class, name) in PROPERTIES {
                let subject = Subject::make(class);
                let _placed = scene.place(&subject.owned(), phase);
                let log = Log::default();
                let sink = log.clone();
                subject.widget().connect_notify(None, move |event| {
                    if event.name == name {
                        sink.push(&format!("n:{}", event.name));
                    }
                });
                let default = subject.show();
                subject.write();
                let after = subject.show();
                let first = log.take();
                subject.write();
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let key = format!("{class}.{}|prop:{name}", phase.label());
                let want = match (phase, table.want(&key)) {
                    (Phase::Destroyed, _) if class == "expander" => DESTROYED_EXPANDER.to_owned(),
                    (Phase::Destroyed, "crash") => {
                        // GTK crashes on these writes; the live default stays, refused, silent.
                        refused(table.want(&format!("{class}.unrealized|prop:{name}")))
                    }
                    (Phase::Destroyed, gtk) => refused(gtk),
                    (_, gtk) => gtk.to_owned(),
                };
                sweep.check(&key, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}
