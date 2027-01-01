//! Module: handle
//! Purpose: Generic `Rc`-backed handle trait (`RcHandle`) and weak reference wrapper (`WeakHandle<T>`).

use std::fmt;
use std::rc::{Rc, Weak};

/// Trait implemented by single-`Rc` handle types so they can share a single
/// generic [`WeakHandle<T>`] implementation without per-type boilerplate.
pub trait RcHandle: Sized {
    /// Underlying reference-counted allocation owned by the strong handle.
    type Inner: ?Sized;

    /// Borrow the backing `Rc`.
    fn as_rc(&self) -> &Rc<Self::Inner>;

    /// Reconstruct a strong handle from its backing `Rc`.
    fn from_rc(rc: Rc<Self::Inner>) -> Self;

    /// Create a weak handle referencing the same allocation.
    fn downgrade(&self) -> WeakHandle<Self> {
        WeakHandle(Rc::downgrade(self.as_rc()))
    }

    /// Return `true` when two strong handles point to the exact same allocation.
    fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(self.as_rc(), other.as_rc())
    }
}

/// Generic weak handle corresponding to any [`RcHandle`] type `T`.
pub struct WeakHandle<T: RcHandle>(Weak<T::Inner>);

impl<T: RcHandle> WeakHandle<T> {
    /// Construct an empty weak handle that never upgrades.
    pub fn new() -> Self
    where
        T::Inner: Sized,
    {
        Self(Weak::new())
    }

    /// Wrap an existing `std::rc::Weak` pointing at `T::Inner`.
    pub fn from_weak(weak: Weak<T::Inner>) -> Self {
        Self(weak)
    }

    /// Borrow the underlying `std::rc::Weak`.
    pub fn as_weak(&self) -> &Weak<T::Inner> {
        &self.0
    }

    /// Attempt to upgrade this weak handle into a strong handle `T`.
    pub fn upgrade(&self) -> Option<T> {
        self.0.upgrade().map(T::from_rc)
    }

    /// Return `true` when two weak handles point to the same allocation.
    pub fn ptr_eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }

    /// Return the current strong reference count for the target allocation.
    pub fn strong_count(&self) -> usize {
        self.0.strong_count()
    }

    /// Return `true` while at least one strong handle is still alive.
    pub fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl<T: RcHandle> Clone for WeakHandle<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: RcHandle> Default for WeakHandle<T>
where
    T::Inner: Sized,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<T: RcHandle> fmt::Debug for WeakHandle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WeakHandle")
            .field("type", &std::any::type_name::<T>())
            .field("alive", &self.is_alive())
            .finish()
    }
}

/// Implement [`RcHandle`] for a single-`Rc` tuple or named-field struct.
///
/// Forms:
/// - `impl_rc_handle!(TypeName => InnerType);` for `struct TypeName(Rc<InnerType>);`
/// - `impl_rc_handle!(TypeName => InnerType, field);` for `struct TypeName { field: Rc<InnerType> }`
#[macro_export]
macro_rules! impl_rc_handle {
    ($ty:ty => $inner:ty) => {
        impl $crate::handle::RcHandle for $ty {
            type Inner = $inner;

            fn as_rc(&self) -> &::std::rc::Rc<Self::Inner> {
                &self.0
            }

            fn from_rc(rc: ::std::rc::Rc<Self::Inner>) -> Self {
                Self(rc)
            }
        }
    };
    ($ty:ty => $inner:ty, $field:ident) => {
        impl $crate::handle::RcHandle for $ty {
            type Inner = $inner;

            fn as_rc(&self) -> &::std::rc::Rc<Self::Inner> {
                &self.$field
            }

            fn from_rc(rc: ::std::rc::Rc<Self::Inner>) -> Self {
                Self { $field: rc }
            }
        }
    };
}

#[cfg(test)]
#[path = "../tests/unit/handle.rs"]
mod tests;
