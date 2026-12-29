//! Accessibility objects for widgets, containers, and top-level windows.

use crate::container::Container;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::signal::{HandlerId, Signal};
use crate::widget::{WeakWidgetState, WidgetChange, WidgetState, WidgetStateFlags};
use crate::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ACCESSIBLE_CHILD_NOT_FOUND: i32 = -1;

fn invalid_cell() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "cell accessible: invalid cell")
}

fn widget_error(error: ToolkitError) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("cell accessible: widget: {:?}", Box::new(error)))
}

#[derive(Clone)]
pub struct CellAccessibleType(Rc<()>);

impl CellAccessibleType {
    pub fn renderer() -> Self { Self(Rc::new(())) }
    pub fn same_type(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AccessibleRole(pub i32);

impl AccessibleRole {
    pub const INVALID: Self = Self(0);
    pub const CHECK_BOX: Self = Self(7);
    pub const UNKNOWN: Self = Self(66);
    pub const COMBO_BOX: Self = Self(11);
    pub(crate) const DRAWING_AREA: Self = Self(18);
    pub const ICON: Self = Self(25);
    pub const LABEL: Self = Self(28);
    pub const LAYERED_PANE: Self = Self(29);
    pub const LIST_ITEM: Self = Self(32);
    pub const TABLE: Self = Self(54);
    pub(crate) const TABLE_CELL: Self = Self(55);
    pub const PAGE_TAB: Self = Self(36);
    pub const PANEL: Self = Self(38);
    pub const PUSH_BUTTON: Self = Self(42);
    pub const RADIO_BUTTON: Self = Self(43);
    pub const STATUSBAR: Self = Self(53);
    pub const TOGGLE_BUTTON: Self = Self(61);
    pub const HEADING: Self = Self(81);
    pub const LINK: Self = Self(86);
    pub(crate) const LEVEL_BAR: Self = Self(101);
    pub(crate) const INFO_BAR: Self = Self(100);
}

struct AccessibleTypeInner {
    parent: Option<AccessibleType>,
    factory: Box<dyn Fn() -> Result<Accessible, ToolkitError>>,
}

#[derive(Clone)]
pub struct AccessibleType(Rc<AccessibleTypeInner>);

impl std::fmt::Debug for AccessibleType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AccessibleType").field(&Rc::as_ptr(&self.0)).finish()
    }
}

impl AccessibleType {
    pub(crate) fn base() -> Self {
        Self(Rc::new(AccessibleTypeInner { parent: None, factory: Box::new(|| Ok(Accessible::default())) }))
    }

    pub fn derive(&self, factory: impl Fn() -> Result<Accessible, ToolkitError> + 'static) -> Self {
        Self(Rc::new(AccessibleTypeInner { parent: Some(self.clone()), factory: Box::new(factory) }))
    }

    pub fn is_a(&self, ancestor: &Self) -> bool {
        let mut current = Some(self);
        while let Some(t) = current {
            if Rc::ptr_eq(&t.0, &ancestor.0) { return true; }
            current = t.0.parent.as_ref();
        }
        false
    }

    pub(crate) fn create(&self) -> Result<Accessible, ToolkitError> {
        let accessible = (self.0.factory)()?;
        accessible.0.type_.replace(Some(self.clone()));
        Ok(accessible)
    }
}

pub trait AccessibleClass {
    fn get_name(&self, accessible: &Accessible) -> Result<Option<String>, ToolkitError> {
        Ok(accessible.explicit_name())
    }
    fn n_children(&self, _accessible: &Accessible) -> Result<usize, ToolkitError> { Ok(0) }
    fn ref_child(&self, _accessible: &Accessible, _index: i32) -> Result<Option<Accessible>, ToolkitError> { Ok(None) }
    fn is_selected(&self, accessible: &Accessible) -> Result<bool, ToolkitError> {
        Ok(accessible.get_widget().is_some_and(|w| w.get_state_flags().contains(WidgetStateFlags::SELECTED)))
    }
    fn initialize(&self, _accessible: &Accessible, _widget: &WidgetState) -> Result<(), ToolkitError> { Ok(()) }
    fn widget_set(&self, accessible: &Accessible) -> Result<(), ToolkitError> {
        accessible.notify_defunct(false);
        Ok(())
    }
    fn widget_unset(&self, accessible: &Accessible) -> Result<(), ToolkitError> {
        accessible.notify_defunct(true);
        Ok(())
    }
    fn connect_widget_destroyed(&self, accessible: &Accessible) -> Result<(), ToolkitError> {
        accessible.connect_widget_destroyed_default();
        Ok(())
    }
    fn container_child_added(&self, _accessible: &Accessible, _container: &Container, _child: &OwnedWidget) -> Result<(), ToolkitError> { Ok(()) }
    fn container_child_removed(&self, _accessible: &Accessible, _container: &Container, _child: &OwnedWidget) -> Result<(), ToolkitError> { Ok(()) }
}

