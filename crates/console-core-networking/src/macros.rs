#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "this wraps the logging macros so a packet path can name a trace without repeating the logger crate at every site"
  )
)]
#[collapse_debuginfo(yes)]
macro_rules! net_trace {
    ($($message:tt)+) => { console_core_logging::trace!($($message)+) };
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "this wraps the logging macros so a packet path can name a debug line without repeating the logger crate at every site"
  )
)]
#[collapse_debuginfo(yes)]
macro_rules! net_debug {
    ($($message:tt)+) => { console_core_logging::debug!($($message)+) };
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "one macro writes the known variants, the unknown fallback, and both conversions for every wire enum that carries an unrecognised discriminant"
  )
)]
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

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "one macro writes the flag constants, the truncated constructor, and the membership test for every wire flags type"
  )
)]
macro_rules! wire_flags {
    (pub struct $name:ident { $(const $flag:ident = $value:expr;)+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(u8);

        impl $name {
            $(pub const $flag: Self = Self($value);)+

            pub const fn from_bits_truncate(bits: u8) -> core::result::Result<Self, console_core_never::Never> {
                Ok(Self(bits & (0 $(| $value)+)))
            }

            pub const fn bits(self) -> core::result::Result<u8, console_core_never::Never> {
                Ok(self.0)
            }

            pub const fn contains(self, flags: Self) -> core::result::Result<crate::explicit_answers::Membership, console_core_never::Never> {
                Ok(match (self.0 & flags.0) == flags.0 {
                    true => crate::explicit_answers::Membership::Contained,
                    false => crate::explicit_answers::Membership::Outside,
                })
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
