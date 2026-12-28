use crate::explicit_answers::Alternatives;
use console_core_arithmetic::WithinLimits;
use console_core_font_reading::array::FontSlice;
use console_core_never::Never;

use core::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, Ordering};

#[doc = " Trait for atomics used in cache storage"]
pub trait AtomicStorage: Sized {
  const BITS: u64;

  fn get(&self) -> u32;

  fn set(&self, val: u32);

  fn default() -> Self;
}

impl AtomicStorage for AtomicU8 {
  const BITS: u64 = 8;

  fn get(&self) -> u32 {
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, u32>(self.load(Ordering::SeqCst));
    migrated_value
  }

  fn set(&self, val: u32) {
    self.store(
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u8>(val);
        migrated_value
      },
      Ordering::SeqCst,
    );
  }

  fn default() -> Self {
    Self::new(u8::MAX)
  }
}

impl AtomicStorage for AtomicU16 {
  const BITS: u64 = 16;

  fn get(&self) -> u32 {
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, u32>(self.load(Ordering::SeqCst));
    migrated_value
  }

  fn set(&self, val: u32) {
    self.store(
      {
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u16>(val);
        migrated_value
      },
      Ordering::SeqCst,
    );
  }

  fn default() -> Self {
    Self::new(u16::MAX)
  }
}

impl AtomicStorage for AtomicU32 {
  const BITS: u64 = 32;

  fn get(&self) -> u32 {
    self.load(Ordering::SeqCst)
  }

  fn set(&self, val: u32) {
    self.store(val, Ordering::SeqCst);
  }

  fn default() -> Self {
    Self::new(u32::MAX)
  }
}

#[doc = " Selects correct type from STORAGE_BITS"]
pub trait SelectAtomic<const BITS: usize> {
  type Type: AtomicStorage;
}

impl SelectAtomic<8> for () {
  type Type = AtomicU8;
}

impl SelectAtomic<16> for () {
  type Type = AtomicU16;
}

impl SelectAtomic<32> for () {
  type Type = AtomicU32;
}

#[doc = " Public wrapper"]
pub type hb_cache_t<
  const KEY_BITS: u64,
  const VALUE_BITS: u64,
  const CACHE_SIZE: usize,
  const STORAGE_BITS: usize,
> = hb_cache_core_t<KEY_BITS, VALUE_BITS, CACHE_SIZE, <() as SelectAtomic<STORAGE_BITS>>::Type>;

#[doc = " Core cache"]
#[derive(Debug)]
pub struct hb_cache_core_t<
  const KEY_BITS: u64,
  const VALUE_BITS: u64,
  const CACHE_SIZE: usize,
  T: AtomicStorage,
> {
  values: [T; CACHE_SIZE],
}

impl<const KEY_BITS: u64, const VALUE_BITS: u64, const CACHE_SIZE: usize, T: AtomicStorage>
  hb_cache_core_t<KEY_BITS, VALUE_BITS, CACHE_SIZE, T>
{
  pub const MAX_VALUE: u32 = (1 << VALUE_BITS) - 1;
  const CACHE_BITS: u64 = ::console_core_number_conversion::const_wrapped_integer!(unsigned u32 => u64, CACHE_SIZE.ilog2());

  #[must_use]
  pub fn new() -> Result<Self, Never> {
    const {
      assert!(CACHE_SIZE.is_power_of_two());
      assert!(KEY_BITS >= Self::CACHE_BITS);
      let Ok(required) = WithinLimits(KEY_BITS).add(VALUE_BITS);
      let Ok(available) = WithinLimits(Self::CACHE_BITS).add(T::BITS);
      assert!(required <= available);
    }

    Ok(Self {
      values: core::array::from_fn(|_| T::default()),
    })
  }

  #[inline]
  #[must_use]
  pub fn get(&self, key: u32) -> Result<Option<u32>, Never> {
    let index = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(key);
      migrated_value
    }) & {
      let Ok(size) = console_core_number_conversion::fixed_index(CACHE_SIZE);
      size.wrapping_sub(1)
    };
    let stored = match self.values.font_record(index) {
      Ok(element) => element,
      Err(_out_of_bounds) => return Ok(None),
    }
    .get();
    let tag = u32::wrapping_shr(stored, {
      let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(VALUE_BITS);
      numeric_value
    });
    let expected_tag = u32::wrapping_shr(key, {
      let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(Self::CACHE_BITS);
      numeric_value
    });

    let stored_alternatives = match Alternatives::from(stored == (T::default().get())) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => Alternatives::from(tag != expected_tag),
    };

    Self::get_with_stored_alternatives(stored, stored_alternatives)
  }

  #[inline]
  fn get_with_stored_alternatives(
    stored: u32,
    stored_alternatives: Alternatives,
  ) -> Result<Option<u32>, Never> {
    match stored_alternatives {
      Alternatives::Any => return Ok(None),
      Alternatives::None => {}
    }

    Ok(Some(
      stored
        & u32::wrapping_sub(
          u32::wrapping_shl(1, {
            let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(VALUE_BITS);
            numeric_value
          }),
          1,
        ),
    ))
  }

  #[inline]
  pub fn set(
    &self,
    crate::arguments::CacheMapping { key, value }: crate::arguments::CacheMapping,
  ) -> Result<(), Never> {
    let wrapping_shr_alternatives = match Alternatives::from(
      u32::wrapping_shr(key, {
        let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(KEY_BITS);
        numeric_value
      }) != 0,
    ) {
      Alternatives::Any => Alternatives::Any,
      Alternatives::None => Alternatives::from(
        u32::wrapping_shr(value, {
          let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(VALUE_BITS);
          numeric_value
        }) != 0,
      ),
    };

    match wrapping_shr_alternatives {
      Alternatives::Any => return Ok(()),
      Alternatives::None => {}
    }

    let Ok(()) = self.set_unchecked(crate::arguments::CacheMapping { key, value });

    Ok(())
  }

  #[inline]
  fn set_unchecked(
    &self,
    crate::arguments::CacheMapping { key, value }: crate::arguments::CacheMapping,
  ) -> Result<(), Never> {
    let index = ({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(key);
      migrated_value
    }) & {
      let Ok(size) = console_core_number_conversion::fixed_index(CACHE_SIZE);
      size.wrapping_sub(1)
    };
    let packed = u32::wrapping_shl(
      u32::wrapping_shr(key, {
        let Ok(numeric_value) =
          console_core_number_conversion::wrapped::<_, u32>(Self::CACHE_BITS);
        numeric_value
      }),
      {
        let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>(VALUE_BITS);
        numeric_value
      },
    ) | value;
    let Ok(slot) = console_core_number_conversion::index(index);

    match self.values.get(slot) {
      Some(entry) => entry.set(packed),
      None => return Ok(()),
    }

    Ok(())
  }
}
