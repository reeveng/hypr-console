//! The native scheduler owns trap decoding and maps shared channel failures.

use super::Error;
pub(super) use console_operating_system_consoleos::interprocess_communication::storage::transport;
pub(super) use transport::{Channel, Delivery, Receive, ReplyTarget};

impl From<transport::Error> for Error {
  fn from(error: transport::Error) -> Self {
    match error {
      transport::Error::Handle(fault) => Self::Handle(fault),
      transport::Error::Transport => Self::Transport,
    }
  }
}
