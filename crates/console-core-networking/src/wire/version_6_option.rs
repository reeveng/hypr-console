use super::{Error, Result};
use console_core_arithmetic::WithinLimitsAdd;

use crate::network_byte_order::NetworkEndian;
use core::fmt;

enum_with_unknown! {
    pub enum InternetProtocolVersion6OptionType(u8) {
        Pad1 = 0,
        PadN = 1,
        RouterAlert = 5,
        Rpl  = 0x63,
    }
}

impl fmt::Display for InternetProtocolVersion6OptionType {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetProtocolVersion6OptionType::Pad1 => write!(f, "Pad1"),
      InternetProtocolVersion6OptionType::PadN => write!(f, "PadN"),
      InternetProtocolVersion6OptionType::Rpl => write!(f, "RPL"),
      InternetProtocolVersion6OptionType::RouterAlert => write!(f, "RouterAlert"),
      InternetProtocolVersion6OptionType::Unknown(id) => write!(f, "{id}"),
    }
  }
}

enum_with_unknown! {
    pub enum InternetProtocolVersion6OptionRouterAlert(u16) {
        MulticastListenerDiscovery = 0,
        Rsvp = 1,
        ActiveNetworks = 2,
    }
}

impl InternetProtocolVersion6OptionRouterAlert {
  pub const DATA_LEN: u8 = 2;
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Hash)]
pub enum InternetProtocolVersion6OptionFailureType {
  Skip,
  Discard,
  DiscardSendAll,
  DiscardSendUnicast,
}

impl From<u8> for InternetProtocolVersion6OptionFailureType {
  fn from(value: u8) -> Self {
    match value {
      0..=63 => Self::Skip,
      64..=127 => Self::Discard,
      128..=191 => Self::DiscardSendAll,
      192..=255 => Self::DiscardSendUnicast,
    }
  }
}

impl From<InternetProtocolVersion6OptionFailureType> for u8 {
  fn from(value: InternetProtocolVersion6OptionFailureType) -> Self {
    match value {
      InternetProtocolVersion6OptionFailureType::Skip => 0b00000000,
      InternetProtocolVersion6OptionFailureType::Discard => 0b01000000,
      InternetProtocolVersion6OptionFailureType::DiscardSendAll => 0b10000000,
      InternetProtocolVersion6OptionFailureType::DiscardSendUnicast => 0b11000000,
    }
  }
}

impl fmt::Display for InternetProtocolVersion6OptionFailureType {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match *self {
      InternetProtocolVersion6OptionFailureType::Skip => write!(f, "skip"),
      InternetProtocolVersion6OptionFailureType::Discard => write!(f, "discard"),
      InternetProtocolVersion6OptionFailureType::DiscardSendAll => {
        write!(f, "discard and send error")
      }
      InternetProtocolVersion6OptionFailureType::DiscardSendUnicast => {
        write!(f, "discard and send error if unicast")
      }
    }
  }
}

impl From<InternetProtocolVersion6OptionType> for InternetProtocolVersion6OptionFailureType {
  fn from(
    other: InternetProtocolVersion6OptionType,
  ) -> InternetProtocolVersion6OptionFailureType {
    let raw: u8 = <u8 as ::core::convert::From<
      crate::wire::version_6_option::InternetProtocolVersion6OptionType,
    >>::from(other);
    Self::from(raw & 0b11000000u8)
  }
}

#[derive(Debug, PartialEq, Eq)]
pub struct InternetProtocolVersion6Option<T: AsRef<[u8]>> {
  buffer: T,
}

mod field {
  use crate::wire::field::*;

  pub const TYPE: u32 = 0;

  pub const LENGTH: u32 = 1;

