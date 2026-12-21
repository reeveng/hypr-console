use super::{Error, Result};
use core::fmt;

use crate::wire::InternetProtocolVersion6Address;

enum_with_unknown! {
    pub enum InternetProtocolVersion6RoutingType(u8) {
        Type0 = 0,
        Nimrod = 1,
        Type2 = 2,
        Rpl = 3,
        Experiment1 = 253,
        Experiment2 = 254,
        Reserved = 252
    }
}

impl fmt::Display for InternetProtocolVersion6RoutingType {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetProtocolVersion6RoutingType::Type0 => write!(f, "Type0"),
      InternetProtocolVersion6RoutingType::Nimrod => write!(f, "Nimrod"),
      InternetProtocolVersion6RoutingType::Type2 => write!(f, "Type2"),
      InternetProtocolVersion6RoutingType::Rpl => write!(f, "Rpl"),
      InternetProtocolVersion6RoutingType::Experiment1 => write!(f, "Experiment1"),
      InternetProtocolVersion6RoutingType::Experiment2 => write!(f, "Experiment2"),
      InternetProtocolVersion6RoutingType::Reserved => write!(f, "Reserved"),
      InternetProtocolVersion6RoutingType::Unknown(id) => write!(f, "{id}"),
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
pub struct InternetProtocolVersion6RoutingHeader<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const MIN_HEADER_SIZE: u32 = 2;

  pub const TYPE: u32 = 0;

  pub const SEG_LEFT: u32 = 1;

  pub const HOME_ADDRESS: Field = 6..22;

  pub const CMPR: u32 = 2;

  pub const PAD: u32 = 3;

