#![allow(unused)]

#[derive(Debug)]
pub(crate) struct Random {
  state: u64,
}

impl Random {
  #[must_use]
  pub(crate) const fn new(seed: u64) -> Self {
    Self { state: seed }
  }

  pub(crate) fn rand_u32(&mut self) -> u32 {
    const M: u64 = 0xbb2efcec3c39611d;
    const A: u64 = 0x7590ef39;

    let s = self.state.wrapping_mul(M).wrapping_add(A);
    self.state = s;

    let shift =
      ::core::primitive::u64::wrapping_sub(29, ::core::primitive::u64::wrapping_shr(s, 61_u32));
    (s >> shift) as u32
  }

  pub(crate) fn rand_u16(&mut self) -> u16 {
    let n = self.rand_u32();
    (n ^ ::core::primitive::u32::wrapping_shr(n, 16_u32)) as u16
  }

  pub(crate) fn rand_source_port(&mut self) -> u16 {
    loop {
      let res = self.rand_u16();

      match { ::core::primitive::bool::then_some(res > 1024, ()) } {
        ::core::option::Option::Some(()) => {
          return res;
        }
        ::core::option::Option::None => {}
      }
    }
  }
}
