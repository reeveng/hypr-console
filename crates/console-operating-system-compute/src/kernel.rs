//! Kernel declarations and their input and output words.

use core::{cell::Cell, cmp::Ordering};

use console_core_never::Never;
use console_core_number_conversion::index;

#[cfg(feature = "shader-source")]
use std::io;

#[cfg(feature = "shader-source")]
use crate::shader;

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "uses the same kernel body for the Rust invocation and the GLSL source so the CPU and GPU implementations cannot drift apart"
  )
)]
#[macro_export]
macro_rules! compute_kernel {
  ($visibility:vis static $name:ident = [$x:literal, $y:literal, $z:literal] |$item:ident| $body:block) => {
    $visibility static $name: $crate::Kernel = {
      let Ok(kernel) = $crate::Kernel::from_rust(
        [$x, $y, $z],
        |$item| $body,
        $crate::KernelSource {
          binding: stringify!($item),
          body: stringify!($body),
        },
      );
      kernel
    };
  };
}

#[doc(hidden)]
pub struct KernelSource {
  pub binding: &'static str,
  pub body: &'static str,
}

pub struct Kernel {
  workgroup: [u32; 3],
  invoke: fn(&mut Invocation<'_>),
  #[cfg(feature = "shader-source")]
  source: KernelSource,
}

impl Kernel {
  #[doc(hidden)]
  #[must_use]
  pub const fn from_rust(
    workgroup: [u32; 3],
    invoke: fn(&mut Invocation<'_>),
    source: KernelSource,
  ) -> Result<Self, Never> {
    #[cfg(not(feature = "shader-source"))]
    let _ = source;

    Ok(Self {
      workgroup,
      invoke,
      #[cfg(feature = "shader-source")]
      source,
    })
  }

  #[cfg(feature = "shader-source")]
  pub fn glsl(&self) -> io::Result<String> {
    shader::glsl(
      self.workgroup,
      shader::Source {
        binding: self.source.binding,
        body: self.source.body,
      },
      shader::Dialect::Batch,
    )
  }

  #[cfg(feature = "shader-source")]
  pub(crate) fn map_glsl(&self) -> io::Result<String> {
    shader::glsl(
      self.workgroup,
      shader::Source {
        binding: self.source.binding,
        body: self.source.body,
      },
      shader::Dialect::Map,
    )
  }

  pub fn run(&self, invocation: &mut Invocation<'_>) -> Result<(), Never> {
    (self.invoke)(invocation);
    Ok(())
  }

  #[must_use]
  pub const fn workgroup(&self) -> Result<[u32; 3], Never> {
    Ok(self.workgroup)
  }
}

pub struct Invocation<'a> {
  grid: [u32; 3],
  params: &'a [u32; 8],
  storage: Storage<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WordAt(pub u32);

enum Storage<'a> {
  Whole(&'a mut [u32]),
  Partitioned {
    words: PartitionWords<'a>,
    access: Cell<PartitionAccess>,
  },
}

pub struct PartitionWords<'a> {
  pub before: &'a [u32],
  pub after: &'a [u32],
  pub position: u32,
  pub end: u32,
  pub slot: &'a mut u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PartitionAccess {
  Allowed,
  Violated,
}

impl<'a> Invocation<'a> {
  #[must_use]
  pub fn whole(
    grid: [u32; 3],
    params: &'a [u32; 8],
    words: &'a mut [u32],
  ) -> Result<Self, Never> {
    Ok(Self {
      grid,
      params,
      storage: Storage::Whole(words),
    })
  }

  #[must_use]
  pub fn partitioned(
    grid: [u32; 3],
    params: &'a [u32; 8],
    words: PartitionWords<'a>,
  ) -> Result<Self, Never> {
    Ok(Self {
      grid,
      params,
      storage: Storage::Partitioned {
        words,
        access: Cell::new(PartitionAccess::Allowed),
      },
    })
  }

  #[must_use]
  pub fn partition_access(&self) -> Result<PartitionAccess, Never> {
    Ok(match &self.storage {
      Storage::Whole(_) => PartitionAccess::Allowed,
      Storage::Partitioned { access, .. } => access.get(),
    })
  }

  #[must_use]
  pub fn id(&self, axis: u32) -> Result<u32, Never> {
    let Ok(native) = index(axis);
    Ok(match self.grid.get(native) {
      Some(coordinate) => *coordinate,
      None => 0,
    })
  }

  #[must_use]
  pub fn param(&self, at: u32) -> Result<u32, Never> {
    let Ok(native) = index(at);
    Ok(match self.params.get(native) {
      Some(parameter) => *parameter,
      None => 0,
    })
  }

  #[must_use]
  pub fn word(&self, at: u32) -> Result<u32, Never> {
    let Ok(native) = index(at);

    Ok(match &self.storage {
      Storage::Whole(words) => words.get(native).map_or(0, |word| *word),
      Storage::Partitioned { words, access } => {
        match words.before.get(native) {
          Some(word) => return Ok(*word),
          None => {}
        }

        match at.checked_sub(words.end) {
          Some(relative) => {
            let Ok(after) = index(relative);
            return Ok(words.after.get(after).map_or(0, |word| *word));
          }
          None => {}
        }

        {
          let Ok(selected) = Self::word_for_partitioned(at, words, access);
          selected
        }
      }
    })
  }

  fn word_for_partitioned(
    at: u32,
    words: &PartitionWords<'_>,
    access: &Cell<PartitionAccess>,
  ) -> Result<u32, Never> {
    Ok(match at.cmp(&words.position) {
      Ordering::Equal => *words.slot,
      Ordering::Less | Ordering::Greater => {
        access.set(PartitionAccess::Violated);
        0
      }
    })
  }

  pub fn set_word(&mut self, WordAt(at): WordAt, value: u32) -> Result<(), Never> {
    match &mut self.storage {
      Storage::Whole(words) => {
        let Ok(native) = index(at);

        match words.get_mut(native) {
          Some(slot) => {
            *slot = value;
          }
          None => {}
        }
      }
      Storage::Partitioned { words, access } => match at.cmp(&words.position) {
        Ordering::Equal => *words.slot = value,
        Ordering::Less | Ordering::Greater => access.set(PartitionAccess::Violated),
      },
    }

    Ok(())
  }
}
