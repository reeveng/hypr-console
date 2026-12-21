use super::{
  Error, InternetProtocolVersion6Option, InternetProtocolVersion6OptionRepresentation,
  InternetProtocolVersion6OptionsIterator, Result,
};
use crate::capacity;
use crate::wire::version_6_option::InternetProtocolVersion6OptionRouterAlert;
use console_core_fixed_capacity_vectors::FixedVec;

pub struct InternetProtocolVersion6HopByHopHeader<T: AsRef<[u8]>> {
  buffer: T,
}

impl<T: AsRef<[u8]>> InternetProtocolVersion6HopByHopHeader<T> {
  pub const fn new_unchecked(buffer: T) -> core::result::Result<Self, console_core_never::Never> {
    Ok(InternetProtocolVersion6HopByHopHeader { buffer })
  }

  pub fn new_checked(buffer: T) -> Result<Self> {
    let Ok(header) = Self::new_unchecked(buffer);
    header.check_len()?;
    Ok(header)
  }

  pub fn check_len(&self) -> Result<()> {
    match crate::explicit_answers::Flag::from(self.buffer.as_ref().is_empty()) {
      crate::explicit_answers::Flag::Set => {
        return Err(Error);
      }
      crate::explicit_answers::Flag::Clear => {}
    }

    Ok(())
  }

  pub fn into_inner(self) -> core::result::Result<T, console_core_never::Never> {
    Ok(self.buffer)
  }
}

impl<'a, T: AsRef<[u8]> + ?Sized> InternetProtocolVersion6HopByHopHeader<&'a T> {
  pub fn options(&self) -> core::result::Result<&'a [u8], console_core_never::Never> {
    Ok(self.buffer.as_ref())
  }
}

impl<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized> InternetProtocolVersion6HopByHopHeader<&mut T> {
  pub fn options_mut(&mut self) -> core::result::Result<&mut [u8], console_core_never::Never> {
    Ok(self.buffer.as_mut())
  }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct InternetProtocolVersion6HopByHopRepresentation<'a> {
  pub options: FixedVec<
    InternetProtocolVersion6OptionRepresentation<'a>,
    { capacity::VERSION_6_HOP_BY_HOP_OPTION_CAPACITY },
  >,
}

impl<'a> InternetProtocolVersion6HopByHopRepresentation<'a> {
  pub fn parse<T>(
    header: &'a InternetProtocolVersion6HopByHopHeader<&'a T>,
  ) -> Result<InternetProtocolVersion6HopByHopRepresentation<'a>>
  where
    T: AsRef<[u8]> + ?Sized,
  {
    header.check_len()?;

    let mut options = FixedVec::new();

    let Ok(header_options) = header.options();
    let Ok(iter) = InternetProtocolVersion6OptionsIterator::new(header_options);

    for parsed in iter {
      let option = parsed?;

      {
        match options.try_push(option) {
          Err(e) => {
            net_trace!("error when parsing hop-by-hop options: {}", e);
            break;
          }
          Ok(_) => {}
        };
      }
    }

    Ok(Self { options })
  }

  pub fn buffer_len(&self) -> core::result::Result<u32, console_core_never::Never> {
    Ok(
      self
        .options
        .iter()
        .map(|o| match o.buffer_len() {
          Ok(buffer_len) => buffer_len,
        })
        .sum(),
    )
  }

  pub fn emit<T: AsRef<[u8]> + AsMut<[u8]> + ?Sized>(
    &self,
    header: &mut InternetProtocolVersion6HopByHopHeader<&mut T>,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(mut buffer) = header.options_mut();

      for opt in &self.options {
        let Ok(()) = opt.emit(
          &mut ({
            let Ok(explicit_value) = InternetProtocolVersion6Option::new_unchecked({
              let Ok(part) = crate::slice_storage::region_mut(buffer, ..({ opt.buffer_len()? }));
              part
            });
            explicit_value
          }),
        );
        let Ok(buffer_len) = opt.buffer_len();
        buffer = {
          let Ok(part) = crate::slice_storage::region_mut(buffer, buffer_len..);
          part
        };
      }
    };