  pub fn data(length: u8) -> core::result::Result<Field, console_core_never::Never> {
    Ok(2..u32::wrapping_add(u32::from(length), 2))
  }
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6Option<T> {
  pub const fn new_unchecked(
    buffer: T,
  ) -> core::result::Result<InternetProtocolVersion6Option<T>, console_core_never::Never> {
    Ok(InternetProtocolVersion6Option { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<InternetProtocolVersion6Option<T>> {
    let Ok(opt) = Self::new_unchecked(buffer);
    opt.check_len()?;
    Ok(opt)
  }

  pub fn check_len(&self) -> Result<()> {
    let data = self.buffer.as_ref();
    let len = {
      let Ok(length) = console_core_number_conversion::fitted::<_, u32>(data.len());
      length
    };

    match crate::explicit_answers::Flag::from(len < field::LENGTH) {
      crate::explicit_answers::Flag::Set => {
        return Err(Error);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    {
      let match_value = {
        let Ok(option_type) = self.option_type();
        crate::explicit_answers::Flag::from(
          option_type == InternetProtocolVersion6OptionType::Pad1,
        )
      };

      match match_value {
        crate::explicit_answers::Flag::Set => {
          return Ok(());
        }
        crate::explicit_answers::Flag::Clear => {}
      }
    }

    Self::check_df(data, len)
  }

  fn check_df(data: &[u8], len: u32) -> Result<()> {
    match crate::explicit_answers::Flag::from(len == field::LENGTH) {
      crate::explicit_answers::Flag::Set => {
        return Err(Error);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    let Ok(df) = field::data({
      let Ok(byte) = crate::slice_storage::byte(data, field::LENGTH);
      byte
    });

    match len.cmp(&df.end) {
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

  #[inline]
  pub fn option_type(
    &self,
  ) -> core::result::Result<InternetProtocolVersion6OptionType, console_core_never::Never> {
    let data = self.buffer.as_ref();

    Ok(InternetProtocolVersion6OptionType::from({
      let Ok(byte) = crate::slice_storage::byte(data, field::TYPE);
      byte
    }))
  }

  #[inline]
  pub fn data_len(&self) -> core::result::Result<u8, console_core_never::Never> {
    let Ok(kind) = self.option_type();

    match kind {
      InternetProtocolVersion6OptionType::Pad1 => Ok(0),
      InternetProtocolVersion6OptionType::Rpl
      | InternetProtocolVersion6OptionType::PadN
      | InternetProtocolVersion6OptionType::RouterAlert
      | InternetProtocolVersion6OptionType::Unknown(_) => {
        crate::slice_storage::byte(self.buffer.as_ref(), field::LENGTH)
      }
    }
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> InternetProtocolVersion6Option<&'a T> {
  #[inline]
  pub fn data(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    let Ok(len) = self.data_len();
    let data = self.buffer.as_ref();

    Ok({
      let Ok(part) = crate::slice_storage::region(data, {
        let Ok(explicit_value) = field::data(len);
        explicit_value
      });
      part
    })
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]>> InternetProtocolVersion6Option<T> {
  #[inline]
  pub fn set_option_type(
    &mut self,
    value: InternetProtocolVersion6OptionType,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let data = self.buffer.as_mut();

      {
        let octet = <u8 as ::core::convert::From<
          crate::wire::version_6_option::InternetProtocolVersion6OptionType,
        >>::from(value);
        let Ok(()) = crate::slice_storage::put(data, field::TYPE, octet);
      };
    };

    Ok(())
  }

  #[inline]
  pub fn set_data_len(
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

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> InternetProtocolVersion6Option<&mut T> {
  #[inline]
  pub fn data_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    let Ok(len) = self.data_len();
    let data = self.buffer.as_mut();

    Ok({
      let Ok(part) = crate::slice_storage::region_mut(data, {
        let Ok(explicit_value) = field::data(len);
        explicit_value
      });
      part
    })
  }
}

impl<T: AsRef<[u8]> + ?Sized> fmt::Display for InternetProtocolVersion6Option<&T> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match InternetProtocolVersion6OptionRepresentation::parse(self) {
      Ok(repr) => write!(f, "{repr}"),
      Err(err) => {
        write!(f, "IPv6 Extension Option ({err})")?;
        Ok(())
      }
    }
  }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[non_exhaustive]
pub enum InternetProtocolVersion6OptionRepresentation<'a> {
  Pad1,
  PadN(u8),
  RouterAlert(InternetProtocolVersion6OptionRouterAlert),
  Unknown {
    type_: InternetProtocolVersion6OptionType,
    length: u8,
    data: &'a [u8],
  },
}

impl<'a> InternetProtocolVersion6OptionRepresentation<'a> {
  pub fn parse<T>(
    opt: &InternetProtocolVersion6Option<&'a T>,
  ) -> Result<InternetProtocolVersion6OptionRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    opt.check_len()?;

    let Ok(option_type) = opt.option_type();

    Self::parse_option_type(opt, option_type)
  }

  fn parse_option_type<T>(
    opt: &InternetProtocolVersion6Option<&'a T>,
    option_type: InternetProtocolVersion6OptionType,
  ) -> Result<InternetProtocolVersion6OptionRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    match option_type {
      InternetProtocolVersion6OptionType::Pad1 => {
        Ok(InternetProtocolVersion6OptionRepresentation::Pad1)
      }
      InternetProtocolVersion6OptionType::PadN => {
        let Ok(data_len) = opt.data_len();

        Ok(InternetProtocolVersion6OptionRepresentation::PadN(data_len))
      }
      InternetProtocolVersion6OptionType::RouterAlert => Self::parse_router_alert(opt),
      InternetProtocolVersion6OptionType::Rpl => {
        let Ok(length) = opt.data_len();
        let Ok(data) = opt.data();

        Ok(InternetProtocolVersion6OptionRepresentation::Unknown {
          type_: InternetProtocolVersion6OptionType::Rpl,
          length,
          data,
        })
      }

      unknown_type @ InternetProtocolVersion6OptionType::Unknown(_) => {
        let Ok(length) = opt.data_len();
        let Ok(data) = opt.data();

        Ok(InternetProtocolVersion6OptionRepresentation::Unknown {
          type_: unknown_type,
          length,
          data,
        })
      }
    }
  }

  fn parse_router_alert<T>(
    opt: &InternetProtocolVersion6Option<&'a T>,
  ) -> Result<InternetProtocolVersion6OptionRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    let match_value = {
      let Ok(data_len) = opt.data_len();
      crate::explicit_answers::Flag::from(
        data_len == InternetProtocolVersion6OptionRouterAlert::DATA_LEN,
      )
    };

    match match_value {
      crate::explicit_answers::Flag::Set => {
        let Ok(data) = opt.data();
        let Ok(raw) = NetworkEndian::read_u16(data);
        Ok(InternetProtocolVersion6OptionRepresentation::RouterAlert(
          InternetProtocolVersion6OptionRouterAlert::from(raw),
        ))
      }
      crate::explicit_answers::Flag::Clear => Err(Error),
    }
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(match *self {
      InternetProtocolVersion6OptionRepresentation::Pad1 => 1,
      InternetProtocolVersion6OptionRepresentation::PadN(length) => {
        {
          let Ok(explicit_value) = field::data(length);
          explicit_value
        }
        .end
      }
      InternetProtocolVersion6OptionRepresentation::RouterAlert(_) => {
        {
          let Ok(explicit_value) =
            field::data(InternetProtocolVersion6OptionRouterAlert::DATA_LEN);
          explicit_value
        }
        .end
      }
      InternetProtocolVersion6OptionRepresentation::Unknown { length, .. } => {
        {
          let Ok(explicit_value) = field::data(length);
          explicit_value
        }
        .end
      }
    })
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized>(
    &self,
    opt: &mut InternetProtocolVersion6Option<&'a mut T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    match *self {
      InternetProtocolVersion6OptionRepresentation::Pad1 => {
        let Ok(set_option_type) = opt.set_option_type(InternetProtocolVersion6OptionType::Pad1);

        set_option_type
      }
      InternetProtocolVersion6OptionRepresentation::PadN(len) => {
        let Ok(()) = opt.set_option_type(InternetProtocolVersion6OptionType::PadN);
        let Ok(()) = opt.set_data_len(len);

        let Ok(data_mut) = opt.data_mut();

        for x in data_mut.iter_mut() {
          *x = 0
        }
      }
      InternetProtocolVersion6OptionRepresentation::RouterAlert(router_alert) => {
        let Ok(()) = opt.set_option_type(InternetProtocolVersion6OptionType::RouterAlert);
        let Ok(()) = opt.set_data_len(InternetProtocolVersion6OptionRouterAlert::DATA_LEN);
        let Ok(data_mut) = opt.data_mut();
        let Ok(()) = NetworkEndian::write_u16(
          data_mut,
          <u16 as ::core::convert::From<
            crate::wire::version_6_option::InternetProtocolVersion6OptionRouterAlert,
          >>::from(router_alert),
        );
      }
      InternetProtocolVersion6OptionRepresentation::Unknown {
        type_,
        length,
        data,
      } => {
        let Ok(()) = opt.set_option_type(type_);
        let Ok(()) = opt.set_data_len(length);
        let Ok(data_mut) = opt.data_mut();
        let Ok(()) = crate::slice_storage::copy(data_mut, {
          let Ok(part) = crate::slice_storage::region(data, ..u32::from(length));
          part
        });
      }
    };

    Ok(())
  }
}

#[derive(Debug)]
enum OptionsPosition {
  Reading(u32),
  Finished,
  Failed,
}

#[derive(Debug)]
pub struct InternetProtocolVersion6OptionsIterator<'a> {
  position: OptionsPosition,
  data: &'a [u8],
}

impl<'a> InternetProtocolVersion6OptionsIterator<'a> {
  pub fn new(
    data: &'a [u8],
  ) -> core::result::Result<InternetProtocolVersion6OptionsIterator<'a>, console_core_never::Never>
  {
    Ok(InternetProtocolVersion6OptionsIterator {
      position: OptionsPosition::Reading(0),
      data,
    })
  }
}

impl<'a> Iterator for InternetProtocolVersion6OptionsIterator<'a> {
  type Item = Result<InternetProtocolVersion6OptionRepresentation<'a>>;

  fn next(&mut self) -> Option<Self::Item> {
    let position = match self.position {
      OptionsPosition::Reading(position) => position,
      OptionsPosition::Finished | OptionsPosition::Failed => return None,
    };
    let Ok(at) = console_core_number_conversion::index(position);
    let bytes = match self.data.get(at..) {
      Some([]) | None => {
        self.position = OptionsPosition::Finished;
        return None;
      }
      Some(bytes) => bytes,
    };
    let option = InternetProtocolVersion6Option::new_checked(bytes)
      .and_then(|header| InternetProtocolVersion6OptionRepresentation::parse(&header));
    self.position = match &option {
      Ok(representation) => {
        let Ok(buffer_len) = representation.buffer_len();

        OptionsPosition::Reading(position.within_limits_add(buffer_len))
      }
      Err(crate::wire::Error) => OptionsPosition::Failed,
    };
    Some(option)
  }
}

impl<'a> fmt::Display for InternetProtocolVersion6OptionRepresentation<'a> {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "IPv6 Option ")?;

    match *self {
      InternetProtocolVersion6OptionRepresentation::Pad1 => {
        write!(f, "{} ", InternetProtocolVersion6OptionType::Pad1)
      }
      InternetProtocolVersion6OptionRepresentation::PadN(len) => write!(
        f,
        "{} length={} ",
        InternetProtocolVersion6OptionType::PadN,
        len
      ),
      InternetProtocolVersion6OptionRepresentation::RouterAlert(alert) => write!(
        f,
        "{} value={:?}",
        InternetProtocolVersion6OptionType::RouterAlert,
        alert
      ),
      InternetProtocolVersion6OptionRepresentation::Unknown { type_, length, .. } => {
        write!(f, "{type_} length={length} ")
      }
    }
  }
}

#[cfg(test)]
mod test {
  use super::*;

  static IPV6OPTION_BYTES_PAD1: [u8; 1] = [0x0];
  static IPV6OPTION_BYTES_PADN: [u8; 3] = [0x1, 0x1, 0x0];
  static IPV6OPTION_BYTES_UNKNOWN: [u8; 5] = [0xff, 0x3, 0x0, 0x0, 0x0];
  static IPV6OPTION_BYTES_ROUTER_ALERT_MLD: [u8; 4] = [0x05, 0x02, 0x00, 0x00];
  static IPV6OPTION_BYTES_ROUTER_ALERT_RSVP: [u8; 4] = [0x05, 0x02, 0x00, 0x01];
  static IPV6OPTION_BYTES_ROUTER_ALERT_ACTIVE_NETWORKS: [u8; 4] = [0x05, 0x02, 0x00, 0x02];
  static IPV6OPTION_BYTES_ROUTER_ALERT_UNKNOWN: [u8; 4] = [0x05, 0x02, 0xbe, 0xef];

  #[test]
  fn test_check_len() {
    for packet in [
      IPV6OPTION_BYTES_PAD1.as_slice(),
      IPV6OPTION_BYTES_PADN.as_slice(),
      IPV6OPTION_BYTES_ROUTER_ALERT_MLD.as_slice(),
      IPV6OPTION_BYTES_UNKNOWN.as_slice(),
    ] {
      let Ok(option) = InternetProtocolVersion6Option::new_unchecked(packet);
      assert_eq!(option.check_len(), Ok(()));

      for short in (0..packet.len()).flat_map(|length| packet.get(..length)) {
        let Ok(truncated) = InternetProtocolVersion6Option::new_unchecked(short);
        assert_eq!(truncated.check_len(), Err(Error));
      }
    }
  }

  #[test]
  fn test_data_len() {
    let Ok(opt) = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PAD1);
    assert_eq!(opt.data_len(), Ok(0));
  }

  #[test]
  fn test_option_deconstruct() {
    let Ok(opt) = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PAD1);
    let Ok(option_type) = opt.option_type();
    assert_eq!(option_type, InternetProtocolVersion6OptionType::Pad1);

    let bytes: [u8; 2] = [0x1, 0x0];
    let Ok(opt_2) = InternetProtocolVersion6Option::new_unchecked(&bytes);
    let Ok(opt_2_option_type) = opt_2.option_type();
    assert_eq!(opt_2_option_type, InternetProtocolVersion6OptionType::PadN);
    let Ok(data_len) = opt_2.data_len();
    assert_eq!(data_len, 0);

    let Ok(opt_3) = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PADN);
    let Ok(opt_3_option_type) = opt_3.option_type();
    assert_eq!(opt_3_option_type, InternetProtocolVersion6OptionType::PadN);
    let Ok(opt_3_data_len) = opt_3.data_len();
    assert_eq!(opt_3_data_len, 1);
    let Ok(data) = opt_3.data();
    assert_eq!(data, &[0]);

    let bytes_2: [u8; 10] = [0x1, 0x7, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0xff];
    let Ok(opt_4) = InternetProtocolVersion6Option::new_unchecked(&bytes_2);
    let Ok(opt_4_option_type) = opt_4.option_type();
    assert_eq!(opt_4_option_type, InternetProtocolVersion6OptionType::PadN);
    let Ok(opt_4_data_len) = opt_4.data_len();
    assert_eq!(opt_4_data_len, 7);
    let Ok(opt_4_data) = opt_4.data();
    assert_eq!(opt_4_data, &[0, 0, 0, 0, 0, 0, 0]);

    let Ok(opt_5) =
      InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_ROUTER_ALERT_MLD);
    let Ok(opt_5_option_type) = opt_5.option_type();
    assert_eq!(
      opt_5_option_type,
      InternetProtocolVersion6OptionType::RouterAlert
    );
    let Ok(opt_5_data_len) = opt_5.data_len();
    assert_eq!(opt_5_data_len, 2);
    let Ok(opt_5_data) = opt_5.data();
    assert_eq!(opt_5_data, &[0, 0]);

    let bytes_3: [u8; 1] = [0xff];
    let Ok(opt_6) = InternetProtocolVersion6Option::new_unchecked(&bytes_3);
    let Ok(opt_6_option_type) = opt_6.option_type();
    assert_eq!(
      opt_6_option_type,
      InternetProtocolVersion6OptionType::Unknown(255)
    );

    assert_eq!(
      InternetProtocolVersion6Option::new_checked(&bytes_3),
      Err(Error)
    );
  }

