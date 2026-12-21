#[inline]
#[must_use]
pub const fn rb_flag(x: u32) -> core::result::Result<u32, console_core_never::Never> {
  Ok(1 << x)
}

#[inline]
#[must_use]
pub fn rb_flag_unsafe(x: u32) -> core::result::Result<u32, console_core_never::Never> {
  Ok(
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(x),
      &::core::convert::identity(32),
    ) {
      ::core::cmp::Ordering::Less => u32::wrapping_shl(1, x),
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => 0,
    },
  )
}

#[inline]
#[must_use]
pub fn rb_flag_range(
  crate::arguments::FlagRange { first: x, last: y }: crate::arguments::FlagRange,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(u32::wrapping_sub(
    u32::wrapping_add(u32::from(x < y), {
      let Ok(explicit_value) = rb_flag(u32::wrapping_add(y, 1));
      explicit_value
    }),
    {
      let Ok(explicit_value) = rb_flag(x);
      explicit_value
    },
  ))
}

#[inline]
#[must_use]
pub const fn rb_flag64(x: u32) -> core::result::Result<u64, console_core_never::Never> {
  Ok(
    1 << ::console_core_number_conversion::const_wrapped_integer!(unsigned ::core::primitive::u32 => ::core::primitive::u64, x),
  )
}

#[inline]
#[must_use]
pub fn rb_flag64_unsafe(x: u32) -> core::result::Result<u64, console_core_never::Never> {
  Ok(
    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(x),
      &::core::convert::identity(64),
    ) {
      ::core::cmp::Ordering::Less => u64::wrapping_shl(1, {
        let Ok(numeric_value) = console_core_number_conversion::wrapped::<_, u32>({
          let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(x);
          migrated_value
        });
        numeric_value
      }),
      ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => 0,
    },
  )
}

#[must_use]
pub const fn HB_CODEPOINT_ENCODE3(
  crate::arguments::PackedFields {
    high: x,
    middle: y,
    low: z,
  }: crate::arguments::PackedFields,
) -> core::result::Result<u64, console_core_never::Never> {
  Ok(
    (::console_core_number_conversion::const_wrapped_integer!(unsigned ::core::primitive::u32 => ::core::primitive::u64, x)
      << 42)
      | (::console_core_number_conversion::const_wrapped_integer!(unsigned ::core::primitive::u32 => ::core::primitive::u64, y)
        << 21)
      | ::console_core_number_conversion::const_wrapped_integer!(unsigned ::core::primitive::u32 => ::core::primitive::u64, z),
  )
}

pub const fn HB_CODEPOINT_DECODE3_1(
  v: u64,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned ::core::primitive::u64 => ::core::primitive::u32, v >> 42),
  )
}

pub const fn HB_CODEPOINT_DECODE3_2(
  v: u64,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned ::core::primitive::u64 => ::core::primitive::u32, (v >> 21) & 0x001F_FFFF),
  )
}

pub const fn HB_CODEPOINT_DECODE3_3(
  v: u64,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(
    ::console_core_number_conversion::const_wrapped_integer!(unsigned ::core::primitive::u64 => ::core::primitive::u32, v & 0x001F_FFFF),
  )
}

#[must_use]
pub const fn HB_CODEPOINT_ENCODE3_11_7_14(
  crate::arguments::PackedFields {
    high: x,
    middle: y,
    low: z,
  }: crate::arguments::PackedFields,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(((x & 0x07FF) << 21) | ((y & 0x007F) << 14) | (z & 0x3FFF))
}

pub const fn HB_CODEPOINT_DECODE3_11_7_14_1(
  v: u32,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(v >> 21)
}

pub const fn HB_CODEPOINT_DECODE3_11_7_14_2(
  v: u32,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(((v >> 14) & 0x007F) | 0x0300)
}

pub const fn HB_CODEPOINT_DECODE3_11_7_14_3(
  v: u32,
) -> core::result::Result<u32, console_core_never::Never> {
  Ok(v & 0x3FFF)
}
