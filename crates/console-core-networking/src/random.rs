#[derive(Debug)]
pub(crate) struct Random {
  state: u64,
}

impl Random {
  pub(crate) const fn new(seed: u64) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self { state: seed })
  }

  pub(crate) fn rand_u32(&mut self) -> core::result::Result<u32, console_core_never::Never> {
    const M: u64 = 0xbb2efcec3c39611d;
    const A: u64 = 0x7590ef39;

    let s = self.state.wrapping_mul(M).wrapping_add(A);
    self.state = s;

    let shift = u64::wrapping_sub(29, u64::wrapping_shr(s, 61_u32));
    let Ok(shift_u32) = console_core_number_conversion::wrapped::<u64, u32>(shift);
    let mixed = s.wrapping_shr(shift_u32);
    let Ok(value) = console_core_number_conversion::wrapped::<u64, u32>(mixed);

    Ok(value)
  }
}