struct DefaultAccessibleClass;
impl AccessibleClass for DefaultAccessibleClass {}

struct AccessibleWidgetBinding {
    widget: WeakWidgetState,
    destroyed: Option<HandlerId>,
}

impl Drop for AccessibleWidgetBinding {
    fn drop(&mut self) {
        if let (Some(w), Some(h)) = (self.widget.upgrade(), self.destroyed.take()) {
            w.disconnect_changed(h);
        }
    }
}

#[derive(Clone)]
pub struct AccessibleSelectedChange { pub accessible: Accessible, pub selected: bool }

#[derive(Clone)]
pub struct AccessibleActiveDescendantChange { pub accessible: Accessible, pub descendant: Option<Accessible> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AccessibleChildChangeKind { Added, Removed }

#[derive(Clone)]
pub(crate) struct AccessibleChildChange {
    #[allow(dead_code)] pub accessible: Accessible,
    #[allow(dead_code)] pub child: Accessible,
    #[allow(dead_code)] pub index: i32,
    #[allow(dead_code)] pub kind: AccessibleChildChangeKind,
}

#[derive(Clone)]
pub(crate) struct AccessibleParentChange {
    #[allow(dead_code)] pub previous: Option<Accessible>,
    #[allow(dead_code)] pub current: Option<Accessible>,
}

#[doc(hidden)]
pub struct AccessibleInner {
    type_: RefCell<Option<AccessibleType>>,
    widget: RefCell<Option<AccessibleWidgetBinding>>,
    class: Rc<dyn AccessibleClass>,
    defunct: Cell<bool>,
    role: Cell<AccessibleRole>,
    role_changed: Signal<AccessibleRole>,
    name: RefCell<Option<String>>,
    name_changed: Signal<Option<String>>,
    state_changed: Signal<bool>,
    selection_changed: Signal<Accessible>,
    selected_changed: Signal<AccessibleSelectedChange>,
    active_descendant_changed: Signal<AccessibleActiveDescendantChange>,
    children_changed: Signal<AccessibleChildChange>,
    parent: RefCell<WeakAccessible>,
    parent_changed: Signal<AccessibleParentChange>,
    description: RefCell<Option<String>>,
    value: RefCell<Option<String>>,
    expanded: Cell<bool>,
    relations: RefCell<Vec<(AccessibleRelationType, WeakAccessible)>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccessibleRelationType {
    ControlledBy, ControllerFor, LabelFor, LabelledBy, MemberOf, NodeChildOf, FlowsTo, FlowsFrom,
    SubwindowOf, Embeds, EmbeddedBy, PopupFor, ParentWindowOf, DescribedBy, DescriptionFor,
    NodeParentOf, Details, DetailsFor, ErrorMessage, ErrorFor,
}

impl AccessibleRelationType {
    pub fn name(self) -> &'static str {
        match self {
            Self::ControlledBy => "controlled-by",
            Self::ControllerFor => "controller-for",
            Self::LabelFor => "label-for",
            Self::LabelledBy => "labelled-by",
            Self::MemberOf => "member-of",
            Self::NodeChildOf => "node-child-of",
            Self::FlowsTo => "flows-to",
            Self::FlowsFrom => "flows-from",
            Self::SubwindowOf => "subwindow-of",
            Self::Embeds => "embeds",
            Self::EmbeddedBy => "embedded-by",
            Self::PopupFor => "popup-for",
            Self::ParentWindowOf => "parent-window-of",
            Self::DescribedBy => "described-by",
            Self::DescriptionFor => "description-for",
            Self::NodeParentOf => "node-parent-of",
            Self::Details => "details",
            Self::DetailsFor => "details-for",
            Self::ErrorMessage => "error-message",
            Self::ErrorFor => "error-for",
        }
    }
}

#[derive(Clone)]
pub struct Accessible(Rc<AccessibleInner>);

crate::impl_rc_handle!(Accessible => AccessibleInner);
pub type WeakAccessible = crate::handle::WeakHandle<Accessible>;

impl Default for Accessible {
    fn default() -> Self { Self::with_class(Rc::new(DefaultAccessibleClass)) }
}

impl Accessible {
    pub fn with_class(class: Rc<dyn AccessibleClass>) -> Self {
        Self(Rc::new(AccessibleInner {
            type_: RefCell::new(None),
            widget: RefCell::new(None),
            class,
            defunct: Cell::new(true),
            role: Cell::new(AccessibleRole::INVALID),
            role_changed: Signal::new(),
            name: RefCell::new(None),
            name_changed: Signal::new(),
            state_changed: Signal::new(),
            selection_changed: Signal::new(),
            selected_changed: Signal::new(),
            active_descendant_changed: Signal::new(),
            children_changed: Signal::new(),
            parent: RefCell::new(WeakAccessible::new()),
            parent_changed: Signal::new(),
            description: RefCell::new(None),
            value: RefCell::new(None),
            expanded: Cell::new(false),
            relations: RefCell::new(Vec::new()),
        }))
    }

