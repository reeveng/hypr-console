//! Constant calculations return the same limited values as the integer methods.

use console_core_application_programming_interface_compatibility::{NativeOffset, NativeSize};
use console_core_never::Never;
use core::num::{NonZeroU8, NonZeroU32, NonZeroU64};

pub struct WithinLimits<T>(pub T);

impl WithinLimits<u8> {
  pub const fn add(self, amount: u8) -> Result<u8, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: u8) -> Result<u8, Never> {
    Ok(self.0.saturating_sub(amount))
  }

  pub const fn multiply(self, factor: u8) -> Result<u8, Never> {
    Ok(self.0.saturating_mul(factor))
  }
}

impl WithinLimits<u16> {
  pub const fn add(self, amount: u16) -> Result<u16, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: u16) -> Result<u16, Never> {
    Ok(self.0.saturating_sub(amount))
  }
}

impl WithinLimits<u32> {
  pub const fn add(self, amount: u32) -> Result<u32, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: u32) -> Result<u32, Never> {
    Ok(self.0.saturating_sub(amount))
  }

  pub const fn multiply(self, factor: u32) -> Result<u32, Never> {
    Ok(self.0.saturating_mul(factor))
  }
}

impl WithinLimits<u64> {
  pub const fn add(self, amount: u64) -> Result<u64, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: u64) -> Result<u64, Never> {
    Ok(self.0.saturating_sub(amount))
  }

  pub const fn multiply(self, factor: u64) -> Result<u64, Never> {
    Ok(self.0.saturating_mul(factor))
  }
}

impl WithinLimits<u128> {
  pub const fn subtract(self, amount: u128) -> Result<u128, Never> {
    Ok(self.0.saturating_sub(amount))
  }
}

impl WithinLimits<NativeSize> {
  pub const fn add(self, amount: NativeSize) -> Result<NativeSize, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: NativeSize) -> Result<NativeSize, Never> {
    Ok(self.0.saturating_sub(amount))
  }
}

impl WithinLimits<i8> {
  pub const fn add(self, amount: i8) -> Result<i8, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: i8) -> Result<i8, Never> {
    Ok(self.0.saturating_sub(amount))
  }

  pub const fn add_unsigned(self, amount: u8) -> Result<i8, Never> {
    Ok(self.0.saturating_add_unsigned(amount))
  }

  pub const fn subtract_unsigned(self, amount: u8) -> Result<i8, Never> {
    Ok(self.0.saturating_sub_unsigned(amount))
  }
}

impl WithinLimits<i16> {
  pub const fn add(self, amount: i16) -> Result<i16, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: i16) -> Result<i16, Never> {
    Ok(self.0.saturating_sub(amount))
  }
}

impl WithinLimits<i32> {
  pub const fn add(self, amount: i32) -> Result<i32, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: i32) -> Result<i32, Never> {
    Ok(self.0.saturating_sub(amount))
  }

  pub const fn multiply(self, factor: i32) -> Result<i32, Never> {
    Ok(self.0.saturating_mul(factor))
  }
}

impl WithinLimits<i64> {
  pub const fn add(self, amount: i64) -> Result<i64, Never> {
    Ok(self.0.saturating_add(amount))
  }

  pub const fn subtract(self, amount: i64) -> Result<i64, Never> {
    Ok(self.0.saturating_sub(amount))
  }

  pub const fn add_unsigned(self, amount: u64) -> Result<i64, Never> {
    Ok(self.0.saturating_add_unsigned(amount))
  }

  pub const fn subtract_unsigned(self, amount: u64) -> Result<i64, Never> {
    Ok(self.0.saturating_sub_unsigned(amount))
  }
}

impl WithinLimits<i128> {
  pub const fn subtract(self, amount: i128) -> Result<i128, Never> {
    Ok(self.0.saturating_sub(amount))
  }
}

impl WithinLimits<NativeOffset> {
  pub const fn subtract(self, amount: NativeOffset) -> Result<NativeOffset, Never> {
    Ok(self.0.saturating_sub(amount))
  }
}

impl WithinLimits<NonZeroU8> {
  pub const fn add(self, amount: u8) -> Result<NonZeroU8, Never> {
    Ok(self.0.saturating_add(amount))
  }
}

impl WithinLimits<NonZeroU32> {
  pub const fn add(self, amount: u32) -> Result<NonZeroU32, Never> {
    Ok(self.0.saturating_add(amount))
  }
}

impl WithinLimits<NonZeroU64> {
  pub const fn multiply(self, factor: NonZeroU64) -> Result<NonZeroU64, Never> {
    Ok(self.0.saturating_mul(factor))
  }
}
