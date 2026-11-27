//! Module: hex_toolkit.tests.verify_smoke.s01.accelerators
//! Purpose: Smoke AccelGroup, AccelLabel, AccelMap, BindingSet/Entry and the shortcuts widgets.
//! Created: 2026-11-13
//! Architecture: Groups, maps and binding sets are exercised as plain objects with a recording
//! binding target; labels and shortcuts widgets also run the shared offscreen lifecycle.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::accelerator::{
    ACCEL_CONTROL, ACCEL_SHIFT, AcceleratorClosure, AcceleratorFlags, AcceleratorGroup,
    AcceleratorKey, AcceleratorLabel, AcceleratorMap, AcceleratorPolicy, AcceleratorTarget,
    ShortcutDirection, ShortcutLabel, ShortcutType, ShortcutsGroup, ShortcutsGroupValue,
    ShortcutsSection, ShortcutsSectionValue, ShortcutsShortcut, ShortcutsShortcutValue,
};
use hex_toolkit::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{BindingArgument, BindingError, BindingRegistry, BindingSignal, BindingTarget};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const KEY_N: u32 = 0x6e;
const KEY_P: u32 = 0x70;
const KEY_S: u32 = 0x73;
const KEY_UPPER_S: u32 = 0x53;
const KEY_X: u32 = 0x78;
const KEY_Y: u32 = 0x79;
const OPEN_PATH: &str = "<Smoke>/File/Open";
const HIDDEN_PATH: &str = "<Smoke>/Hidden/Item";
const MAP_LINE: &str = "(gtk_accel_path \"<Smoke>/Edit/Copy\" \"<Control>c\")\n";
const KEY_C: u32 = 0x63;
const DEFAULT_SECTION_MAX_HEIGHT: usize = 15;

fn control(keyval: u32) -> AcceleratorKey {
    AcceleratorKey {
        keyval,
        modifiers: ACCEL_CONTROL,
    }
}

fn counting_closure(count: &Rc<Cell<u32>>) -> AcceleratorClosure {
    let count = count.clone();
    AcceleratorClosure::new(move |_| {
        count.set(count.get() + 1);
        true
    })
}

fn size_group() -> SizeGroup {
    SizeGroupRegistry::new()
        .create_group(SizeGroupMode::Horizontal)
        .unwrap()
}

/// Records every binding signal by name; the sets are tried in the listed order.
struct RecordingTarget {
    sets: Vec<String>,
    emitted: RefCell<Vec<BindingSignal>>,
}

impl BindingTarget for RecordingTarget {
    fn emit_binding_action(&self, signal: &BindingSignal) -> Result<bool, BindingError> {
        self.emitted.borrow_mut().push(signal.clone());
        Ok(true)
    }

    fn binding_sets(&self) -> Vec<String> {
        self.sets.clone()
    }
}

#[test]
fn accel_group_defaults_lock_and_entries() {
    let policy = AcceleratorPolicy::default();
    let group = AcceleratorGroup::new(&policy);
    assert!(!group.get_is_locked());
    assert_eq!(group.get_modifier_mask(), policy.get_default_mod_mask());
    assert_ne!(group.get_modifier_mask() & ACCEL_CONTROL, 0);

    let lock_events = Rc::new(RefCell::new(Vec::new()));
    let sink = lock_events.clone();
    group.connect_lock_changed(move |locked| sink.borrow_mut().push(*locked));
    group.lock();
    group.lock();
    assert!(group.get_is_locked());
    group.unlock().unwrap();
    assert!(group.get_is_locked(), "locks nest");
    group.unlock().unwrap();
    assert!(!group.get_is_locked());
    assert!(group.unlock().is_err(), "unbalanced unlock is refused");
    assert_eq!(*lock_events.borrow(), vec![true, false]);

    let activations = Rc::new(Cell::new(0));
    let closure = counting_closure(&activations);
    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    group.connect_changed(move |_| counter.set(counter.get() + 1));
    group
        .connect(control(KEY_S), AcceleratorFlags::VISIBLE, &closure)
        .unwrap();
    assert_eq!(changes.get(), 1);
    assert!(
        closure
            .group()
            .is_some_and(|owner| owner.same_group(&group))
    );
    assert_eq!(group.query(control(KEY_S)).len(), 1);
    let found = group.find(|entry| entry.closure.id() == closure.id());
    assert_eq!(found.map(|entry| entry.key), Some(control(KEY_S)));
    let target = AcceleratorTarget::new(());
    assert!(group.activate(&target, control(KEY_S)));
    assert_eq!(activations.get(), 1);
    assert!(!group.activate(&target, control(KEY_X)));

    assert!(group.disconnect_key(control(KEY_S)));
    assert!(group.query(control(KEY_S)).is_empty());
    assert!(!group.disconnect(Some(&closure)), "already disconnected");
    assert_eq!(changes.get(), 2);
    let zero = AcceleratorKey {
        keyval: 0,
        modifiers: 0,
    };
    assert!(
        group
            .connect(zero, AcceleratorFlags::VISIBLE, &closure)
            .is_err()
    );
}

