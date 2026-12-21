use crate::wire::internet_control_message_protocol_version_4;
use crate::wire::internet_control_message_protocol_version_6;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InternetControlMessageProtocolRepresentation<'a> {
  InternetProtocolVersion4(internet_control_message_protocol_version_4::InternetControlMessageProtocolVersion4Representation<'a>),
  InternetProtocolVersion6(internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6Representation<'a>),
}

impl<'a> From<internet_control_message_protocol_version_4::InternetControlMessageProtocolVersion4Representation<'a>>
  for InternetControlMessageProtocolRepresentation<'a>
{
  fn from(s: internet_control_message_protocol_version_4::InternetControlMessageProtocolVersion4Representation<'a>) -> Self {
    InternetControlMessageProtocolRepresentation::InternetProtocolVersion4(s)
  }
}

impl<'a> From<internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6Representation<'a>>
  for InternetControlMessageProtocolRepresentation<'a>
{
  fn from(s: internet_control_message_protocol_version_6::InternetControlMessageProtocolVersion6Representation<'a>) -> Self {
    InternetControlMessageProtocolRepresentation::InternetProtocolVersion6(s)
  }
}