    fn class(&self) -> Rc<dyn AccessibleClass> { self.0.class.clone() }
    pub fn downgrade(&self) -> WeakAccessible { crate::handle::RcHandle::downgrade(self) }
    pub fn get_parent(&self) -> Option<Accessible> { self.0.parent.borrow().upgrade() }

    pub(crate) fn set_parent(&self, parent: Option<&Accessible>) -> Result<(), ToolkitError> {
        let mut ancestor = parent.cloned();
        while let Some(cur) = ancestor {
            if self.same_object(&cur) { return Err(invalid_cell()); }
            ancestor = cur.get_parent();
        }
        let previous = self.get_parent();
        self.0.parent.replace(parent.map_or_else(WeakAccessible::new, Accessible::downgrade));
        self.0.parent_changed.emit(&AccessibleParentChange { previous, current: parent.cloned() });
        Ok(())
    }

    pub(crate) fn retire_parent(&self, expected: &Accessible) -> Result<(), ToolkitError> {
        if self.get_parent().is_some_and(|p| p.same_object(expected)) {
            self.set_parent(None)?;
        }
        Ok(())
    }

    pub fn get_role(&self) -> AccessibleRole { self.0.role.get() }
    pub fn explicit_name(&self) -> Option<String> { self.0.name.borrow().clone() }
    pub fn get_name(&self) -> Option<String> {
        self.class().get_name(self).unwrap_or_else(|_| self.explicit_name())
    }
    pub(crate) fn notify_name_changed(&self) {
        let name = self.get_name();
        self.0.name_changed.emit(&name);
    }
    pub fn set_name(&self, name: Option<&str>) {
        let name = name.map(str::to_owned);
        if *self.0.name.borrow() == name { return; }
        self.0.name.replace(name);
        self.notify_name_changed();
    }

    crate::signal_methods! {
        pub connect connect_name_changed(&Option<String>) => [0.name_changed];
        pub disconnect disconnect_name_changed => [0.name_changed];
        pub connect connect_role_changed(&AccessibleRole) => [0.role_changed];
        pub connect connect_selection_changed(&Accessible) => [0.selection_changed];
        pub connect connect_selected_changed(&AccessibleSelectedChange) => [0.selected_changed];
        pub connect connect_active_descendant_changed(&AccessibleActiveDescendantChange) => [0.active_descendant_changed];
    }

    pub fn get_description(&self) -> Option<String> { self.0.description.borrow().clone() }
    pub fn set_description(&self, description: Option<&str>) {
        self.0.description.replace(description.map(str::to_owned));
    }

    pub fn get_value(&self) -> Option<String> { self.0.value.borrow().clone() }
    pub fn set_value(&self, value: Option<&str>) {
        self.0.value.replace(value.map(str::to_owned));
    }

    pub fn is_expanded(&self) -> bool { self.0.expanded.get() }
    pub fn set_expanded(&self, expanded: bool) {
        self.0.expanded.set(expanded);
    }

    pub fn add_relationship(&self, kind: AccessibleRelationType, target: &Accessible) -> bool {
        let mut rels = self.0.relations.borrow_mut();
        let known = rels.iter().any(|(k, w)| *k == kind && w.upgrade().is_some_and(|o| o.same_object(target)));
        if !known { rels.push((kind, target.downgrade())); }
        !known
    }

