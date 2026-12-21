use super::{Error, Result};
use core::fmt;

use crate::network_byte_order::NetworkEndian;

#[derive(Debug, PartialEq, Eq)]
pub struct InternetProtocolVersion6FragmentHeader<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const FR_OF_M: Field = 0..2;

  pub const IDENT: Field = 2..6;
  pub const M: u32 = 1;
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6FragmentHeader<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<InternetProtocolVersion6FragmentHeader<T>, console_core_never::Never>
  {
    Ok(InternetProtocolVersion6FragmentHeader { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<InternetProtocolVersion6FragmentHeader<T>> {
    let Ok(header) = Self::new_unchecked(buffer);
    header.check_len()?;
    Ok(header)
  }

  pub fn check_len(&self) -> Result<()> {
    let data = self.buffer.as_ref();
    let len = {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
      length
    };

    match crate::explicit_answers::Flag::from(len < field::IDENT.end) {
      crate::explicit_answers::Flag::Set => Err(Error),
      crate::explicit_answers::Flag::Clear => Ok(()),
    }
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn frag_offset(&self) -> core::result::Result<u16, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u16::wrapping_shr(
      {
        let Ok(explicit_value) = NetworkEndian::read_u16({
          let Ok(part) = crate::slice_storage::region(data, field::FR_OF_M);
          part
        });
        explicit_value
      },
      3_u32,
    ))
  }

  #[inline]
  pub fn more_frags(
    &self,
  ) -> core::result::Result<crate::explicit_answers::MoreFragments, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(crate::explicit_answers::MoreFragments::from(
      ({
        let Ok(byte) = crate::slice_storage::byte(data, field::M);
        byte
      } & 0x1)
        == 1,
    ))
  }

  #[inline]
  pub fn ident(&self) -> core::result::Result<u32, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok({
      let Ok(explicit_value) = NetworkEndian::read_u32({
        let Ok(part) = crate::slice_storage::region(data, field::IDENT);
        part
      });
      explicit_value
    })
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6FragmentHeader<T> {
  #[inline]
  pub fn clear_reserved(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = {
          let Ok(byte) = crate::slice_storage::byte(data, field::M);
          byte
        } & 0xf9;
        let Ok(()) = crate::slice_storage::put(data, field::M, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_frag_offset(
    &mut self,
    value: u16,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      let raw = u16::wrapping_shl(value & 0x1fff, 3_u32)
        | u16::from(
          {
            let Ok(byte) = crate::slice_storage::byte(data, field::M);
            byte
          } & 0x7,
        );
      let Ok(()) = NetworkEndian::write_u16(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::FR_OF_M);
          part
        },
        raw,
      );
    };

    Ok(())
  }

  #[inline]
  pub fn set_more_frags(
    &mut self,
    value: crate::explicit_answers::MoreFragments,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      let raw = ({
        let Ok(byte) = crate::slice_storage::byte(data, field::M);
        byte
      } & 0xfe)
        | (match value {
          crate::explicit_answers::MoreFragments::More => 1,
          crate::explicit_answers::MoreFragments::Last => 0,
        } & 0x1);

      {
        let octet = raw;
        let Ok(()) = crate::slice_storage::put(data, field::M, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_ident(&mut self, value: u32) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = NetworkEndian::write_u32(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::IDENT);
          part
        },
        value,
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetProtocolVersion6FragmentHeader<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match InternetProtocolVersion6FragmentRepresentation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "IPv6 Fragment ({err})")?;
        Ok(())
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct InternetProtocolVersion6FragmentRepresentation {
  pub frag_offset: u16,
  pub more_frags: bool,
  pub ident: u32,
}

impl InternetProtocolVersion6FragmentRepresentation {
  pub fn parse<T>(
    header: &InternetProtocolVersion6FragmentHeader<&T>,
  ) -> Result<InternetProtocolVersion6FragmentRepresentation>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    header.check_len()?;
    let Ok(frag_offset) = header.frag_offset();

    let Ok(more_frags) = header.more_frags();

    Ok(InternetProtocolVersion6FragmentRepresentation {
      frag_offset,
      more_frags: matches!(more_frags, crate::explicit_answers::MoreFragments::More),
      ident: {
        let Ok(explicit_value) = header.ident();
        explicit_value
      },
    })
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(field::IDENT.end)
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized>(
    &self,
    header: &mut InternetProtocolVersion6FragmentHeader<&mut T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = header.clear_reserved();
      let Ok(()) = header.set_frag_offset(self.frag_offset);
      let Ok(()) = header.set_more_frags(crate::explicit_answers::MoreFragments::from(
        self.more_frags,
      ));
      let Ok(()) = header.set_ident(self.ident);
    };

    Ok(())
  }
}

impl fmt::Display for InternetProtocolVersion6FragmentRepresentation {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(
      f,
      "IPv6 Fragment offset={} more={} ident={}",
      self.frag_offset, self.more_frags, self.ident
    )
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static BYTES_HEADER_MORE_FRAG: [u8; 6] = [0x0, 0x1, 0x0, 0x0, 0x30, 0x39];

  static BYTES_HEADER_LAST_FRAG: [u8; 6] = [0xa, 0x0, 0x0, 0x1, 0x9, 0x32];

  #[test]
  fn test_check_len() {
    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6FragmentHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&BYTES_HEADER_MORE_FRAG, ..5);
          part
        });
        explicit_value
      }
      .check_len()
    );

    assert_eq!(
      Ok(()),
      {
        let Ok(explicit_value) =
          InternetProtocolVersion6FragmentHeader::new_unchecked(&BYTES_HEADER_MORE_FRAG);
        explicit_value
      }
      .check_len()
    );
  }

  #[test]
  fn test_header_deconstruct() {
    let Ok(header) =
      InternetProtocolVersion6FragmentHeader::new_unchecked(&BYTES_HEADER_MORE_FRAG);
    let Ok(frag_offset) = header.frag_offset();
    assert_eq!(frag_offset, 0);
    let Ok(more_frags) = header.more_frags();
    assert!(matches!(
      more_frags,
      crate::explicit_answers::MoreFragments::More
    ));
    let Ok(ident) = header.ident();
    assert_eq!(ident, 12345);

    let Ok(header_2) =
      InternetProtocolVersion6FragmentHeader::new_unchecked(&BYTES_HEADER_LAST_FRAG);
    let Ok(header_frag_offset) = header_2.frag_offset();
    assert_eq!(header_frag_offset, 320);
    let Ok(header_more_frags) = header_2.more_frags();
    assert!(!matches!(
      header_more_frags,
      crate::explicit_answers::MoreFragments::More
    ));
    let Ok(header_ident) = header_2.ident();
    assert_eq!(header_ident, 67890);
  }

  #[test]
  fn test_repr_parse_valid() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(header) =
      InternetProtocolVersion6FragmentHeader::new_unchecked(&BYTES_HEADER_MORE_FRAG);
    let repr = InternetProtocolVersion6FragmentRepresentation::parse(&header)?;
    assert_eq!(
      repr,
      InternetProtocolVersion6FragmentRepresentation {
        frag_offset: 0,
        more_frags: true,
        ident: 12345
      }
    );

    let Ok(header_2) =
      InternetProtocolVersion6FragmentHeader::new_unchecked(&BYTES_HEADER_LAST_FRAG);
    let repr_2 = InternetProtocolVersion6FragmentRepresentation::parse(&header_2)?;
    assert_eq!(
      repr_2,
      InternetProtocolVersion6FragmentRepresentation {
        frag_offset: 320,
        more_frags: false,
        ident: 67890
      }
    );
    Ok(())
  }

  #[test]
  fn test_repr_emit() {
    let repr = InternetProtocolVersion6FragmentRepresentation {
      frag_offset: 0,
      more_frags: true,
      ident: 12345,
    };
    let mut bytes = [0u8; 6];
    let Ok(mut header) = InternetProtocolVersion6FragmentHeader::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut header);
    let Ok(inner) = header.into_inner();
    assert_eq!(inner, {
      let Ok(part) = crate::slice_storage::region(&BYTES_HEADER_MORE_FRAG, 0..6);
      part
    });

    let repr_2 = InternetProtocolVersion6FragmentRepresentation {
      frag_offset: 320,
      more_frags: false,
      ident: 67890,
    };
    let mut bytes_2 = [0u8; 6];
    let Ok(mut header_2) = InternetProtocolVersion6FragmentHeader::new_unchecked(&mut bytes_2);
    let Ok(()) = repr_2.emit(&mut header_2);
    let Ok(header_2_inner) = header_2.into_inner();
    assert_eq!(header_2_inner, {
      let Ok(part) = crate::slice_storage::region(&BYTES_HEADER_LAST_FRAG, 0..6);
      part
    });
  }

  #[test]
  fn test_buffer_len() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(header) =
      InternetProtocolVersion6FragmentHeader::new_unchecked(&BYTES_HEADER_MORE_FRAG);
    let repr = InternetProtocolVersion6FragmentRepresentation::parse(&header)?;
    let Ok(buffer_len) = repr.buffer_len();
    assert_eq!(buffer_len, {
      let Ok(length) =
        console_core_number_conversion::fitted::<_, u32>(BYTES_HEADER_MORE_FRAG.len());
      length
    });
    Ok(())
  }
}
