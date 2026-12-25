//! CSS widget ancestry, type inheritance, state flags, and widget paths.

use crate::css::{CssError, CssNode, CssState};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

const STATE_FLAG_COUNT: u32 = 13;
const STATE_NICKS: [&str; STATE_FLAG_COUNT as usize] = [
    "active", "prelight", "selected", "insensitive", "inconsistent", "focused", "backdrop",
    "dir-ltr", "dir-rtl", "link", "visited", "checked", "drop-active",
];

#[derive(Debug)]
struct PathType {
    builtin_nominal: Cell<bool>,
    name: Rc<str>,
    parent: Option<WidgetPathType>,
}

#[derive(Clone, Debug)]
pub struct WidgetPathType(Rc<PathType>);

impl PartialEq for WidgetPathType {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
            || (self.0.builtin_nominal.get() && other.0.builtin_nominal.get() && self.0.name == other.0.name)
    }
}
impl Eq for WidgetPathType {}

impl WidgetPathType {
    pub(crate) fn mark_builtin_nominal(&self) { self.0.builtin_nominal.set(true); }
    pub(crate) fn is_builtin_named(&self, name: &str) -> bool { self.0.builtin_nominal.get() && self.name() == name }
    pub fn name(&self) -> &str { &self.0.name }
    pub fn parent(&self) -> Option<Self> { self.0.parent.clone() }
    pub fn is_a(&self, ancestor: &Self) -> bool {
        let mut cur = Some(self);
        while let Some(t) = cur {
            if t == ancestor { return true; }
            cur = t.0.parent.as_ref();
        }
        false
    }
}

#[derive(Clone, Default)]
pub struct WidgetPathTypes(Rc<RefCell<Vec<WidgetPathType>>>);

impl WidgetPathTypes {
    pub fn new() -> Self { Self::default() }
    pub fn register(&self, name: &str, parent: Option<&WidgetPathType>) -> Result<WidgetPathType, ToolkitError> {
        let mut types = self.0.borrow_mut();
        if types.iter().any(|t| t.name() == name) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget path: duplicate type"));
        }
        let t = WidgetPathType(Rc::new(PathType { builtin_nominal: Cell::new(false), name: Rc::from(name), parent: parent.cloned() }));
        types.push(t.clone());
        Ok(t)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetPathState(u32);

impl WidgetPathState {
    pub const NORMAL: Self = Self(0);
    pub const ACTIVE: Self = Self(1 << 0);
    pub const PRELIGHT: Self = Self(1 << 1);
    pub const SELECTED: Self = Self(1 << 2);
    pub(crate) const INSENSITIVE: Self = Self(1 << 3);
    pub(crate) const INCONSISTENT: Self = Self(1 << 4);
    pub const FOCUSED: Self = Self(1 << 5);
    pub const BACKDROP: Self = Self(1 << 6);
    pub(crate) const DIR_LTR: Self = Self(1 << 7);
    pub(crate) const DIR_RTL: Self = Self(1 << 8);
    pub(crate) const LINK: Self = Self(1 << 9);
    pub(crate) const VISITED: Self = Self(1 << 10);
    pub const CHECKED: Self = Self(1 << 11);
    pub(crate) const DROP_ACTIVE: Self = Self(1 << 12);

    pub fn from_bits(bits: u32) -> Result<Self, ToolkitError> {
        if bits >> STATE_FLAG_COUNT != 0 {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget path: invalid flags"));
        }
        Ok(Self(bits))
    }
    pub fn bits(self) -> u32 { self.0 }
    pub fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
    pub fn union(self, other: Self) -> Self { Self(self.0 | other.0) }

    pub(crate) fn css_state(self) -> CssState {
        CssState {
            disabled: self.contains(Self::INSENSITIVE), hover: self.contains(Self::PRELIGHT),
            active: self.contains(Self::ACTIVE), focus: self.contains(Self::FOCUSED),
            selected: self.contains(Self::SELECTED), checked: self.contains(Self::CHECKED),
            indeterminate: self.contains(Self::INCONSISTENT), backdrop: self.contains(Self::BACKDROP),
            drop_active: self.contains(Self::DROP_ACTIVE), link: self.contains(Self::LINK),
            visited: self.contains(Self::VISITED), dir_ltr: self.contains(Self::DIR_LTR),
            dir_rtl: self.contains(Self::DIR_RTL),
        }
    }