#[test]
fn accel_map_entries_locks_filters_and_persistence() {
    let policy = AcceleratorPolicy::default();
    let map = AcceleratorMap::new(policy.clone());
    let changes = NameLog::default();
    let sink = changes.clone();
    map.connect_changed(move |entry| sink.push(&entry.path));

    map.add_entry(OPEN_PATH, control(KEY_N)).unwrap();
    let entry = map.lookup_entry(OPEN_PATH).unwrap().expect("entry");
    assert_eq!(entry.key, control(KEY_N));
    assert!(!entry.differs_from_default());
    assert!(map.add_entry("File/Open", control(KEY_N)).is_err());
    assert!(map.lookup_entry("<Smoke>/Missing").unwrap().is_none());

    assert!(map.change_entry(OPEN_PATH, control(KEY_P), true).unwrap());
    assert!(!map.change_entry(OPEN_PATH, control(KEY_P), true).unwrap());
    assert_eq!(changes.count(OPEN_PATH), 2);
    map.lock_path(OPEN_PATH).unwrap();
    assert!(!map.change_entry(OPEN_PATH, control(KEY_S), true).unwrap());
    map.unlock_path(OPEN_PATH).unwrap();
    assert!(map.change_entry(OPEN_PATH, control(KEY_S), true).unwrap());

    map.add_entry(HIDDEN_PATH, control(KEY_X)).unwrap();
    map.add_filter("<Smoke>/Hidden/*");
    let mut filtered = Vec::new();
    map.foreach(|entry| filtered.push(entry.path.clone()));
    let mut all = Vec::new();
    map.foreach_unfiltered(|entry| all.push(entry.path.clone()));
    assert_eq!(filtered, vec![OPEN_PATH.to_owned()]);
    assert_eq!(all.len(), 2);

    let mut saved = Vec::new();
    map.save_fd(&mut saved).unwrap();
    let text = String::from_utf8(saved).unwrap();
    assert!(text.contains("gtk_accel_path"));
    assert!(text.contains(OPEN_PATH));
    assert!(!text.contains(HIDDEN_PATH), "filtered paths are not saved");

    let loaded = AcceleratorMap::new(policy);
    loaded.load_scanner(MAP_LINE).unwrap();
    let copy = loaded.lookup_entry("<Smoke>/Edit/Copy").unwrap().unwrap();
    assert_eq!(copy.key, control(KEY_C));
    let reread = AcceleratorMap::new(AcceleratorPolicy::default());
    reread.load_fd(&mut MAP_LINE.as_bytes()).unwrap();
    assert!(reread.lookup_entry("<Smoke>/Edit/Copy").unwrap().is_some());
    reread.load_scanner("(not_a_statement)").unwrap();

    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("smoke-s01-accel.map");
    map.save(&file).unwrap();
    let from_file = AcceleratorMap::new(AcceleratorPolicy::default());
    from_file.load(&file).unwrap();
    let restored = from_file.lookup_entry(OPEN_PATH).unwrap().unwrap();
    assert_eq!(restored.key, control(KEY_S));
    std::fs::remove_file(&file).unwrap();
    assert!(map.get().lookup_entry(OPEN_PATH).unwrap().is_some());
}

