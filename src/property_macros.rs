//! Module: hex_toolkit::property_macros
//! Purpose: Declarative macros for GTK3 widget property enums, notifications, and signal plumbing (S09).

#![deny(unsafe_code)]

/// Define a typed widget property enum with `ALL`, `NAMES`, `name()`, `as_str()`, `from_name()`, and `is_writable()`.
///
/// Variants may carry doc comments and an optional `@readonly` marker before the variant name.
#[macro_export]
macro_rules! define_property_enum {
    (
        $(#[$enum_meta:meta])*
        $vis:vis enum $Enum:ident {
            $(
                $(#[doc = $vdoc:expr])*
                $(@$ro_tag:ident)?
                $Variant:ident => $wire:literal
            ),+ $(,)?
        }
    ) => {
        $(#[$enum_meta])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
        $vis enum $Enum {
            $(
                $(#[doc = $vdoc])*
                $Variant,
            )+
        }

        impl $Enum {
            #[allow(dead_code)]
            $vis const ALL: &'static [Self] = &[$(Self::$Variant),+];

            #[allow(dead_code)]
            $vis const NAMES: &'static [&'static str] = &[$($wire),+];

            #[allow(dead_code)]
            $vis const fn name(self) -> &'static str {
                match self {
                    $(Self::$Variant => $wire,)+
                }
            }

            #[allow(dead_code)]
            $vis const fn as_str(self) -> &'static str {
                self.name()
            }

            #[allow(dead_code)]
            $vis fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($wire => Some(Self::$Variant),)+
                    _ => None,
                }
            }

            #[allow(dead_code)]
            $vis const fn is_writable(self) -> bool {
                match self {
                    $(
                        Self::$Variant => $crate::define_property_enum!(@writable $($ro_tag)?),
                    )+
                }
            }
        }
    };
    (@writable readonly) => { false };
    (@writable) => { true };
}