    pub(crate) fn from_css(s: CssState) -> Self {
        let mut bits = 0u32;
        for (p, f) in [
            (s.disabled, Self::INSENSITIVE), (s.hover, Self::PRELIGHT), (s.active, Self::ACTIVE),
            (s.focus, Self::FOCUSED), (s.selected, Self::SELECTED), (s.checked, Self::CHECKED),
            (s.indeterminate, Self::INCONSISTENT), (s.backdrop, Self::BACKDROP),
            (s.drop_active, Self::DROP_ACTIVE), (s.link, Self::LINK), (s.visited, Self::VISITED),
            (s.dir_ltr, Self::DIR_LTR), (s.dir_rtl, Self::DIR_RTL),
        ] { if p { bits |= f.0; } }
        Self(bits)
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct WidgetPathQuark(Rc<str>);
impl WidgetPathQuark { pub fn as_str(&self) -> &str { &self.0 } }
impl std::ops::Deref for WidgetPathQuark {
    type Target = str;
    fn deref(&self) -> &str { &self.0 }
}

#[derive(Clone)]
struct PathElement {
    type_: WidgetPathType,
    name: Option<WidgetPathQuark>,
    object_name: Option<WidgetPathQuark>,
    state: WidgetPathState,
    classes: Vec<WidgetPathQuark>,
}

impl PathElement {
    fn new(type_: WidgetPathType) -> Self {
        Self { type_, name: None, object_name: None, state: WidgetPathState::NORMAL, classes: Vec::new() }
    }
}

#[derive(Clone, Default)]
pub struct WidgetPath(Rc<RefCell<Vec<PathElement>>>);

impl WidgetPath {
    pub fn new() -> Self { Self::default() }
    pub fn r#ref(&self) -> Self { self.clone() }
    pub fn free(self) { drop(self); }
    pub fn copy(&self) -> Self { Self(Rc::new(RefCell::new(self.0.borrow().clone()))) }
    pub fn length(&self) -> usize { self.0.borrow().len() }

    pub(crate) fn append_type(&self, type_: &WidgetPathType) -> Result<usize, ToolkitError> {
        let mut els = self.0.borrow_mut();
        els.push(PathElement::new(type_.clone()));
        Ok(els.len() - 1)
    }

    pub(crate) fn append_widget(&self, widget: &crate::widget::WidgetState) -> Result<usize, ToolkitError> {
        if widget.is_destroyed() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget path: destroyed widget"));
        }
        let mut el = PathElement::new(widget.style_path_type());
        el.object_name = Some(WidgetPathQuark(Rc::from(widget.style_class().get_css_name().as_str())));
        el.name = widget.name().as_deref().map(|n| WidgetPathQuark(Rc::from(n)));
        el.state = WidgetPathState::from_bits(widget.get_state_flags().bits())?;
        if let Some(node) = widget.owned_style_path_node() {
            el.classes = node.classes().iter().map(|c| WidgetPathQuark(Rc::from(c.as_str()))).collect();
        }
        let mut els = self.0.borrow_mut();
        els.push(el);
        Ok(els.len() - 1)
    }

    pub(crate) fn get_object_type(&self) -> Option<WidgetPathType> { self.0.borrow().last().map(|e| e.type_.clone()) }
    pub(crate) fn iter_get_name(&self, pos: i32) -> Result<Option<WidgetPathQuark>, ToolkitError> {
        let els = self.0.borrow();
        let i = resolve_position(pos, els.len())?;
        Ok(els[i].name.clone())
    }
    pub(crate) fn iter_set_name(&self, pos: i32, name: &str) -> Result<(), ToolkitError> { self.iter_set_nullable_name(pos, Some(name)) }
    pub(crate) fn iter_set_nullable_name(&self, pos: i32, name: Option<&str>) -> Result<(), ToolkitError> {
        let mut els = self.0.borrow_mut();
        let i = resolve_position(pos, els.len())?;
        els[i].name = name.map(|n| WidgetPathQuark(Rc::from(n)));
        Ok(())
    }
    pub(crate) fn iter_set_object_name(&self, pos: i32, name: Option<&str>) -> Result<(), ToolkitError> {
        let mut els = self.0.borrow_mut();
        let i = resolve_position(pos, els.len())?;
        els[i].object_name = name.map(|n| WidgetPathQuark(Rc::from(n)));
        Ok(())
    }

    pub(crate) fn css_nodes(&self) -> Result<Vec<CssNode>, CssError> {
        self.0.borrow().iter().map(|el| {
            let classes: Vec<_> = el.classes.iter().map(WidgetPathQuark::as_str).collect();
            CssNode::new(el.object_name.as_ref().map_or(el.type_.name(), WidgetPathQuark::as_str), el.name.as_ref().map(WidgetPathQuark::as_str), &classes, el.state.css_state())
        }).collect()
    }
}

impl fmt::Display for WidgetPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (idx, el) in self.0.borrow().iter().enumerate() {
            if idx != 0 { f.write_str(" ")?; }
            f.write_str(el.object_name.as_ref().map_or(el.type_.name(), WidgetPathQuark::as_str))?;
            if let Some(name) = &el.name { write!(f, "({})", name.as_str())?; }
            for (bit, nick) in STATE_NICKS.iter().enumerate() {
                if el.state.bits() & (1 << bit) != 0 { write!(f, ":{nick}")?; }
            }
            for class in &el.classes { write!(f, ".{}", class.as_str())?; }
        }
        Ok(())
    }
}

fn resolve_position(pos: i32, len: usize) -> Result<usize, ToolkitError> {
    let head = len.checked_sub(1).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "widget path: invalid position"))?;
    if pos < 0 { return Ok(head); }
    let p = usize::try_from(pos).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "widget path: invalid position"))?;
    Ok(if p >= len { head } else { p })
}
