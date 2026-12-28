//! Single-task image for the x86-64 scheduling experiment. The only writable
//! user mapping is the stack. The loader supplies fresh page tables, resident
//! code and the sole permitted return site. No kernel pointers come from disk.
//! This program keeps the initial flags and floating-point controls.
//! The checksum detects damage on a disposable disk. It provides no authenticity.

#![forbid(unsafe_code)]

use console_core_checksums::fnv1a;
use console_core_computer_concepts::Equality;
use console_core_never::Never;

pub type Sector = [u8; 512];
pub type Stack = [u8; 4096];

pub struct Image(pub [Sector; 10]);

pub struct Checkpoint<'a> {
  pub program: &'a [u8],
  pub instruction: u64,
  pub stack: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
  Frame,
  Controls,
  Contents,
}

impl Image {
  pub fn capture(words: [u64; 18], floating_point: Sector, stack: &Stack) -> Result<Self, Never> {
    let mut image = Self([[0; 512]; 10]);
    let [general, floating, pages @ ..] = &mut image.0;

    for (out, byte) in general
      .iter_mut()
      .zip(words.into_iter().flat_map(u64::to_le_bytes))
    {
      *out = byte;
    }

    *floating = floating_point;

    for (page, sector) in pages.iter_mut().zip(stack.as_chunks::<512>().0) {
      *page = *sector;
    }

    Ok(image)
  }

  pub fn words(&self) -> Result<[u64; 18], Never> {
    let [general, ..] = &self.0;
    let mut words = [0; 18];

    for (word, bytes) in words.iter_mut().zip(general.as_chunks::<8>().0) {
      *word = u64::from_le_bytes(*bytes);
    }

    Ok(words)
  }

  pub fn header(&self, site: &Checkpoint<'_>) -> Result<Sector, Invalid> {
    let Ok([.., instruction, flags, stack]) = self.words();

    match Equality::from(
      (&instruction, &stack, &flags) == (&site.instruction, &site.stack, &0x202),
    ) {
      Equality::Equal => {}
      Equality::Unequal => return Err(Invalid::Frame),
    }

    self.verify_header(site)
  }

  fn verify_header(&self, site: &Checkpoint<'_>) -> Result<[u8; 512], Invalid> {
    let [_, floating, ..] = &self.0;

    match (floating.first_chunk::<2>(), floating.get(24..28)) {
      (Some([0x7f, 3]), Some([0x80, 0x1f, 0, 0])) => {}
      _ => return Err(Invalid::Controls),
    }

    let Ok(code) = fnv1a::of64(site.program);
    let Ok(body) = fnv1a::of64(self.0.as_flattened());
    let mut header = [0; 512];
    let fields = (*b"CONSHIB1")
      .into_iter()
      .chain(code.to_le_bytes())
      .chain(body.to_le_bytes());

    for (destination, source) in header.iter_mut().zip(fields) {
      *destination = source;
    }

    Ok(header)
  }

  pub fn verify(&self, site: &Checkpoint<'_>, header: &Sector) -> Result<(), Invalid> {
    let canonical = self.header(site)?;

    match Equality::from(canonical == *header) {
      Equality::Equal => Ok(()),
      Equality::Unequal => Err(Invalid::Contents),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn binds_program_registers_and_the_entire_stack_to_one_checkpoint() -> Result<(), Invalid> {
    let mut words = [47; 18];
    let [.., pc, flags, sp] = &mut words;
    *pc = 41;
    *flags = 0x202;
    *sp = 4088;
    let site = Checkpoint {
      program: b"first",
      instruction: *pc,
      stack: *sp,
    };
    let mut floating = [0; 512];
    let [low, high, ..] = &mut floating;
    *low = 0x7f;
    *high = 3;
    let mxcsr = floating.get_mut(24..28).ok_or(Invalid::Controls)?;

    for (byte, value) in mxcsr.iter_mut().zip(0x1f80_u32.to_le_bytes()) {
      *byte = value;
    }

    let Ok(mut image) = Image::capture(words, floating, &[29; 4096]);
    let header = image.header(&site)?;
    assert_eq!(image.words(), Ok(words));
    image.verify(&site, &header)?;
    assert_eq!(
      image.verify(
        &Checkpoint {
          program: b"replacement",
          ..site
        },
        &header
      ),
      Err(Invalid::Contents)
    );
    assert_eq!(
      image.header(&Checkpoint {
        instruction: 0,
        ..site
      }),
      Err(Invalid::Frame)
    );
    assert_eq!(
      image.header(&Checkpoint { stack: 0, ..site }),
      Err(Invalid::Frame)
    );
    let [_, _, .., last] = &mut image.0;
    let [.., byte] = last;
    *byte ^= 1;
    assert_eq!(image.verify(&site, &header), Err(Invalid::Contents));
    let control = floating.get_mut(24..28).ok_or(Invalid::Controls)?;
    control.fill(0xff);
    let Ok(bad) = Image::capture(words, floating, &[29; 4096]);
    assert_eq!(bad.header(&site), Err(Invalid::Controls));
    Ok(())
  }
}