    Ok(())
  }

  pub fn mldv2_router_alert() -> Result<Self> {
    let mut options = FixedVec::new();
    options
      .try_push(InternetProtocolVersion6OptionRepresentation::RouterAlert(
        InternetProtocolVersion6OptionRouterAlert::MulticastListenerDiscovery,
      ))
      .map_err(|_full| Error)?;

    Ok(Self { options })
  }

  pub fn push_padn_option(&mut self, n: u8) -> Result<()> {
    {
      self
        .options
        .try_push(InternetProtocolVersion6OptionRepresentation::PadN(n))
        .map_err(|_full| Error)?;
    };

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::wire::Error;

  static REPR_PACKET_PAD4: [u8; 6] = [0x1, 0x4, 0x0, 0x0, 0x0, 0x0];

  static REPR_PACKET_PAD12: [u8; 14] = [
    0x1, 0x0C, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0,
  ];

  #[test]
  fn test_check_len() {
    assert_eq!(
      Err(Error),
      {
        let Ok(explicit_value) = InternetProtocolVersion6HopByHopHeader::new_unchecked({
          let Ok(part) = crate::slice_storage::region(&REPR_PACKET_PAD4, ..0);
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
          InternetProtocolVersion6HopByHopHeader::new_unchecked(&REPR_PACKET_PAD4);
        explicit_value
      }
      .check_len()
    );

    assert_eq!(
      Ok(()),
      {
        let Ok(explicit_value) =
          InternetProtocolVersion6HopByHopHeader::new_unchecked(&REPR_PACKET_PAD12);
        explicit_value
      }
      .check_len()
    );
  }

  #[test]
  fn test_repr_parse_valid() -> ::core::result::Result<(), crate::wire::Error> {
    let Ok(header) = InternetProtocolVersion6HopByHopHeader::new_unchecked(&REPR_PACKET_PAD4);
    let repr = InternetProtocolVersion6HopByHopRepresentation::parse(&header)?;

    let mut options = FixedVec::new();
    assert!(matches!(
      options.try_push(InternetProtocolVersion6OptionRepresentation::PadN(4)),
      Ok(())
    ));
    assert_eq!(
      repr,
      InternetProtocolVersion6HopByHopRepresentation { options }
    );

    let Ok(header_2) = InternetProtocolVersion6HopByHopHeader::new_unchecked(&REPR_PACKET_PAD12);
    let repr_2 = InternetProtocolVersion6HopByHopRepresentation::parse(&header_2)?;

    let mut options_2 = FixedVec::new();
    assert!(matches!(
      options_2.try_push(InternetProtocolVersion6OptionRepresentation::PadN(12)),
      Ok(())
    ));
    assert_eq!(
      repr_2,
      InternetProtocolVersion6HopByHopRepresentation { options: options_2 }
    );
    Ok(())
  }

  #[test]
  fn test_repr_emit() {
    let mut options = FixedVec::new();
    assert!(matches!(
      options.try_push(InternetProtocolVersion6OptionRepresentation::PadN(4)),
      Ok(())
    ));
    let repr = InternetProtocolVersion6HopByHopRepresentation { options };

    let mut bytes = [0u8; 6];
    let Ok(mut header) = InternetProtocolVersion6HopByHopHeader::new_unchecked(&mut bytes);
    let Ok(()) = repr.emit(&mut header);

    let Ok(inner) = header.into_inner();
    assert_eq!(
      inner,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_PAD4)
    );

    let mut options_2 = FixedVec::new();
    assert!(matches!(
      options_2.try_push(InternetProtocolVersion6OptionRepresentation::PadN(12)),
      Ok(())
    ));
    let repr_2 = InternetProtocolVersion6HopByHopRepresentation { options: options_2 };

    let mut bytes_2 = [0u8; 14];
    let Ok(mut header_2) = InternetProtocolVersion6HopByHopHeader::new_unchecked(&mut bytes_2);
    let Ok(()) = repr_2.emit(&mut header_2);

    let Ok(header_2_inner) = header_2.into_inner();
    assert_eq!(
      header_2_inner,
      ::core::convert::AsRef::<[_]>::as_ref(&REPR_PACKET_PAD12)
    );
  }
}