/// Generate `connect_*`, `connect_*_after`, `disconnect_*`, `block_*`, and `unblock_*` signal-forwarding
/// methods directly inside an existing `impl` block.
#[macro_export]
macro_rules! signal_methods {
    () => {};
    (
        $(#[$meta:meta])*
        $vis:vis connect $name:ident ( & $Payload:ty ) => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(
            &self,
            callback: impl Fn(&$Payload) + 'static,
        ) -> $crate::signal::HandlerId {
            self.$($field)+.connect(callback)
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis connect_after $name:ident ( & $Payload:ty ) => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(
            &self,
            callback: impl Fn(&$Payload) + 'static,
        ) -> $crate::signal::HandlerId {
            self.$($field)+.connect_after(callback)
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis connect_ret $name:ident ( & $Payload:ty , $Ret:ty ) => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(
            &self,
            callback: impl Fn(&$Payload) -> $Ret + 'static,
        ) -> $crate::signal::HandlerId {
            self.$($field)+.connect(callback)
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis connect_after_ret $name:ident ( & $Payload:ty , $Ret:ty ) => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(
            &self,
            callback: impl Fn(&$Payload) -> $Ret + 'static,
        ) -> $crate::signal::HandlerId {
            self.$($field)+.connect_after(callback)
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis connect_live_widget $name:ident ( & $Payload:ty ) => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(
            &self,
            callback: impl Fn(&$Payload) + 'static,
        ) -> Result<$crate::signal::HandlerId, $crate::error::ToolkitError> {
            self.widget().ensure_live()?;
            Ok(self.$($field)+.connect(callback))
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis connect_live_self $name:ident ( & $Payload:ty ) => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(
            &self,
            callback: impl Fn(&$Payload) + 'static,
        ) -> Result<$crate::signal::HandlerId, $crate::error::ToolkitError> {
            self.live()?;
            Ok(self.$($field)+.connect(callback))
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis disconnect $name:ident => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(&self, id: $crate::signal::HandlerId) -> bool {
            self.$($field)+.disconnect(id)
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis block $name:ident => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(&self, id: $crate::signal::HandlerId) -> bool {
            self.$($field)+.set_blocked(id, true)
        }
        $crate::signal_methods! { $($rest)* }
    };
    (
        $(#[$meta:meta])*
        $vis:vis unblock $name:ident => [ $($field:tt)+ ] ;
        $($rest:tt)*
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis fn $name(&self, id: $crate::signal::HandlerId) -> bool {
            self.$($field)+.set_blocked(id, false)
        }
        $crate::signal_methods! { $($rest)* }
    };
}

/// Generate a standalone `impl $Owner` block of `connect_*` / `disconnect_*` signal pairs.
#[macro_export]
macro_rules! impl_signal_connect {
    (
        impl $Owner:ty {
            $(
                $(#[$cmeta:meta])*
                $vis:vis $connect:ident / $disconnect:ident ( & $Payload:ty ) => [ $($field:tt)+ ] ;
            )+
        }
    ) => {
        impl $Owner {
            $(
                $crate::signal_methods! {
                    $(#[$cmeta])*
                    $vis connect $connect(&$Payload) => [ $($field)+ ] ;
                    $vis disconnect $disconnect => [ $($field)+ ] ;
                }
            )+
        }
    };
}

#[cfg(test)]
mod tests {
    use crate::signal::Signal;
    use std::cell::RefCell;
    use std::rc::Rc;

    crate::define_property_enum! {
        pub enum SampleProp {
            Title => "title",
            Spacing => "spacing",
            @readonly
            ChildRevealed => "child-revealed",
        }
    }

    struct SampleInner {
        notify: Signal<SampleProp>,
    }

    struct SampleWidget {
        inner: Rc<SampleInner>,
    }

    impl SampleWidget {
        crate::signal_methods! {
            pub connect connect_prop(&SampleProp) => [inner.notify];
            pub connect_after connect_prop_after(&SampleProp) => [inner.notify];
            pub disconnect disconnect_prop => [inner.notify];
            pub block block_prop => [inner.notify];
            pub unblock unblock_prop => [inner.notify];
        }
    }

    #[test]
    fn property_enum_and_signal_macros_preserve_ordering_and_blocking() {
        assert_eq!(SampleProp::ALL.len(), 3);
        assert_eq!(SampleProp::NAMES, &["title", "spacing", "child-revealed"]);
        assert_eq!(SampleProp::Spacing.name(), "spacing");
        assert_eq!(SampleProp::Spacing.as_str(), "spacing");
        assert_eq!(SampleProp::from_name("title"), Some(SampleProp::Title));
        assert_eq!(SampleProp::from_name("unknown"), None);
        assert!(SampleProp::Title.is_writable());
        assert!(!SampleProp::ChildRevealed.is_writable());

        let w = SampleWidget {
            inner: Rc::new(SampleInner {
                notify: Signal::new(),
            }),
        };
        let log = Rc::new(RefCell::new(Vec::new()));
        let log_after = Rc::clone(&log);
        let _after_id = w.connect_prop_after(move |p| {
            log_after.borrow_mut().push(("after", *p));
        });
        let log_norm = Rc::clone(&log);
        let norm_id = w.connect_prop(move |p| {
            log_norm.borrow_mut().push(("normal", *p));
        });

        w.inner.notify.emit(&SampleProp::Spacing);
        assert_eq!(
            *log.borrow(),
            vec![("normal", SampleProp::Spacing), ("after", SampleProp::Spacing)]
        );

        assert!(w.block_prop(norm_id));
        w.inner.notify.emit(&SampleProp::Title);
        assert_eq!(
            *log.borrow(),
            vec![
                ("normal", SampleProp::Spacing),
                ("after", SampleProp::Spacing),
                ("after", SampleProp::Title),
            ]
        );

        assert!(w.unblock_prop(norm_id));
        assert!(w.disconnect_prop(norm_id));
        w.inner.notify.emit(&SampleProp::ChildRevealed);
        assert_eq!(log.borrow().len(), 4);
    }
}