#[test]
fn accel_group_follows_map_through_path() {
    let policy = AcceleratorPolicy::default();
    let map = AcceleratorMap::new(policy.clone());
    let group = AcceleratorGroup::new(&policy);
    let activations = Rc::new(Cell::new(0));
    let closure = counting_closure(&activations);
    map.add_entry(OPEN_PATH, control(KEY_N)).unwrap();
    group.connect_by_path(&map, OPEN_PATH, &closure).unwrap();
    assert_eq!(group.query(control(KEY_N)).len(), 1);
    map.change_entry(OPEN_PATH, control(KEY_P), true).unwrap();
    assert!(group.query(control(KEY_N)).is_empty());
    assert_eq!(group.query(control(KEY_P)).len(), 1);
    assert!(group.activate(&AcceleratorTarget::new(()), control(KEY_P)));
    assert_eq!(activations.get(), 1);
    assert!(
        group
            .connect_by_path(&map, "no-path", &counting_closure(&activations))
            .is_err()
    );
}

#[test]
fn accel_label_accel_closure_widget_and_lifecycle() {
    on_scenario_stack(|| {
        let policy = AcceleratorPolicy::default();
        let label = AcceleratorLabel::new("Save", policy.clone()).unwrap();
        assert_eq!(label.label().label(), "Save");
        assert_eq!(label.get_accel().keyval, 0);
        assert_eq!(label.get_accel_width(), 0);
        assert!(label.get_accel_widget().is_none());
        assert_eq!(label.accelerator_label().text(), "");
        let log = NameLog::default();
        let sink = log.clone();
        label.connect_changed(move |name| sink.push(name));

        label.set_accel(control(KEY_S)).unwrap();
        assert_eq!(label.get_accel(), control(KEY_S));
        assert!(!label.accelerator_label().text().is_empty());
        assert!(!label.refetch().unwrap(), "refetch always returns false");

        let detached = AcceleratorClosure::new(|_| true);
        assert!(label.set_accel_closure(Some(detached)).is_err());
        let group = AcceleratorGroup::new(&policy);
        let closure = AcceleratorClosure::new(|_| true);
        group
            .connect(control(KEY_X), AcceleratorFlags::VISIBLE, &closure)
            .unwrap();
        label.set_accel_closure(Some(closure.clone())).unwrap();
        label.set_accel_closure(Some(closure)).unwrap();
        assert_eq!(log.count("accel-closure"), 1);

        let button = Button::new("target");
        label.set_accel_widget(Some(&button.widget())).unwrap();
        label.set_accel_widget(Some(&button.widget())).unwrap();
        let widget = label.get_accel_widget().expect("accel widget");
        assert!(same_widget(&widget, &button.widget()));
        assert_eq!(log.count("accel-widget"), 1);
        label.set_accel_widget(None).unwrap();
        assert!(label.get_accel_widget().is_none());

        OffscreenHost::cycle(&OwnedWidget::new(label.clone()));
        assert!(label.get_accel_widget().is_none());
        assert_eq!(label.get_accel(), control(KEY_S));
    });
}