    pub fn relation_targets(&self, kind: AccessibleRelationType) -> Vec<Accessible> {
        self.0.relations.borrow().iter()
            .filter(|(k, _)| *k == kind)
            .filter_map(|(_, t)| t.upgrade())
            .collect()
    }

    pub fn set_role(&self, role: AccessibleRole) {
        if self.0.role.replace(role) != role { self.0.role_changed.emit(&role); }
    }

    pub fn initialize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        if self.0.role.get() == AccessibleRole::INVALID {
            self.0.role.set(AccessibleRole::UNKNOWN);
        }
        self.class().initialize(self, widget)
    }

    pub fn same_object(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub(crate) fn notify_selection_changed(&self) { self.0.selection_changed.emit(self); }
    pub(crate) fn ref_child(&self, index: i32) -> Result<Option<Accessible>, ToolkitError> {
        self.class().ref_child(self, index)
    }
    pub(crate) fn container_child_added(&self, container: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.class().container_child_added(self, container, child)
    }
    pub(crate) fn container_child_removed(&self, container: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.class().container_child_removed(self, container, child)
    }

    fn notify_parent_property(&self) {
        let parent = self.get_parent();
        self.0.parent_changed.emit(&AccessibleParentChange { previous: parent.clone(), current: parent });
    }

    pub(crate) fn emit_child_change(&self, child: &Accessible, index: i32, kind: AccessibleChildChangeKind) {
        child.notify_parent_property();
        self.notify_child_change(child, index, kind);
    }

    fn notify_child_change(&self, child: &Accessible, index: i32, kind: AccessibleChildChangeKind) {
        self.0.children_changed.emit(&AccessibleChildChange {
            accessible: self.clone(), child: child.clone(), index, kind,
        });
    }

    pub fn is_selected(&self) -> Result<bool, ToolkitError> { self.class().is_selected(self) }

    pub(crate) fn notify_selected(&self, selected: bool) {
        self.0.selected_changed.emit(&AccessibleSelectedChange { accessible: self.clone(), selected });
    }

    pub fn notify_active_descendant(&self, descendant: Option<&Accessible>) {
        self.0.active_descendant_changed.emit(&AccessibleActiveDescendantChange {
            accessible: self.clone(), descendant: descendant.cloned(),
        });
    }

    pub(crate) fn get_widget(&self) -> Option<WidgetState> {
        self.0.widget.borrow().as_ref().and_then(|b| b.widget.upgrade())
    }

    pub(crate) fn set_widget(&self, widget: Option<&WidgetState>) -> Result<(), ToolkitError> {
        let previous = self.get_widget();
        let same = match (&previous, widget) {
            (None, None) => true,
            (Some(old), Some(new)) => old.shares_state_with(new),
            _ => false,
        };
        if same { return Ok(()); }
        if previous.is_some() { self.class().widget_unset(self)?; }
        self.0.widget.replace(widget.map(|w| AccessibleWidgetBinding { widget: w.downgrade(), destroyed: None }));
        if widget.is_some() { self.class().widget_set(self)?; }
        Ok(())
    }

    pub(crate) fn connect_widget_destroyed(&self) -> Result<(), ToolkitError> {
        self.class().connect_widget_destroyed(self)
    }

    pub(crate) fn connect_widget_destroyed_default(&self) {
        let Some(widget) = self.get_widget() else { return; };
        if self.0.widget.borrow().as_ref().is_some_and(|b| b.destroyed.is_some()) { return; }
        let (weak, watched) = (Rc::downgrade(&self.0), widget.downgrade());
        let handler = widget.connect_retained_changed(move |change| {
            if !matches!(change, WidgetChange::Destroyed) { return; }
            if let (Some(inner), Some(w)) = (weak.upgrade(), watched.upgrade()) {
                let acc = Accessible(inner);
                if acc.get_widget().is_some_and(|cur| cur.shares_state_with(&w)) {
                    let _ = acc.set_widget(None);
                }
            }
        });
        if let Some(binding) = self.0.widget.borrow_mut().as_mut() {
            binding.destroyed = Some(handler);
        }
    }

    pub fn is_defunct(&self) -> bool { self.get_widget().is_none() || self.0.defunct.get() }

    pub(crate) fn notify_defunct(&self, defunct: bool) {
        self.0.defunct.set(defunct);
        self.0.state_changed.emit(&defunct);
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.state_changed.disconnect(handler)
            || self.0.role_changed.disconnect(handler)
            || self.0.selection_changed.disconnect(handler)
            || self.0.selected_changed.disconnect(handler)
            || self.0.active_descendant_changed.disconnect(handler)
            || self.0.children_changed.disconnect(handler)
    }
}

struct ContainerAccessibleClass { children: RefCell<Vec<WeakWidgetState>> }

impl ContainerAccessibleClass {
    fn source(accessible: &Accessible) -> Result<Option<Container>, ToolkitError> {
        let Some(w) = accessible.get_widget() else { return Ok(None); };
        w.tagged_container().map(Some).ok_or_else(invalid_cell)
    }

