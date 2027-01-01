use super::*;

#[doc(hidden)]
pub struct TupleInner {
    value: i32,
}

#[derive(Clone)]
struct TupleHandle(Rc<TupleInner>);
impl_rc_handle!(TupleHandle => TupleInner);

#[doc(hidden)]
pub struct NamedInner {
    label: &'static str,
}

#[derive(Clone)]
struct NamedHandle {
    inner: Rc<NamedInner>,
}
impl_rc_handle!(NamedHandle => NamedInner, inner);

struct NonClonePayload(u32);

#[doc(hidden)]
pub struct GenericInner<T> {
    payload: T,
}

struct GenericHandle<T> {
    inner: Rc<GenericInner<T>>,
}

impl<T> RcHandle for GenericHandle<T> {
    type Inner = GenericInner<T>;

    fn as_rc(&self) -> &Rc<Self::Inner> {
        &self.inner
    }

    fn from_rc(inner: Rc<Self::Inner>) -> Self {
        Self { inner }
    }
}

#[test]
fn downgrade_upgrade_and_drop_lifecycle() {
    let strong = TupleHandle(Rc::new(TupleInner { value: 42 }));
    let weak = strong.downgrade();

    assert!(weak.is_alive());
    assert_eq!(weak.strong_count(), 1);

    let upgraded = weak.upgrade().expect("live handle should upgrade");
    assert_eq!(upgraded.0.value, 42);
    assert!(strong.ptr_eq(&upgraded));
    assert_eq!(weak.strong_count(), 2);

    drop(upgraded);
    assert_eq!(weak.strong_count(), 1);
    assert!(weak.is_alive());

    drop(strong);
    assert_eq!(weak.strong_count(), 0);
    assert!(!weak.is_alive());
    assert!(weak.upgrade().is_none());
}

#[test]
fn named_field_macro_and_ptr_eq() {
    let a1 = NamedHandle {
        inner: Rc::new(NamedInner { label: "alpha" }),
    };
    let a2 = a1.clone();
    let b = NamedHandle {
        inner: Rc::new(NamedInner { label: "alpha" }),
    };

    assert!(a1.ptr_eq(&a2));
    assert!(!a1.ptr_eq(&b));

    let wa1 = a1.downgrade();
    let wa2 = a2.downgrade();
    let wb = b.downgrade();

    assert!(wa1.ptr_eq(&wa2));
    assert!(!wa1.ptr_eq(&wb));
    assert_eq!(wa1.upgrade().unwrap().inner.label, "alpha");
}

#[test]
fn default_and_new_are_dead() {
    let default_weak: WeakHandle<TupleHandle> = WeakHandle::default();
    let new_weak: WeakHandle<TupleHandle> = WeakHandle::new();

    assert!(!default_weak.is_alive());
    assert_eq!(default_weak.strong_count(), 0);
    assert!(default_weak.upgrade().is_none());
    assert!(default_weak.ptr_eq(&new_weak));

    let strong = TupleHandle(Rc::new(TupleInner { value: 7 }));
    assert!(!default_weak.ptr_eq(&strong.downgrade()));
}

#[test]
fn clone_works_without_clone_bound_on_payload() {
    let handle = GenericHandle {
        inner: Rc::new(GenericInner {
            payload: NonClonePayload(99),
        }),
    };
    let weak1 = handle.downgrade();
    let weak2 = weak1.clone();

    assert!(weak1.ptr_eq(&weak2));
    assert_eq!(weak2.upgrade().unwrap().inner.payload.0, 99);
}

#[test]
fn from_weak_supports_cyclic_construction() {
    struct Node {
        self_weak: WeakHandle<NodeHandle>,
    }
    struct NodeHandle(Rc<Node>);
    impl_rc_handle!(NodeHandle => Node);

    let node = NodeHandle(Rc::new_cyclic(|weak| Node {
        self_weak: WeakHandle::from_weak(weak.clone()),
    }));
    let upgraded = node.0.self_weak.upgrade().expect("cyclic weak upgrades");
    assert!(node.ptr_eq(&upgraded));
}

#[test]
fn debug_formats_alive_and_dead_state() {
    let strong = TupleHandle(Rc::new(TupleInner { value: 1 }));
    let weak = strong.downgrade();
    let live_dbg = format!("{weak:?}");
    assert!(live_dbg.contains("WeakHandle"));
    assert!(live_dbg.contains("alive: true"));

    drop(strong);
    let dead_dbg = format!("{weak:?}");
    assert!(dead_dbg.contains("alive: false"));
}