  pub const ADDRESSES: u32 = 6;
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6RoutingHeader<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<InternetProtocolVersion6RoutingHeader<T>, console_core_never::Never>
  {
    Ok(InternetProtocolVersion6RoutingHeader { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<InternetProtocolVersion6RoutingHeader<T>> {
    let Ok(header) = Self::new_unchecked(buffer);
    header.check_len()?;
    Ok(header)
  }

  pub fn check_len(&self) -> Result<()> {
    let len = {
      let Ok(length) =
        console_core_number_conversion::fitted::<_, u32>(self.buffer.as_ref().len());
      length
    };

    match crate::explicit_answers::Flag::from(len < field::MIN_HEADER_SIZE) {
      crate::explicit_answers::Flag::Set => {
        return Err(Error);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(routing_type) = self.routing_type();

    match routing_type {
      InternetProtocolVersion6RoutingType::Type2 => match len.cmp(&field::HOME_ADDRESS.end) {
        core::cmp::Ordering::Less => return Err(Error),
        core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
      },
      InternetProtocolVersion6RoutingType::Rpl => match len.cmp(&field::ADDRESSES) {
        core::cmp::Ordering::Less => return Err(Error),
        core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {}
      },
      InternetProtocolVersion6RoutingType::Type0
      | InternetProtocolVersion6RoutingType::Nimrod
      | InternetProtocolVersion6RoutingType::Experiment1
      | InternetProtocolVersion6RoutingType::Experiment2
      | InternetProtocolVersion6RoutingType::Reserved
      | InternetProtocolVersion6RoutingType::Unknown(_) => (),
    }

    Ok(())
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }

  #[inline]
  pub fn routing_type(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6RoutingType, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6RoutingType::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::TYPE);
      byte
    }))
  }

  #[inline]
  pub fn segments_left(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::byte(data, field::SEG_LEFT)
  }
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6RoutingHeader<T> {
  pub fn home_address(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6Address, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6Address::from_octets({
      let Ok(bytes) = crate::slice_storage::octets({
        let Ok(part) = crate::slice_storage::region(data, field::HOME_ADDRESS);
        part
      });
      bytes
    }))
  }
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6RoutingHeader<T> {
  pub fn cmpr_i(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u8::wrapping_shr(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::CMPR);
        byte
      },
      4_u32,
    ))
  }

  pub fn cmpr_e(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::CMPR);
        byte
      } & 0xf,
    )
  }

  pub fn pad(&self) -> core::result::Result<u8, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(u8::wrapping_shr(
      {
        let Ok(byte) = crate::slice_storage::byte(data, field::PAD);
        byte
      },
      4_u32,
    ))
  }

  pub fn addresses(&self) -> core::result::Result<&[u8], console_core_never::Never> {
    let data = self.buffer.as_ref();

    crate::slice_storage::region(data, field::ADDRESSES..)
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6RoutingHeader<T> {
  #[inline]
  pub fn set_routing_type(
    &mut self,
    value: InternetProtocolVersion6RoutingType,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<
          crate::wire::version_6_routing::InternetProtocolVersion6RoutingType,
        >>::from(value);
        let Ok(()) = crate::slice_storage::put(data, field::TYPE, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_segments_left(
    &mut self,
    value: u8,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = value;
        let Ok(()) = crate::slice_storage::put(data, field::SEG_LEFT, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn clear_reserved(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(routing_type) = self.routing_type();
      let data = self.buffer.as_mut();

      match routing_type {
        InternetProtocolVersion6RoutingType::Type2 => {
          {
            let octet = 0;
            let Ok(()) = crate::slice_storage::put(data, 2, octet);
          };

          {
            let octet = 0;
            let Ok(()) = crate::slice_storage::put(data, 3, octet);
          };

          {
            let octet = 0;
            let Ok(()) = crate::slice_storage::put(data, 4, octet);
          };

          {
            let octet = 0;
            let Ok(()) = crate::slice_storage::put(data, 5, octet);
          };
        }
        InternetProtocolVersion6RoutingType::Rpl => {
          {
            let octet = {
              let Ok(byte) = crate::slice_storage::byte(data, field::PAD);
              byte
            } & 0xF0;
            let Ok(()) = crate::slice_storage::put(data, field::PAD, octet);
          };

          {
            let octet = 0;
            let Ok(()) = crate::slice_storage::put(data, 4, octet);
          };

          {
            let octet = 0;
            let Ok(()) = crate::slice_storage::put(data, 5, octet);
          };
        }

        InternetProtocolVersion6RoutingType::Type0
        | InternetProtocolVersion6RoutingType::Nimrod
        | InternetProtocolVersion6RoutingType::Experiment1
        | InternetProtocolVersion6RoutingType::Experiment2
        | InternetProtocolVersion6RoutingType::Reserved
        | InternetProtocolVersion6RoutingType::Unknown(_) => {}
      }
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6RoutingHeader<T> {
  pub fn set_home_address(
    &mut self,
    value: InternetProtocolVersion6Address,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let Ok(()) = crate::slice_storage::copy(
        {
          let Ok(part) = crate::slice_storage::region_mut(data, field::HOME_ADDRESS);
          part
        },
        &value.octets(),
      );
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6RoutingHeader<T> {
  pub fn set_cmpr_i(&mut self, value: u8) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let raw = u8::wrapping_shl(value, 4_u32)
        | ({
          let Ok(byte) = crate::slice_storage::byte(data, field::CMPR);
          byte
        } & 0xF);

      {
        let octet = raw;
        let Ok(()) = crate::slice_storage::put(data, field::CMPR, octet);
      };
    };

    Ok(())
  }

  pub fn set_cmpr_e(&mut self, value: u8) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let raw = (value & 0xF)
        | ({
          let Ok(byte) = crate::slice_storage::byte(data, field::CMPR);
          byte
        } & 0xF0);

      {
        let octet = raw;
        let Ok(()) = crate::slice_storage::put(data, field::CMPR, octet);
      };
    };

    Ok(())
  }

  pub fn set_pad(&mut self, value: u8) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = u8::wrapping_shl(value, 4_u32);
        let Ok(()) = crate::slice_storage::put(data, field::PAD, octet);
      };
    };

    Ok(())
  }

  pub fn set_addresses(
    &mut self,
    value: &[u8],
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();
      let addresses = {
        let Ok(part) = crate::slice_storage::region_mut(data, field::ADDRESSES..);
        part
      };
      let Ok(()) = crate::slice_storage::copy(addresses, value);
    };

    Ok(())
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetProtocolVersion6RoutingHeader<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match InternetProtocolVersion6RoutingRepresentation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "IPv6 Routing ({err})")?;
        Ok(())
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum InternetProtocolVersion6RoutingRepresentation<'a> {
  Type2 {
    segments_left: u8,
    home_address: InternetProtocolVersion6Address,
  },
  Rpl {
    segments_left: u8,
    cmpr_i: u8,
    cmpr_e: u8,
    pad: u8,
    addresses: &'a [u8],
  },
}

impl<'a> InternetProtocolVersion6RoutingRepresentation<'a> {
  pub fn parse<T>(
    header: &'a InternetProtocolVersion6RoutingHeader<&'a T>,
  ) -> Result<InternetProtocolVersion6RoutingRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    header.check_len()?;

    let Ok(routing_type) = header.routing_type();

    match routing_type {
      InternetProtocolVersion6RoutingType::Type2 => {
        let Ok(segments_left) = header.segments_left();
        let Ok(home_address) = header.home_address();

        Ok(InternetProtocolVersion6RoutingRepresentation::Type2 {
          segments_left,
          home_address,
        })
      }
      InternetProtocolVersion6RoutingType::Rpl => {
        let Ok(segments_left) = header.segments_left();
        let Ok(cmpr_i) = header.cmpr_i();
        let Ok(cmpr_e) = header.cmpr_e();
        let Ok(pad) = header.pad();
        let Ok(addresses) = header.addresses();

        Ok(InternetProtocolVersion6RoutingRepresentation::Rpl {
          segments_left,
          cmpr_i,
          cmpr_e,
          pad,
          addresses,
        })
      }

      InternetProtocolVersion6RoutingType::Type0
      | InternetProtocolVersion6RoutingType::Nimrod
      | InternetProtocolVersion6RoutingType::Experiment1
      | InternetProtocolVersion6RoutingType::Experiment2
      | InternetProtocolVersion6RoutingType::Reserved
      | InternetProtocolVersion6RoutingType::Unknown(_) => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match self {
      InternetProtocolVersion6RoutingRepresentation::Type2 { home_address, .. } => {
        u32::wrapping_add(u32::wrapping_add(2, 4), {
          let Ok(length) =
            console_core_number_conversion::fitted::<_, u32>(home_address.octets().len());
          length
        })
      }
      InternetProtocolVersion6RoutingRepresentation::Rpl { addresses, .. } => {
        u32::wrapping_add(u32::wrapping_add(2, 4), {
          let Ok(length) = console_core_number_conversion::fitted::<_, u32>(addresses.len());
          length
        })
      }
    })
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized>(
    &self,
    header: &mut InternetProtocolVersion6RoutingHeader<&mut T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    match *self {
      InternetProtocolVersion6RoutingRepresentation::Type2 {
        segments_left,
        home_address,
      } => {
        let Ok(()) = header.set_routing_type(InternetProtocolVersion6RoutingType::Type2);
        let Ok(()) = header.set_segments_left(segments_left);
        let Ok(()) = header.clear_reserved();
        let Ok(()) = header.set_home_address(home_address);
      }
      InternetProtocolVersion6RoutingRepresentation::Rpl {
        segments_left,
        cmpr_i,
        cmpr_e,
        pad,
        addresses,
      } => {
        let Ok(()) = header.set_routing_type(InternetProtocolVersion6RoutingType::Rpl);
        let Ok(()) = header.set_segments_left(segments_left);
        let Ok(()) = header.set_cmpr_i(cmpr_i);
        let Ok(()) = header.set_cmpr_e(cmpr_e);
        let Ok(()) = header.set_pad(pad);
        let Ok(()) = header.clear_reserved();
        let Ok(()) = header.set_addresses(addresses);
      }
    };

    Ok(())
  }
}

impl<'a> fmt::Display for InternetProtocolVersion6RoutingRepresentation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetProtocolVersion6RoutingRepresentation::Type2 {
        segments_left,
        home_address,
      } => {
        write!(
          f,
          "IPv6 Routing type={} seg_left={} home_address={}",
          InternetProtocolVersion6RoutingType::Type2,
          segments_left,
          home_address
        )
      }
      InternetProtocolVersion6RoutingRepresentation::Rpl {
        segments_left,
        cmpr_i,
        cmpr_e,
        pad,
        ..
      } => {
        write!(
          f,
          "IPv6 Routing type={} seg_left={} cmpr_i={} cmpr_e={} pad={}",
          InternetProtocolVersion6RoutingType::Rpl,
          segments_left,
          cmpr_i,
          cmpr_e,
          pad
        )
      }
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static BYTES_TYPE2: [u8; 22] = [
    0x2, 0x1, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x1,
  ];

  static REPR_TYPE2: InternetProtocolVersion6RoutingRepresentation =
    InternetProtocolVersion6RoutingRepresentation::Type2 {
      segments_left: 1,
      home_address: InternetProtocolVersion6Address::LOCALHOST,
    };

  static BYTES_SRH_FULL: [u8; 38] = [
    0x3, 0x2, 0x0, 0x0, 0x0, 0x0, 0xfd, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x2, 0xfd, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
    0x3, 0x1,
  ];

  static REPR_SRH_FULL: InternetProtocolVersion6RoutingRepresentation =
    InternetProtocolVersion6RoutingRepresentation::Rpl {
      segments_left: 2,
      cmpr_i: 0,
      cmpr_e: 0,
      pad: 0,
      addresses: &[
        0xfd, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x2, 0xfd,
        0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x3, 0x1,
      ],
    };

  static BYTES_SRH_ELIDED: [u8; 14] = [
    0x3, 0x2, 0xfe, 0x50, 0x0, 0x0, 0x2, 0x3, 0x1, 0x0, 0x0, 0x0, 0x0, 0x0,
  ];

  static REPR_SRH_ELIDED: InternetProtocolVersion6RoutingRepresentation =
    InternetProtocolVersion6RoutingRepresentation::Rpl {
      segments_left: 2,
      cmpr_i: 15,
      cmpr_e: 14,
      pad: 5,
      addresses: &[0x2, 0x3, 0x1, 0x0, 0x0, 0x0, 0x0, 0x0],
    };

  #[test]
  fn test_check_len() {
    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6RoutingHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&BYTES_TYPE2, ..3);
          part
        });
        explicit_value
      }
      .check_len()
    );
    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6RoutingHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&BYTES_SRH_FULL, ..3);
          part
        });
        explicit_value
      }
      .check_len()
    );
    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6RoutingHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&BYTES_SRH_ELIDED, ..3);
          part
        });
        explicit_value
      }
      .check_len()
    );

    assert_eq!(
      Ok(()),
      {
        let Ok(explicit_value) = InternetProtocolVersion6RoutingHeader::new_unchecked(
          ::core::convert::AsRef::<[_]>::as_ref(&BYTES_TYPE2),
        );
        explicit_value
      }
      .check_len()
    );
    assert_eq!(
      Ok(()),
      {
        let Ok(explicit_value) = InternetProtocolVersion6RoutingHeader::new_unchecked(
          ::core::convert::AsRef::<[_]>::as_ref(&BYTES_SRH_FULL),
        );
        explicit_value
      }
      .check_len()
    );
    assert_eq!(
      Ok(()),
      {
        let Ok(explicit_value) = InternetProtocolVersion6RoutingHeader::new_unchecked(
          ::core::convert::AsRef::<[_]>::as_ref(&BYTES_SRH_ELIDED),
        );
        explicit_value
      }
      .check_len()
    );
  }

  #[test]
  fn test_header_deconstruct() {
    let Ok(header) = InternetProtocolVersion6RoutingHeader::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&BYTES_TYPE2),
    );
    let Ok(routing_type) = header.routing_type();
    assert_eq!(routing_type, InternetProtocolVersion6RoutingType::Type2);
    let Ok(segments_left) = header.segments_left();
    assert_eq!(segments_left, 1);
    let Ok(home_address) = header.home_address();
    assert_eq!(home_address, InternetProtocolVersion6Address::LOCALHOST);

    let Ok(header_2) = InternetProtocolVersion6RoutingHeader::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&BYTES_SRH_FULL),
    );
    let Ok(header_2_routing_type) = header_2.routing_type();
    assert_eq!(
      header_2_routing_type,
      InternetProtocolVersion6RoutingType::Rpl
    );
    let Ok(header_2_segments_left) = header_2.segments_left();
    assert_eq!(header_2_segments_left, 2);
    let Ok(addresses) = header_2.addresses();
    assert_eq!(addresses, {
      let Ok(part) = crate::slice_storage::region(&BYTES_SRH_FULL, 6..);
      part
    });

    let Ok(header_3) = InternetProtocolVersion6RoutingHeader::new_unchecked(
      ::core::convert::AsRef::<[_]>::as_ref(&BYTES_SRH_ELIDED),
    );
    let Ok(header_3_routing_type) = header_3.routing_type();
    assert_eq!(
      header_3_routing_type,
      InternetProtocolVersion6RoutingType::Rpl
    );
    let Ok(header_3_segments_left) = header_3.segments_left();
    assert_eq!(header_3_segments_left, 2);
    let Ok(header_3_addresses) = header_3.addresses();
    assert_eq!(header_3_addresses, {
      let Ok(part) = crate::slice_storage::region(&BYTES_SRH_ELIDED, 6..);
      part
    });
  }

  #[test]
  fn test_repr_parse_valid() -> ::core::result::Result<(), crate::wire::Error> {
    let header = InternetProtocolVersion6RoutingHeader::new_checked(
      ::core::convert::AsRef::<[_]>::as_ref(&BYTES_TYPE2),
    )?;
    let repr = InternetProtocolVersion6RoutingRepresentation::parse(&header)?;
    assert_eq!(repr, REPR_TYPE2);

    let header_2 =
      InternetProtocolVersion6RoutingHeader::new_checked(::core::convert::AsRef::<[_]>::as_ref(
        &BYTES_SRH_FULL,
      ))?;
    let repr_2 = InternetProtocolVersion6RoutingRepresentation::parse(&header_2)?;
    assert_eq!(repr_2, REPR_SRH_FULL);

    let header_3 =
      InternetProtocolVersion6RoutingHeader::new_checked(::core::convert::AsRef::<[_]>::as_ref(
        &BYTES_SRH_ELIDED,
      ))?;
    let repr_3 = InternetProtocolVersion6RoutingRepresentation::parse(&header_3)?;
    assert_eq!(repr_3, REPR_SRH_ELIDED);
    Ok(())
  }

  #[test]
  fn test_repr_emit() {
    let mut bytes = [0xFFu8; 22];
    let Ok(mut header) = InternetProtocolVersion6RoutingHeader::new_unchecked({
      let _explicit_part = &mut bytes;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = REPR_TYPE2.emit(&mut header);
    let Ok(inner) = header.into_inner();
    assert_eq!(inner, ::core::convert::AsRef::<[_]>::as_ref(&BYTES_TYPE2));

    let mut bytes_2 = [0xFFu8; 38];
    let Ok(mut header_2) = InternetProtocolVersion6RoutingHeader::new_unchecked({
      let _explicit_part = &mut bytes_2;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = REPR_SRH_FULL.emit(&mut header_2);
    let Ok(header_2_inner) = header_2.into_inner();
    assert_eq!(
      header_2_inner,
      ::core::convert::AsRef::<[_]>::as_ref(&BYTES_SRH_FULL)
    );

    let mut bytes_3 = [0xFFu8; 14];
    let Ok(mut header_3) = InternetProtocolVersion6RoutingHeader::new_unchecked({
      let _explicit_part = &mut bytes_3;
      let _explicit_slice: &mut [_] = _explicit_part;
      _explicit_slice
    });
    let Ok(()) = REPR_SRH_ELIDED.emit(&mut header_3);
    let Ok(header_3_inner) = header_3.into_inner();
    assert_eq!(
      header_3_inner,
      ::core::convert::AsRef::<[_]>::as_ref(&BYTES_SRH_ELIDED)
    );
  }

  #[test]
  fn test_buffer_len() {
    let Ok(buffer_len) = REPR_TYPE2.buffer_len();
    assert_eq!(buffer_len, 22);
    assert_eq!(
      {
        let Ok(explicit_value) = REPR_SRH_FULL.buffer_len();
        explicit_value
      },
      38
    );
    assert_eq!(
      {
        let Ok(explicit_value) = REPR_SRH_ELIDED.buffer_len();
        explicit_value
      },
      14
    );
  }
}
