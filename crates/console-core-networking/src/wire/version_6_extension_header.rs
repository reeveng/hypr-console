use super::InternetProtocol;
use super::{Error, Result};

mod field {
  use crate::wire::field::*;

  pub const MIN_HEADER_SIZE: u32 = 8;

  pub const NXT_HDR: u32 = 0;
  pub const LENGTH: u32 = 1;

  pub fn payload(length_field: u8) -> core::result::Result<Field, console_core_never::Never> {
    let bytes = u32::wrapping_add(u32::wrapping_mul(u32::from(length_field), 8), 8);

    Ok(2..bytes)
  }
}

#[derive(Debug, PartialEq, Eq)]
pub struct InternetProtocolVersion6ExtHeader<T: AsRef<[u8]>> {
  buffer: T,
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6ExtHeader<T> {
  pub const fn new_unchecked(buffer: T) -> core::result::Result<Self, console_core_never::Never> {
    Ok(InternetProtocolVersion6ExtHeader { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<Self> {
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

    match crate::explicit_answers::Flag::from(len < field::MIN_HEADER_SIZE) {
      crate::explicit_answers::Flag::Set => {
        return Err(Error);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(of) = field::payload({
      let Ok(byte) = crate::slice_storage::byte(data, field::LENGTH);
      byte
    });

    match len.cmp(&of.end) {
      core::cmp::Ordering::Less => {
        return Err(Error);
      }
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
    }

    Ok(())
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  pub fn next_header(&self) -> core::result::Result<InternetProtocol, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocol::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::NXT_HDR);
      byte
    }))
  }

  pub fn header_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::LENGTH)
  }
}

impl<'h, T: AsRef<[u8]> + ?Sized> InternetProtocolVersion6ExtHeader<&'h T> {
  pub fn payload(&self) -> core::result::Result<&'h [u8], console_core_never::Never> {
    let data = self.buffer.as_ref();