#[test]
fn binding_sets_registry_signals_skip_and_parse() {
    let registry = BindingRegistry::new(AcceleratorPolicy::default());
    let set = registry.new_set("SmokeSet").unwrap();
    assert_eq!(set.name(), "SmokeSet");
    assert_eq!(
        registry.new_set("SmokeSet").err(),
        Some(BindingError::DuplicateSet)
    );
    assert_eq!(registry.new_set("").err(), Some(BindingError::InvalidName));
    assert!(registry.find("SmokeSet").is_some());
    assert!(registry.find("Missing").is_none());
    let by_class = registry.by_class("GtkSmoke").unwrap();
    assert_eq!(by_class.name(), "GtkSmoke");
    assert!(registry.find("GtkSmoke").is_some());

    let target = RecordingTarget {
        sets: vec!["SmokeSet".to_owned()],
        emitted: RefCell::new(Vec::new()),
    };
    set.add_signal(
        KEY_X,
        ACCEL_CONTROL,
        "move-cursor",
        &[BindingArgument::Integer(1)],
    );
    set.add_signall(
        KEY_X,
        ACCEL_CONTROL,
        BindingSignal {
            name: "select-all".to_owned(),
            arguments: Vec::new(),
        },
    );
    set.add_path(0, "*", 0);
    assert!(registry.activate(&target, KEY_X, ACCEL_CONTROL).unwrap());
    let names: Vec<_> = target
        .emitted
        .borrow()
        .iter()
        .map(|signal| signal.name.clone())
        .collect();
    assert_eq!(names, ["move-cursor", "select-all"]);
    assert!(set.activate(&target, KEY_X, ACCEL_CONTROL).unwrap());
    assert!(set.remove(KEY_X, ACCEL_CONTROL));
    assert!(!set.remove(KEY_X, ACCEL_CONTROL));
    assert!(!registry.activate(&target, KEY_X, ACCEL_CONTROL).unwrap());

    set.add_signal_from_string("bind \"<Control>y\" { \"copy-clipboard\" () }")
        .unwrap();
    target.emitted.borrow_mut().clear();
    assert!(registry.activate(&target, KEY_Y, ACCEL_CONTROL).unwrap());
    assert_eq!(target.emitted.borrow()[0].name, "copy-clipboard");
    set.skip(KEY_Y, ACCEL_CONTROL);
    assert!(!registry.activate(&target, KEY_Y, ACCEL_CONTROL).unwrap());
    assert!(set.add_signal_from_string("bogus").is_err());
    assert!(set.add_signal_from_string("bind \"<Control>y\" {").is_err());
}

#[test]
fn shortcut_label_defaults_round_trip_and_lifecycle() {
    on_scenario_stack(|| {
        let policy = AcceleratorPolicy::default();
        let empty = ShortcutLabel::new(None, policy.clone()).unwrap();
        assert!(empty.get_accelerator().is_none());
        assert!(empty.get_disabled_text().is_none());
        let parts = empty.parts();
        assert_eq!(
            parts.len(),
            1,
            "GTK shows one dim label with the disabled text"
        );
        assert_eq!(parts[0].text, "");

        let label = ShortcutLabel::new(Some("<Control>q"), policy).unwrap();
        assert_eq!(label.get_accelerator().as_deref(), Some("<Control>q"));
        assert!(!label.parts().is_empty());
        let log = NameLog::default();
        let sink = log.clone();
        label.connect_property_notify(move |name| sink.push(name));
        label.set_accelerator(Some("<Shift>F1")).unwrap();
        label.set_accelerator(Some("<Shift>F1")).unwrap();
        label.set_disabled_text(Some("Off")).unwrap();
        label.set_disabled_text(Some("Off")).unwrap();
        assert_eq!(log.count("accelerator"), 1);
        assert_eq!(log.count("disabled-text"), 1);
        assert_eq!(
            label.property("disabled-text").unwrap().as_deref(),
            Some("Off")
        );
        assert!(label.property("bogus").is_err());

        OffscreenHost::cycle(&OwnedWidget::new(label.clone()));
        assert_eq!(label.get_accelerator().as_deref(), Some("<Shift>F1"));
    });
}

