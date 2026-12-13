//! Kernel declarations for mapping independent inputs to output words.

use core::cmp::Ordering;

use console_core_never::Never;

#[cfg(feature = "shader-source")]
use std::io;

use crate::{Invocation, Kernel, KernelSource, WordAt};

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "uses the same map body for the Rust item function and the GLSL source and keeps one implementation of each kernel"
  )
)]
#[macro_export]
macro_rules! compute_map {
  ($(#[$attribute:meta])* $visibility:vis static $name:ident = [$x:literal, $y:literal, $z:literal] |$item:ident| $body:block) => {
    $(#[$attribute])*
    $visibility static $name: $crate::MapKernel = {
      let Ok(kernel) = $crate::MapKernel::from_rust(
        [$x, $y, $z],
        |lane| {
          let Ok(()) = $crate::MapKernel::write(lane, |$item| $body);
        },
        $crate::KernelSource {
          binding: stringify!($item),
          body: stringify!($body),
        },
      );
      kernel
    };
  };
}

pub struct MapKernel(Kernel);

impl MapKernel {
  #[must_use]
  pub const fn kernel(&self) -> Result<&Kernel, Never> {
    Ok(&self.0)
  }

  #[doc(hidden)]
  #[must_use]
  pub const fn from_rust(
    workgroup: [u32; 3],
    invoke: fn(&mut Invocation<'_>),
    source: KernelSource,
  ) -> Result<Self, Never> {
    let Ok(kernel) = Kernel::from_rust(workgroup, invoke, source);
    Ok(Self(kernel))
  }

  #[cfg(feature = "shader-source")]
  pub fn glsl(&self) -> io::Result<String> {
    self.0.map_glsl()
  }

  #[doc(hidden)]
  pub fn write(
    lane: &mut Invocation<'_>,
    item: impl FnOnce(MapItem<'_, '_>) -> u32,
  ) -> Result<(), Never> {
    let [Ok(x), Ok(y), Ok(z)] = [lane.id(0), lane.id(1), lane.id(2)];
    let [Ok(width), Ok(height), Ok(depth)] = [lane.param(0), lane.param(1), lane.param(2)];

    match (x.cmp(&width), y.cmp(&height), z.cmp(&depth)) {
      (Ordering::Less, Ordering::Less, Ordering::Less) => {}
      _ => return Ok(()),
    }

    let row = y.wrapping_add(height.wrapping_mul(z));
    let index = x.wrapping_add(width.wrapping_mul(row));
    let value = item(MapItem { lane, index });
    let Ok(output) = lane.param(5);
    lane.set_word(WordAt(output.wrapping_add(index)), value)
  }
}

pub struct MapItem<'item, 'arena> {
  lane: &'item Invocation<'arena>,
  index: u32,
}

impl MapItem<'_, '_> {
  #[must_use]
  pub fn id(&self, axis: u32) -> Result<u32, Never> {
    self.lane.id(axis)
  }

  #[must_use]
  pub fn extent(&self, axis: u32) -> Result<u32, Never> {
    match axis {
      0..=2 => self.lane.param(axis),
      _ => Ok(0),
    }
  }

  #[must_use]
  pub fn index(&self) -> Result<u32, Never> {
    Ok(self.index)
  }

  #[must_use]
  pub fn input_len(&self) -> Result<u32, Never> {
    self.lane.param(4)
  }

  #[must_use]
  pub fn param(&self, index: u32) -> Result<u32, Never> {
    match index {
      0..=1 => self.lane.param(6_u32.wrapping_add(index)),
      _ => Ok(0),
    }
  }

  #[must_use]
  pub fn word(&self, index: u32) -> Result<u32, Never> {
    let Ok(length) = self.input_len();

    match index.cmp(&length) {
      Ordering::Less => {
        let Ok(base) = self.lane.param(3);
        self.lane.word(base.wrapping_add(index))
      }
      Ordering::Equal | Ordering::Greater => Ok(0),
    }
  }
}
