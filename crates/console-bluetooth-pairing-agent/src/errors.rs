//! What is said when something asked of Bluetooth did not happen.
//!
//! A pairing that did not work used to be reported as the last line
//! bluetoothctl printed, which was whatever it happened to end on -- on the
//! device, the last line of its own help, because the command it had been
//! handed began with its own name a second time. What bluez says has a kind,
//! and every kind somebody can do something about is said here as what they
//! can do; the rest carries bluez's own sentence rather than one written over
//! it.
//!
//! Each thing the tab asks has its own way of having gone wrong, because they
//! are different news. "Couldn't connect to the Pad" is a device that is not
//! here; "the Pad paired, and did not connect" is one that is half here, and a
//! press on its row is what finishes it. A device is named by its name and
//! never by its address, which is what the press carries and the one thing on
//! a card that nobody holding a pair of headphones can match to anything.

use std::fmt;

use console_bluetooth_client::adapter::Power;
use console_core_never::Never;

console_core_failures::failure! {
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Reason {
    OutOfRange => "Make sure it is turned on, in pairing mode and nearby.",
    TimedOut => "It stopped answering before pairing finished.",
    RadioOff => "Bluetooth is turned off.",
    NoRadio => "This machine has no Bluetooth radio that bluez can see.",
    NotAccepted => "It did not accept the pairing. If a code was shown, type it exactly.",
    Declined => "It turned the pairing down.",
    InProgress => "It is already pairing.",
    NeedsPin => "It asks for a PIN. Pair it again and type the one from its box or manual.",
    Message(said: String) => "{said}",
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
  Unreachable(String),
  Power { power: Power, reason: Reason },
  Search { reason: Reason },
  Pair { name: String, reason: Reason },
  Trust { name: String, reason: Reason },
  PairedNotConnected { name: String, reason: Reason },
  Connect { name: String, reason: Reason },
  Disconnect { name: String, reason: Reason },
  Forget { name: String, reason: Reason },
}

pub(crate) enum Failure<'a> {
  ServiceFailure(ServiceFailure<'a>),
  PairingFailure(PairingFailure<'a>),
  DeviceFailure(DeviceFailure<'a>),
}

pub(crate) enum ServiceFailure<'a> {
  Unreachable(&'a String),
  Power {
    power: &'a Power,
    reason: &'a Reason,
  },
  Search {
    reason: &'a Reason,
  },
}

pub(crate) enum PairingFailure<'a> {
  Pair {
    name: &'a String,
    reason: &'a Reason,
  },
  Trust {
    name: &'a String,
    reason: &'a Reason,
  },
  PairedNotConnected {
    name: &'a String,
    reason: &'a Reason,
  },
}

pub(crate) enum DeviceFailure<'a> {
  Connect {
    name: &'a String,
    reason: &'a Reason,
  },
  Disconnect {
    name: &'a String,
    reason: &'a Reason,
  },
  Forget {
    name: &'a String,
    reason: &'a Reason,
  },
}

impl<'a> From<&'a Error> for Failure<'a> {
  fn from(message: &'a Error) -> Self {
    match message {
      Error::Unreachable(why) => Self::ServiceFailure(ServiceFailure::Unreachable(why)),
      Error::Power { power, reason } => {
        Self::ServiceFailure(ServiceFailure::Power { power, reason })
      }
      Error::Search { reason } => Self::ServiceFailure(ServiceFailure::Search { reason }),
      Error::Pair { name, reason } => Self::PairingFailure(PairingFailure::Pair { name, reason }),
      Error::Trust { name, reason } => {
        Self::PairingFailure(PairingFailure::Trust { name, reason })
      }
      Error::PairedNotConnected { name, reason } => {
        Self::PairingFailure(PairingFailure::PairedNotConnected { name, reason })
      }
      Error::Connect { name, reason } => {
        Self::DeviceFailure(DeviceFailure::Connect { name, reason })
      }
      Error::Disconnect { name, reason } => {
        Self::DeviceFailure(DeviceFailure::Disconnect { name, reason })
      }
      Error::Forget { name, reason } => {
        Self::DeviceFailure(DeviceFailure::Forget { name, reason })
      }
    }
  }
}

fn turned(power: Power) -> Result<&'static str, Never> {
  Ok(match power {
    Power::On => "on",
    Power::Off => "off",
  })
}

impl fmt::Display for Error {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match Failure::from(self) {
      Failure::ServiceFailure(fault) => fault.fmt(to),
      Failure::PairingFailure(fault) => fault.fmt(to),
      Failure::DeviceFailure(fault) => fault.fmt(to),
    }
  }
}

impl fmt::Display for ServiceFailure<'_> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Unreachable(why) => write!(to, "bluez could not be asked: {why}"),
      Self::Power { power, reason } => {
        let Ok(way) = turned(**power);

        write!(to, "Bluetooth would not turn {way}: {reason}")
      }
      Self::Search { reason } => write!(to, "Bluetooth would not search: {reason}"),
    }
  }
}

impl fmt::Display for PairingFailure<'_> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Pair { name, reason } => write!(to, "{name} would not pair: {reason}"),
      Self::Trust { name, reason } => {
        write!(to, "{name} paired and would not be trusted: {reason}")
      }
      Self::PairedNotConnected { name, reason } => {
        write!(to, "{name} paired and would not connect: {reason}")
      }
    }
  }
}

impl fmt::Display for DeviceFailure<'_> {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Connect { name, reason } => write!(to, "{name} would not connect: {reason}"),
      Self::Disconnect { name, reason } => write!(to, "{name} would not disconnect: {reason}"),
      Self::Forget { name, reason } => write!(to, "{name} could not be forgotten: {reason}"),
    }
  }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn what_bluez_said_in_its_own_words_is_carried_through_unchanged() {
    let error = Error::PairedNotConnected {
      name: "Pad".to_string(),
      reason: Reason::Message("br-connection-profile-unavailable".to_string()),
    };

    assert_eq!(
      error.to_string(),
      "Pad paired and would not connect: br-connection-profile-unavailable"
    );
  }

  #[test]
  fn the_radio_says_which_way_it_would_not_turn() {
    let error = Error::Power {
      power: Power::On,
      reason: Reason::Message("Blocked through rfkill".to_string()),
    };

    assert_eq!(
      error.to_string(),
      "Bluetooth would not turn on: Blocked through rfkill"
    );
  }
}
