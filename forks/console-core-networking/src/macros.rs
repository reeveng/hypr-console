#[collapse_debuginfo(yes)]
macro_rules! net_trace {
    ($($message:tt)+) => { console_core_logging::trace!($($message)+) };
}

#[collapse_debuginfo(yes)]
macro_rules! net_debug {
    ($($message:tt)+) => { console_core_logging::debug!($($message)+) };
}

macro_rules! enum_with_unknown {
    (
        $( #[$enum_attr:meta] )*
        pub enum $name:ident($ty:ty) {
            $(
              $( #[$variant_attr:meta] )*
              $variant:ident = $value:expr
            ),+ $(,)?
        }
    ) => {
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Hash)]

        $( #[$enum_attr] )*
        pub enum $name {
            $(
              $( #[$variant_attr] )*
              $variant
            ),*,
            Unknown($ty)
        }

        impl ::core::convert::From<$ty> for $name {
            fn from(value: $ty) -> Self {
                match value {
                    $( $value => $name::$variant ),*,
                    other => $name::Unknown(other)
                }
            }
        }

        impl ::core::convert::From<$name> for $ty {
            fn from(value: $name) -> Self {
                match value {
                    $( $name::$variant => $value ),*,
                    $name::Unknown(other) => other
                }
            }
        }
    }
}

macro_rules! wire_flags {
    (pub struct $name:ident { $(const $flag:ident = $value:expr;)+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(u8);

        impl $name {
            $(pub const $flag: Self = Self($value);)+

            pub const fn from_bits_truncate(bits: u8) -> Self {
                Self(bits & (0 $(| $value)+))
            }

            pub const fn bits(self) -> u8 {
                self.0
            }

            pub const fn contains(self, flags: Self) -> bool {
                (self.0 & flags.0) == flags.0
            }
        }

        impl core::ops::BitOr for $name {
            type Output = Self;

            fn bitor(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }
        }
    };
}
