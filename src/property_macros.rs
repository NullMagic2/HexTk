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
#[path = "../tests/unit/property_macros.rs"]
mod tests;
