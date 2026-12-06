use crate::wire::internet_control_message_protocol_version_4;
use crate::wire::internet_control_message_protocol_version_6;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Representation<'a> {
  InternetProtocolVersion4(internet_control_message_protocol_version_4::Representation<'a>),
  InternetProtocolVersion6(internet_control_message_protocol_version_6::Representation<'a>),
}

impl<'a> From<internet_control_message_protocol_version_4::Representation<'a>>
  for Representation<'a>
{
  fn from(s: internet_control_message_protocol_version_4::Representation<'a>) -> Self {
    Representation::InternetProtocolVersion4(s)
  }
}

impl<'a> From<internet_control_message_protocol_version_6::Representation<'a>>
  for Representation<'a>
{
  fn from(s: internet_control_message_protocol_version_6::Representation<'a>) -> Self {
    Representation::InternetProtocolVersion6(s)
  }
}