#[test]
fn shortcuts_shortcut_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let shortcut =
            ShortcutsShortcut::new(Some("<Control>n"), "New", AcceleratorPolicy::default())
                .unwrap();
        let text = |name: &str| match shortcut.property(name).unwrap() {
            ShortcutsShortcutValue::Title(text) => Some(text),
            ShortcutsShortcutValue::Subtitle(text)
            | ShortcutsShortcutValue::ActionName(text)
            | ShortcutsShortcutValue::Accelerator(text) => text,
            _ => panic!("{name} is text"),
        };
        let flag = |name: &str| match shortcut.property(name).unwrap() {
            ShortcutsShortcutValue::Boolean(value) => value,
            _ => panic!("{name} is boolean"),
        };
        assert_eq!(text("title").as_deref(), Some("New"));
        assert_eq!(text("accelerator").as_deref(), Some("<Control>n"));
        assert_eq!(text("subtitle").as_deref(), Some(""));
        assert_eq!(text("action-name"), None);
        assert!(!flag("subtitle-set"));
        assert!(!flag("icon-set"));
        assert!(matches!(
            shortcut.property("icon").unwrap(),
            ShortcutsShortcutValue::Icon(None)
        ));
        assert!(matches!(
            shortcut.property("direction").unwrap(),
            ShortcutsShortcutValue::Direction(ShortcutDirection::Both)
        ));
        assert!(matches!(
            shortcut.property("shortcut-type").unwrap(),
            ShortcutsShortcutValue::Kind(ShortcutType::Accelerator)
        ));
        assert!(matches!(
            shortcut.property("accel-size-group").unwrap(),
            ShortcutsShortcutValue::SizeGroup(None)
        ));

        let log = NameLog::default();
        let sink = log.clone();
        shortcut.connect_property_notify(move |name| sink.push(name));
        let assignments = [
            ("title", ShortcutsShortcutValue::Title("Create".to_owned())),
            (
                "subtitle",
                ShortcutsShortcutValue::Subtitle(Some("A new file".to_owned())),
            ),
            (
                "action-name",
                ShortcutsShortcutValue::ActionName(Some("app.new".to_owned())),
            ),
            (
                "direction",
                ShortcutsShortcutValue::Direction(ShortcutDirection::RightToLeft),
            ),
            (
                "accelerator",
                ShortcutsShortcutValue::Accelerator(Some("<Control>m".to_owned())),
            ),
            (
                "title-size-group",
                ShortcutsShortcutValue::SizeGroup(Some(size_group())),
            ),
        ];
        for (name, value) in assignments {
            shortcut.set_property(name, value).unwrap();
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(text("title").as_deref(), Some("Create"));
        assert_eq!(text("subtitle").as_deref(), Some("A new file"));
        assert!(
            flag("subtitle-set"),
            "an explicit subtitle sets subtitle-set"
        );
        assert_eq!(text("action-name").as_deref(), Some("app.new"));
        assert_eq!(text("accelerator").as_deref(), Some("<Control>m"));
        shortcut
            .set_property(
                "shortcut-type",
                ShortcutsShortcutValue::Kind(ShortcutType::GesturePinch),
            )
            .unwrap();
        assert!(matches!(
            shortcut.property("shortcut-type").unwrap(),
            ShortcutsShortcutValue::Kind(ShortcutType::GesturePinch)
        ));
        assert!(shortcut.property("bogus").is_err());
        assert!(
            shortcut
                .set_property("title", ShortcutsShortcutValue::Boolean(true))
                .is_err()
        );

        OffscreenHost::cycle(&OwnedWidget::new(shortcut.clone()));
        assert_eq!(text("title").as_deref(), Some("Create"));
    });
}

