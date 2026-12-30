//! Recovery and reporting policy for a typed failure.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recovery {
  Retryable,
  Fatal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Audience {
  Internal,
  UserVisible,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Classification {
  pub recovery: Recovery,
  pub audience: Audience,
}

#[doc = "Declare a failure and its Display message together. Tuple fields keep their"]
#[doc = "positions. Their names bind references while formatting. A single field name"]
#[doc = "delegates Display and a parenthesized format string accepts explicit arguments."]
#[doc = "A variant's cfg condition applies to both the variant and its Display arm."]
#[doc = "An optional `fn name;` after the enum produces a private formatter of that"]
#[doc = "name for crates that write their own Display implementation."]
#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "a single row keeps each failure's payload and message together without a second list of variants and field positions in every Display implementation"
  )
)]
macro_rules! failure {
  (
    $(#[$attribute:meta])*
    $visibility:vis enum $name:ident {
      $(
        $(#[$kind:ident $(= $description:literal)? $(($condition:meta))?])*
        $variant:ident
        $(($($binding:ident: $payload:ty),+ $(,)?))?
        $({$($field:ident: $value:ty),+ $(,)?})?
        => $message:tt
      ),+ $(,)?
    }
    $(fn $formatter:ident;)?
  ) => {
    $(#[$attribute])*
    $visibility enum $name {
      $(
        $(#[$kind $(= $description)? $(($condition))?])*
        $variant $(($($payload),+))? $({$($field: $value),+})?,
      )+
    }

    $crate::failure!(@format $name [$($formatter)?] (value, output) {
      match value {
        $(
          $($(#[cfg($condition)])?)*
          $name::$variant $(($($binding),+))? $({$($field),+})? =>
            $crate::failure!(@write output, $message),
        )+
      }
    });
  };
  (@format $name:ident [] ($value:ident, $output:ident) $body:block) => {
    impl ::core::fmt::Display for $name {
      fn fmt(&self, $output: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
        let $value = self;
        $body
      }
    }
  };
  (@format $name:ident [$formatter:ident] ($value:ident, $output:ident) $body:block) => {
    fn $formatter(
      $value: &$name,
      $output: &mut ::core::fmt::Formatter<'_>,
    ) -> ::core::fmt::Result $body
  };
  (@write $output:ident, $message:literal) => {
    ::core::write!($output, $message)
  };
  (@write $output:ident, ($message:literal, $($argument:expr),+ $(,)?)) => {
    ::core::write!($output, $message, $($argument),+)
  };
  (@write $output:ident, $inner:ident) => {
    ::core::fmt::Display::fmt($inner, $output)
  };
}

pub trait Classified {
  fn classification(&self) -> Result<Classification, Never>;
}

#[cfg(test)]
mod tests {
  extern crate std;

  use super::Never;

  failure! {
    #[derive(Debug, PartialEq)]
    enum ReadFailure {
      #[doc = "The input has no header."]
      Empty => "no header",
      #[cfg(any())]
      Omitted(value: MissingType) => value,
      #[cfg(test)]
      Size(bytes: u32) => "only {bytes} bytes",
      Record { row: u32, field: u8 } => ("field {} on line {row}", field),
      Code(code: u16) => code,
    }
  }

  failure! {
    enum WriteFailure {
      Full => "out of space",
      Short(count: u8) => "wrote {count} bytes",
    }
    fn write_message;
  }

  impl core::fmt::Display for WriteFailure {
    fn fmt(&self, output: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
      write_message(self, output)
    }
  }

  #[test]
  fn a_handwritten_display_can_use_the_declared_messages() -> Result<(), Never> {
    assert_eq!(std::format!("{}", WriteFailure::Full), "out of space");
    assert_eq!(std::format!("{}", WriteFailure::Short(5)), "wrote 5 bytes");
    Ok(())
  }

  #[test]
  fn messages_borrow_the_declared_fields() -> Result<(), Never> {
    let record = ReadFailure::Record { row: 3, field: 1 };
    assert_eq!(std::format!("{}", ReadFailure::Empty), "no header");
    assert_eq!(std::format!("{}", ReadFailure::Size(2)), "only 2 bytes");
    assert_eq!(std::format!("{record}"), "field 1 on line 3");
    assert_eq!(record, ReadFailure::Record { row: 3, field: 1 });
    Ok(())
  }

  #[test]
  fn delegated_messages_keep_the_callers_formatting() -> Result<(), Never> {
    assert_eq!(std::format!("{:04}", ReadFailure::Code(7)), "0007");
    Ok(())
  }
}