    fn children(container: &Container) -> Result<Vec<OwnedWidget>, ToolkitError> {
        container.children().map_err(|e| {
            ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("cell accessible: container: {:?}", Box::new(e)))
        })
    }

    fn remember(&self, children: &[OwnedWidget]) {
        self.children.replace(children.iter().map(|c| c.widget_state().downgrade()).collect());
    }

    fn mutate(&self, accessible: &Accessible, container: &Container, child: &OwnedWidget, added: bool) -> Result<(), ToolkitError> {
        let actual = Self::source(accessible)?;
        if actual.is_none_or(|a| !a.widget().shares_state_with(&container.widget())) {
            return Err(invalid_cell());
        }
        let widget = child.widget_state();
        let child_acc = if added {
            Some(widget.get_accessible().map_err(widget_error)?)
        } else {
            widget.peek_accessible()
        };
        let Some(child_acc) = child_acc else { return Ok(()); };
        let previous = self.children.borrow().iter().position(|k| k.upgrade().is_some_and(|w| w.shares_state_with(&widget)));
        let children = Self::children(container)?;
        let index = if added {
            children.iter().position(|c| c.widget_state().shares_state_with(&widget))
        } else {
            previous
        };
        self.remember(&children);
        if added || index.is_some() {
            let idx = index.map_or(ACCESSIBLE_CHILD_NOT_FOUND, |i| i32::try_from(i).unwrap_or(i32::MAX));
            let kind = if added { AccessibleChildChangeKind::Added } else { AccessibleChildChangeKind::Removed };
            child_acc.notify_parent_property();
            accessible.notify_child_change(&child_acc, idx, kind);
        }
        Ok(())
    }
}

impl AccessibleClass for ContainerAccessibleClass {
    fn initialize(&self, accessible: &Accessible, widget: &WidgetState) -> Result<(), ToolkitError> {
        let container = widget.tagged_container().ok_or_else(invalid_cell)?;
        self.remember(&Self::children(&container)?);
        accessible.0.role.set(AccessibleRole::PANEL);
        Ok(())
    }

    fn n_children(&self, accessible: &Accessible) -> Result<usize, ToolkitError> {
        match Self::source(accessible)? {
            Some(c) => Ok(Self::children(&c)?.len()),
            None => Ok(0),
        }
    }

    fn ref_child(&self, accessible: &Accessible, index: i32) -> Result<Option<Accessible>, ToolkitError> {
        let Some(container) = Self::source(accessible)? else { return Ok(None); };
        let children = Self::children(&container)?;
        usize::try_from(index).ok().and_then(|i| children.get(i))
            .map(|c| c.widget_state().get_accessible()).transpose().map_err(widget_error)
    }

    fn container_child_added(&self, a: &Accessible, c: &Container, ch: &OwnedWidget) -> Result<(), ToolkitError> {
        self.mutate(a, c, ch, true)
    }

    fn container_child_removed(&self, a: &Accessible, c: &Container, ch: &OwnedWidget) -> Result<(), ToolkitError> {
        self.mutate(a, c, ch, false)
    }
}

#[derive(Clone)]
pub(crate) struct ContainerAccessible(Accessible);

impl Default for ContainerAccessible {
    fn default() -> Self { Self::new() }
}

impl ContainerAccessible {
    pub fn new() -> Self {
        Self(Accessible::with_class(Rc::new(ContainerAccessibleClass { children: RefCell::new(Vec::new()) })))
    }
    pub fn accessible(&self) -> Accessible { self.0.clone() }
    pub(crate) fn derive_type(parent: &AccessibleType) -> AccessibleType {
        parent.derive(|| Ok(Self::new().accessible()))
    }
}