#[test]
fn shortcuts_group_and_section_properties() {
    on_scenario_stack(|| {
        let group = ShortcutsGroup::new("Editing").unwrap();
        assert!(matches!(
            group.property("title").unwrap(),
            ShortcutsGroupValue::Title(title) if title == "Editing"
        ));
        assert!(matches!(
            group.property("view").unwrap(),
            ShortcutsGroupValue::View(None)
        ));
        assert!(matches!(
            group.property("height").unwrap(),
            ShortcutsGroupValue::Height(1)
        ));
        let row = ShortcutsShortcut::new(Some("<Control>c"), "Copy", AcceleratorPolicy::default())
            .unwrap();
        group.add(&row).unwrap();
        assert_eq!(group.rows().len(), 1);
        assert!(matches!(
            group.property("height").unwrap(),
            ShortcutsGroupValue::Height(2)
        ));
        let sizes = size_group();
        group
            .set_property(
                "accel-size-group",
                ShortcutsGroupValue::SizeGroup(Some(sizes)),
            )
            .unwrap();
        assert!(matches!(
            row.property("accel-size-group").unwrap(),
            ShortcutsShortcutValue::SizeGroup(Some(_))
        ));
        group
            .set_property("view", ShortcutsGroupValue::View(Some("files".to_owned())))
            .unwrap();
        group
            .set_property("title", ShortcutsGroupValue::Title("Edit".to_owned()))
            .unwrap();
        assert!(matches!(
            group.property("view").unwrap(),
            ShortcutsGroupValue::View(Some(view)) if view == "files"
        ));
        assert!(group.property("bogus").is_err());

        let section = ShortcutsSection::new(Some("main"), "Main").unwrap();
        assert_eq!(
            section.property("section-name").unwrap(),
            ShortcutsSectionValue::SectionName(Some("main".to_owned()))
        );
        assert_eq!(
            section.property("title").unwrap(),
            ShortcutsSectionValue::Title("Main".to_owned())
        );
        assert_eq!(
            section.property("view-name").unwrap(),
            ShortcutsSectionValue::ViewName(None)
        );
        assert_eq!(
            section.property("max-height").unwrap(),
            ShortcutsSectionValue::MaxHeight(DEFAULT_SECTION_MAX_HEIGHT)
        );
        let log = NameLog::default();
        let sink = log.clone();
        section.connect_property_notify(move |name| sink.push(name));
        for _ in 0..2 {
            section
                .set_property("max-height", ShortcutsSectionValue::MaxHeight(4))
                .unwrap();
            section
                .set_property(
                    "view-name",
                    ShortcutsSectionValue::ViewName(Some("files".to_owned())),
                )
                .unwrap();
        }
        section
            .set_property("title", ShortcutsSectionValue::Title("Primary".to_owned()))
            .unwrap();
        assert_eq!(log.count("max-height"), 1);
        assert_eq!(log.count("view-name"), 1);
        assert_eq!(log.count("title"), 1);
        assert_eq!(
            section.property("max-height").unwrap(),
            ShortcutsSectionValue::MaxHeight(4)
        );
        section.add(&group).unwrap();
        assert_eq!(section.groups().len(), 1);
        assert!(section.add(&group).is_err(), "a group joins one section");
    });
}

#[test]
fn shortcuts_group_maps_offscreen() {
    on_scenario_stack(|| {
        let group = ShortcutsGroup::new("Editing").unwrap();
        let row = ShortcutsShortcut::new(Some("<Control>c"), "Copy", AcceleratorPolicy::default())
            .unwrap();
        group.add(&row).unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(group.clone()));
        assert!(group.rows().is_empty(), "destroyed rows are forgotten");
    });
}

#[test]
fn shortcuts_section_with_group_maps_offscreen() {
    on_scenario_stack(|| {
        let section = ShortcutsSection::new(Some("main"), "Main").unwrap();
        section
            .add(&ShortcutsGroup::new("Editing").unwrap())
            .unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(section.clone()));
        assert_eq!(
            section.property("title").unwrap(),
            ShortcutsSectionValue::Title("Main".to_owned())
        );
    });
}

#[test]
fn accel_group_shift_detail_is_case_folded() {
    let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    let closure = AcceleratorClosure::new(|_| true);
    let upper = AcceleratorKey {
        keyval: KEY_UPPER_S,
        modifiers: ACCEL_CONTROL | ACCEL_SHIFT,
    };
    group
        .connect(upper, AcceleratorFlags::VISIBLE, &closure)
        .unwrap();
    let stored = group.find(|_| true).expect("entry").key;
    assert_eq!(
        stored.keyval, KEY_S,
        "gtk_accel_group_connect lowers the keyval"
    );
}