  #[test]
  fn test_option_parse() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(opt) = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PAD1);
    let pad1 = InternetProtocolVersion6OptionRepresentation::parse(&opt)?;
    assert_eq!(pad1, InternetProtocolVersion6OptionRepresentation::Pad1);
    let Ok(buffer_len) = pad1.buffer_len();
    assert_eq!(buffer_len, 1);

    let Ok(opt_2) = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_PADN);
    let padn = InternetProtocolVersion6OptionRepresentation::parse(&opt_2)?;
    assert_eq!(padn, InternetProtocolVersion6OptionRepresentation::PadN(1));
    let Ok(padn_buffer_len) = padn.buffer_len();
    assert_eq!(padn_buffer_len, 3);

    for (bytes, expected) in [
      (
        &IPV6OPTION_BYTES_ROUTER_ALERT_MLD,
        InternetProtocolVersion6OptionRouterAlert::MulticastListenerDiscovery,
      ),
      (
        &IPV6OPTION_BYTES_ROUTER_ALERT_RSVP,
        InternetProtocolVersion6OptionRouterAlert::Rsvp,
      ),
      (
        &IPV6OPTION_BYTES_ROUTER_ALERT_ACTIVE_NETWORKS,
        InternetProtocolVersion6OptionRouterAlert::ActiveNetworks,
      ),
      (
        &IPV6OPTION_BYTES_ROUTER_ALERT_UNKNOWN,
        InternetProtocolVersion6OptionRouterAlert::Unknown(0xbeef),
      ),
    ] {
      let Ok(option) = InternetProtocolVersion6Option::new_unchecked(bytes);
      let alert = InternetProtocolVersion6OptionRepresentation::parse(&option)?;
      assert_eq!(
        alert,
        InternetProtocolVersion6OptionRepresentation::RouterAlert(expected)
      );
      assert_eq!(alert.buffer_len(), Ok(4));
    }

    let Ok(opt_7) =
      InternetProtocolVersion6Option::new_unchecked(&[0x05, 0x03, 0x00, 0x00, 0x00]);
    let alert_5 = InternetProtocolVersion6OptionRepresentation::parse(&opt_7);
    assert_eq!(alert_5, Err(Error));

    let data = [0u8; 3];
    let Ok(opt_8) = InternetProtocolVersion6Option::new_unchecked(&IPV6OPTION_BYTES_UNKNOWN);
    let unknown = InternetProtocolVersion6OptionRepresentation::parse(&opt_8)?;
    assert_eq!(
      unknown,
      InternetProtocolVersion6OptionRepresentation::Unknown {
        type_: InternetProtocolVersion6OptionType::Unknown(255),
        length: 3,
        data: &data
      }
    );
    Ok(())
  }

  #[test]
  fn test_option_emit() {
    let repr = InternetProtocolVersion6OptionRepresentation::Pad1;
    let mut bytes = [255u8; 1];
    let Ok(mut opt) = InternetProtocolVersion6Option::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut opt);
    let Ok(inner) = opt.into_inner();
    assert_eq!(inner, &IPV6OPTION_BYTES_PAD1);

    let repr_2 = InternetProtocolVersion6OptionRepresentation::PadN(1);
    let mut bytes_2 = [255u8; 3];
    let Ok(mut opt_2) = InternetProtocolVersion6Option::new_unchecked(&mut bytes_2);
    let Ok(()) = repr_2.emit(&mut opt_2);
    let Ok(opt_2_inner) = opt_2.into_inner();
    assert_eq!(opt_2_inner, &IPV6OPTION_BYTES_PADN);

    let repr_3 = InternetProtocolVersion6OptionRepresentation::RouterAlert(
      InternetProtocolVersion6OptionRouterAlert::MulticastListenerDiscovery,
    );
    let mut bytes_3 = [255u8; 4];
    let Ok(mut opt_3) = InternetProtocolVersion6Option::new_unchecked(&mut bytes_3);
    let Ok(()) = repr_3.emit(&mut opt_3);
    let Ok(opt_3_inner) = opt_3.into_inner();
    assert_eq!(opt_3_inner, &IPV6OPTION_BYTES_ROUTER_ALERT_MLD);

    let data = [0u8; 3];
    let repr_4 = InternetProtocolVersion6OptionRepresentation::Unknown {
      type_: InternetProtocolVersion6OptionType::Unknown(255),
      length: 3,
      data: &data,
    };
    let mut bytes_4 = [254u8; 5];
    let Ok(mut opt_4) = InternetProtocolVersion6Option::new_unchecked(&mut bytes_4);
    let Ok(()) = repr_4.emit(&mut opt_4);
    let Ok(opt_4_inner) = opt_4.into_inner();
    assert_eq!(opt_4_inner, &IPV6OPTION_BYTES_UNKNOWN);
  }

  #[test]
  fn test_failure_type() {
    let mut failure_type: InternetProtocolVersion6OptionFailureType =
      <crate::wire::version_6_option::InternetProtocolVersion6OptionFailureType as ::core::convert::From<
        crate::wire::version_6_option::InternetProtocolVersion6OptionType,
      >>::from(InternetProtocolVersion6OptionType::Pad1);
    assert_eq!(
      failure_type,
      InternetProtocolVersion6OptionFailureType::Skip
    );
    failure_type = <crate::wire::version_6_option::InternetProtocolVersion6OptionFailureType as ::core::convert::From<
      crate::wire::version_6_option::InternetProtocolVersion6OptionType,
    >>::from(InternetProtocolVersion6OptionType::PadN);
    assert_eq!(
      failure_type,
      InternetProtocolVersion6OptionFailureType::Skip
    );
    failure_type = <crate::wire::version_6_option::InternetProtocolVersion6OptionFailureType as ::core::convert::From<
      crate::wire::version_6_option::InternetProtocolVersion6OptionType,
    >>::from(InternetProtocolVersion6OptionType::RouterAlert);
    assert_eq!(
      failure_type,
      InternetProtocolVersion6OptionFailureType::Skip
    );
    failure_type = <crate::wire::version_6_option::InternetProtocolVersion6OptionFailureType as ::core::convert::From<
      crate::wire::version_6_option::InternetProtocolVersion6OptionType,
    >>::from(InternetProtocolVersion6OptionType::Unknown(0b01000001));
    assert_eq!(
      failure_type,
      InternetProtocolVersion6OptionFailureType::Discard
    );
    failure_type = <crate::wire::version_6_option::InternetProtocolVersion6OptionFailureType as ::core::convert::From<
      crate::wire::version_6_option::InternetProtocolVersion6OptionType,
    >>::from(InternetProtocolVersion6OptionType::Unknown(0b10100000));
    assert_eq!(
      failure_type,
      InternetProtocolVersion6OptionFailureType::DiscardSendAll
    );
    failure_type = <crate::wire::version_6_option::InternetProtocolVersion6OptionFailureType as ::core::convert::From<
      crate::wire::version_6_option::InternetProtocolVersion6OptionType,
    >>::from(InternetProtocolVersion6OptionType::Unknown(0b11000100));
    assert_eq!(
      failure_type,
      InternetProtocolVersion6OptionFailureType::DiscardSendUnicast
    );
  }

  #[test]
  fn test_options_iter() {
    let options = [
      0x00, 0x01, 0x01, 0x00, 0x01, 0x02, 0x00, 0x00, 0x01, 0x00, 0x00, 0x11, 0x00, 0x05, 0x02,
      0x00, 0x01, 0x01, 0x08, 0x00,
    ];

    let Ok(iterator) = InternetProtocolVersion6OptionsIterator::new(&options);

    let mut options_iter = iterator;
    assert_eq!(
      options_iter.next(),
      Some(Ok(InternetProtocolVersion6OptionRepresentation::Pad1))
    );

    for size in [1, 2, 0] {
      assert_eq!(
        options_iter.next(),
        Some(Ok(InternetProtocolVersion6OptionRepresentation::PadN(size)))
      );
    }

    assert_eq!(
      options_iter.next(),
      Some(Ok(InternetProtocolVersion6OptionRepresentation::Pad1))
    );
    assert!(matches!(
      options_iter.next(),
      Some(Ok(InternetProtocolVersion6OptionRepresentation::Unknown {
        type_: InternetProtocolVersion6OptionType::Unknown(0x11),
        length: 0,
        ..
      }))
    ));
    assert_eq!(
      options_iter.next(),
      Some(Ok(
        InternetProtocolVersion6OptionRepresentation::RouterAlert(
          InternetProtocolVersion6OptionRouterAlert::Rsvp
        )
      ))
    );
    assert_eq!(options_iter.next(), Some(Err(Error)));
    assert_eq!(options_iter.next(), None);
  }
}
