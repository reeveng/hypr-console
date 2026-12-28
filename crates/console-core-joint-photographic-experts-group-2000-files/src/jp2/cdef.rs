//! The channel definition box (cdef), defined in I.5.3.6.

use alloc::vec::Vec;
use console_core_arithmetic::WithinLimitsSubtract;

use crate::error::{FormatError, Result};
use crate::jp2::ImageBoxes;
use crate::reader::BitReader;

pub(crate) fn parse(boxes: &mut ImageBoxes, data: &[u8]) -> Result<()> {
  let Ok(mut reader) = BitReader::new(data);
  let checked_value = ({
    let Ok(value) = reader.read_u16();
    value
  })
  .ok_or(FormatError::InvalidBox)?;
  let Ok(count) = console_core_number_conversion::wrapped_index(checked_value);

  match count {
    0 => {
      return Err(<crate::error::DecodeError as ::core::convert::From<
        crate::error::FormatError,
      >>::from(FormatError::InvalidBox));
    }
    _ => {}
  }

  let mut definitions =
    Vec::with_capacity(count.min(data.len().within_limits_subtract(2).wrapping_div(6)));

  for _ in 0..count {
    let channel_index = ({
      let Ok(value) = reader.read_u16();
      value
    })
    .ok_or(FormatError::InvalidBox)?;
    parse_read_u(&mut reader, &mut definitions, channel_index)?;
  }

  definitions.sort_by_key(|definition| definition.channel_index);

  for (idx, def) in definitions.iter().enumerate() {
    let Ok(def_channel_index) = console_core_number_conversion::wrapped_index(def.channel_index);

    (!(def_channel_index != idx)).then_some(()).ok_or_else(|| {
      <crate::error::DecodeError as ::core::convert::From<crate::error::FormatError>>::from(
        FormatError::InvalidBox,
      )
    })?;
  }

  boxes.channel_definition = Some(ChannelDefinitionBox {
    channel_definitions: definitions,
  });

  Ok(())
}

fn parse_read_u(
  reader: &mut BitReader<'_>,
  definitions: &mut Vec<ChannelDefinition>,
  channel_index: u16,
) -> Result<()> {
  let channel_type = ({
    let Ok(value) = reader.read_u16();
    value
  })
  .ok_or(FormatError::InvalidBox)?;
  let association = ({
    let Ok(value) = reader.read_u16();
    value
  })
  .ok_or(FormatError::InvalidBox)?;

  definitions.push(ChannelDefinition {
    channel_index,
    channel_type: {
      ({
        let Ok(value) = ChannelType::from_raw(channel_type);
        value
      })
      .ok_or(FormatError::InvalidBox)?
    },
    _association: {
      ({
        let Ok(value) = ChannelAssociation::from_raw(association);
        value
      })
      .ok_or(FormatError::InvalidBox)?
    },
  });
  Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct ChannelDefinitionBox {
  pub(crate) channel_definitions: Vec<ChannelDefinition>,
}

#[derive(Debug, Clone)]
pub(crate) struct ChannelDefinition {
  pub(crate) channel_index: u16,
  pub(crate) channel_type: ChannelType,
  pub(crate) _association: ChannelAssociation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChannelType {
  Colour,
  Opacity,
}

impl ChannelType {
  fn from_raw(value: u16) -> core::result::Result<Option<Self>, console_core_never::Never> {
    Ok(match value {
      0 => Some(Self::Colour),
      1 => Some(Self::Opacity),

      _ => None,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChannelAssociation {
  WholeImage,
  Colour(u16),
}

impl ChannelAssociation {
  fn from_raw(value: u16) -> core::result::Result<Option<Self>, console_core_never::Never> {
    Ok(match value {
      0 => Some(Self::WholeImage),

      u16::MAX => None,
      v => Some(Self::Colour(v)),
    })
  }
}