    let Ok(range) = field::payload({
      let Ok(byte) = crate::slice_storage::byte(data, field::LENGTH);
      byte
    });
    crate::slice_storage::region(data, range)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6ExtHeader<T> {
  #[inline]
  pub fn set_next_header(
    &mut self,
    value: InternetProtocol,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<crate::wire::InternetProtocol>>::from(value);
        let Ok(()) = crate::slice_storage::put(data, field::NXT_HDR, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_header_len(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::LENGTH, octet);
      };
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> InternetProtocolVersion6ExtHeader<&mut T> {
  #[inline]
  pub fn payload_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let data = self.buffer.as_mut();
    let len = {
      let Ok(byte) = crate::slice_storage::byte(data, field::LENGTH);
      byte
    };

    Ok({
      let Ok(part) = crate::slice_storage::region_mut(data, {
        let Ok(explicit_value) = field::payload(len);
        explicit_value
      });
      part
    })
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct InternetProtocolVersion6ExtHeaderRepresentation<'a> {
  pub next_header: InternetProtocol,
  pub length: u8,
  pub data: &'a [u8],
}

impl<'a> InternetProtocolVersion6ExtHeaderRepresentation<'a> {
  pub fn parse<T>(header: &InternetProtocolVersion6ExtHeader<&'a T>) -> Result<Self>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    header.check_len()?;
    let Ok(next_header) = header.next_header();
    let Ok(length) = header.header_len();
    let Ok(data) = header.payload();

    Ok(Self {
      next_header,
      length,
      data,
    })
  }

  pub const fn header_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(2)
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized>(
    &self,
    header: &mut InternetProtocolVersion6ExtHeader<&mut T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(()) = header.set_next_header(self.next_header);
      let Ok(()) = header.set_header_len(self.length);
    };

    Ok(())
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static REPR_PACKET_PAD4: [u8; 8] = [0x6, 0x0, 0x1, 0x4, 0x0, 0x0, 0x0, 0x0];

  static REPR_PACKET_PAD12: [u8; 16] = [
    0x06, 0x1, 0x1, 0x0C, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
  ];

  #[test]
  fn test_check_len() {
    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6ExtHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, ..0);
          part
        });
        explicit_value
      }
      .check_len()
    );

    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6ExtHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, ..1);
          part
        });
        explicit_value
      }
      .check_len()
    );

    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6ExtHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, ..7);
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
          InternetProtocolVersion6ExtHeader::new_unchecked(&REPR_PACKET_PAD4);
        explicit_value
      }
      .check_len()
    );

    assert_eq!(
      Ok(()),
      {
        let Ok(explicit_value) =
          InternetProtocolVersion6ExtHeader::new_unchecked(&REPR_PACKET_PAD12);
        explicit_value
      }
      .check_len()
    );

    let header: [u8; 8] = [0x06, 0x2, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0];
    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6ExtHeader::new_unchecked(&header);
        explicit_value
      }
      .check_len()
    );
  }

  #[test]
  fn test_header_deconstruct() {
    let Ok(header) = InternetProtocolVersion6ExtHeader::new_unchecked(&REPR_PACKET_PAD4);
    let Ok(header_header) = header.next_header();
    assert_eq!(header_header, InternetProtocol::TransmissionControlProtocol);
    let Ok(header_len) = header.header_len();
    assert_eq!(header_len, 0);
    let Ok(payload) = header.payload();
    assert_eq!(payload, {
      let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, 2..);
      part
    });

    let Ok(header_2) = InternetProtocolVersion6ExtHeader::new_unchecked(&REPR_PACKET_PAD12);
    let Ok(header_2_header) = header_2.next_header();
    assert_eq!(
      header_2_header,
      InternetProtocol::TransmissionControlProtocol
    );
    let Ok(header_2_header_len) = header_2.header_len();
    assert_eq!(header_2_header_len, 1);
    let Ok(header_2_payload) = header_2.payload();
    assert_eq!(header_2_payload, {
      let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD12, 2..);
      part
    });
  }

  #[test]
  fn test_overlong() {
    for packet in [REPR_PACKET_PAD4.as_slice(), REPR_PACKET_PAD12.as_slice()] {
      let mut bytes = packet.to_vec();
      bytes.push(0);
      let Ok(expected) = crate::slice_storage::region(packet, 2..);
      let Ok(header) = InternetProtocolVersion6ExtHeader::new_unchecked(&bytes);
      let Ok(payload) = header.payload();
      assert_eq!(payload, expected);
      let Ok(mut writable) = InternetProtocolVersion6ExtHeader::new_unchecked(&mut bytes);
      let Ok(data) = writable.payload_mut();
      assert_eq!(data, expected);
    }
  }

  #[test]
  fn test_header_len_overflow() {
    let mut bytes = vec![];
    bytes.extend(REPR_PACKET_PAD4);
    let Ok(len) = console_core_number_conversion::wrapped::<_, u8>({
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(bytes.len());
      length
    });
    let Ok(mut header) = InternetProtocolVersion6ExtHeader::new_unchecked(&mut bytes);
    let Ok(()) = header.set_header_len(u8::wrapping_add(len, 1));

    assert_eq!(
      InternetProtocolVersion6ExtHeader::new_checked(&bytes).unwrap_err(),
      Error
    );

    let mut bytes_2 = vec![];
    bytes_2.extend(REPR_PACKET_PAD12);
    let Ok(len_2) = console_core_number_conversion::wrapped::<_, u8>({
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(bytes_2.len());
      length
    });
    let Ok(()) = {
      let Ok(explicit_value) = InternetProtocolVersion6ExtHeader::new_unchecked(&mut bytes_2);
      explicit_value
    }
    .set_header_len(u8::wrapping_add(len_2, 1));

    assert_eq!(
      InternetProtocolVersion6ExtHeader::new_checked(&bytes_2).unwrap_err(),
      Error
    );
  }

  #[test]
  fn test_repr_parse_valid() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(header) = InternetProtocolVersion6ExtHeader::new_unchecked(&REPR_PACKET_PAD4);
    let repr = InternetProtocolVersion6ExtHeaderRepresentation::parse(&header)?;
    assert_eq!(
      repr,
      InternetProtocolVersion6ExtHeaderRepresentation {
        next_header: InternetProtocol::TransmissionControlProtocol,
        length: 0,
        data: {
          let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, 2..);
          part
        }
      }
    );

    let Ok(header_2) = InternetProtocolVersion6ExtHeader::new_unchecked(&REPR_PACKET_PAD12);
    let repr_2 = InternetProtocolVersion6ExtHeaderRepresentation::parse(&header_2)?;
    assert_eq!(
      repr_2,
      InternetProtocolVersion6ExtHeaderRepresentation {
        next_header: InternetProtocol::TransmissionControlProtocol,
        length: 1,
        data: {
          let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD12, 2..);
          part
        }
      }
    );
    Ok(())
  }

  #[test]
  fn test_repr_emit() {
    let repr = InternetProtocolVersion6ExtHeaderRepresentation {
      next_header: InternetProtocol::TransmissionControlProtocol,
      length: 0,
      data: {
        let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, 2..);
        part
      },
    };
    let mut bytes = [0u8; 2];
    let Ok(mut header) = InternetProtocolVersion6ExtHeader::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut header);
    let Ok(inner) = header.into_inner();
    assert_eq!(inner, {
      let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, ..2);
      part
    });

    let repr_2 = InternetProtocolVersion6ExtHeaderRepresentation {
      next_header: InternetProtocol::TransmissionControlProtocol,
      length: 1,
      data: {
        let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD12, 2..);
        part
      },
    };
    let mut bytes_2 = [0u8; 2];
    let Ok(mut header_2) = InternetProtocolVersion6ExtHeader::new_unchecked(&mut bytes_2);
    let Ok(()) = repr_2.emit(&mut header_2);
    let Ok(header_2_inner) = header_2.into_inner();
    assert_eq!(header_2_inner, {
      let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD12, ..2);
      part
    });
  }
}
