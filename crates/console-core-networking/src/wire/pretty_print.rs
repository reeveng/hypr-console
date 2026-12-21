/*! Pretty-printing of packet representation.

The `pretty_print` module provides bits and pieces for printing concise,
easily human readable packet listings.
*/

use core::fmt;
use core::marker::PhantomData;

#[derive(Debug)]
pub struct PrettyIndent {
  prefix: &'static str,
  level: u32,
}

impl PrettyIndent {
  pub fn new(
    prefix: &'static str,
  ) -> core::result::Result<PrettyIndent, console_core_never::Never> {
    Ok(PrettyIndent { prefix, level: 0 })
  }

  pub fn increase(&mut self, f: &mut fmt::Formatter) -> fmt::Result {
    writeln!(f)?;

    self.level = self.level.wrapping_add(1);

    Ok(())
  }
}

impl fmt::Display for PrettyIndent {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self.level {
      0 => {
        write!(f, "{}", self.prefix)
      }
      _ => {
        let Ok(prefix_width) = console_core_number_conversion::index(self.prefix.len());
        let nested = self.level.wrapping_sub(1);
        let Ok(nested_width) = console_core_number_conversion::index(nested);

        write!(f, "{0:1$}{0:2$}\\ ", "", prefix_width, nested_width)
      }
    }
  }
}

pub trait PrettyPrint {
  fn pretty_print(
    buffer: &dyn AsRef<[u8]>,
    fmt: &mut fmt::Formatter,
    indent: &mut PrettyIndent,
  ) -> fmt::Result;
}

pub struct PrettyPrinter<'a, T: PrettyPrint> {
  prefix: &'static str,
  buffer: &'a dyn AsRef<[u8]>,
  phantom: PhantomData<T>,
}

impl<'a, T: PrettyPrint> PrettyPrinter<'a, T> {
  pub fn new(
    prefix: &'static str,
    buffer: &'a dyn AsRef<[u8]>,
  ) -> core::result::Result<PrettyPrinter<'a, T>, console_core_never::Never> {
    Ok(PrettyPrinter {
      prefix,
      buffer,
      phantom: PhantomData,
    })
  }
}

impl<'a, T: PrettyPrint + AsRef<[u8]>> PrettyPrinter<'a, T> {
  pub fn print(
    printable: &'a T,
  ) -> core::result::Result<PrettyPrinter<'a, T>, console_core_never::Never> {
    Ok(PrettyPrinter {
      prefix: "",
      buffer: printable,
      phantom: PhantomData,
    })
  }
}

impl<'a, T: PrettyPrint> fmt::Display for PrettyPrinter<'a, T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    T::pretty_print(&self.buffer, f, &mut {
      let Ok(explicit_value) = PrettyIndent::new(self.prefix);
      explicit_value
    })
  }
}
