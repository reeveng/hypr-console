//! A device can be open or awaiting reconnection. Only a source that expects
//! one device can identify a returning device after its last path closes.

use std::collections::{BTreeMap, BTreeSet};

use console_core_never::Never;
use console_core_state_machine::{SingleEffectMachine, SingleTransition};
use console_core_time::Duration;

use super::{Effect, From, READ, Seconds, Wants};
use crate::effect::Reconnected;

#[derive(Debug)]
enum Connection {
  Open(BTreeSet<String>),
  Disconnected(Seconds),
}

#[derive(Debug, Default)]
pub(super) struct Connections(BTreeMap<From, Connection>);

pub(super) enum Change {
  Opened {
    which: From,
    path: String,
    now: Seconds,
  },
  Closed {
    which: From,
    path: String,
    now: Seconds,
  },
}

#[doc = "Owner = the connection tracker owns open paths per device"]
#[doc = "Lifetime = 1 turn per device notification"]
#[doc = "Cost = 1 reconnect notice per opening"]
#[doc = "Failure = skip notices for invalid elapsed times"]
#[doc = "Recovery = record a new path on reconnect"]
#[doc = "Late events = close only the identified device path"]
#[doc = "Authorize Initialize by input driver -> none"]
#[doc = "Authorize Closed by device monitor -> none"]
#[doc = "Authorize Opened by device monitor -> Input"]
#[doc = "Forbid Dispatch, Frame, Run, Tell"]
impl SingleEffectMachine for Connections {
  type Input = ();
  type State = Self;
  type Request = Change;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<Self>) -> Result<SingleTransition<Self, Effect>, Never> {
    Ok(SingleTransition {
      state: Self::default(),
      effect: None,
    })
  }

  fn handle(mut state: Self, change: Change) -> Result<SingleTransition<Self, Effect>, Never> {
    let Ok(effect) = match change {
      Change::Opened { which, path, now } => state.opened(which, path, now),
      Change::Closed { which, path, now } => {
        let Ok(()) = state.closed(which, &path, now);
        Ok(None)
      }
    };

    Ok(SingleTransition { state, effect })
  }
}

impl Connections {
  pub(super) fn apply(&mut self, change: Change) -> Result<Option<Effect>, Never> {
    Self::apply_to(self, change)
  }

  fn opened(&mut self, which: From, path: String, now: Seconds) -> Result<Option<Effect>, Never> {
    let connection = self
      .0
      .entry(which)
      .or_insert_with(|| Connection::Open(BTreeSet::new()));

    match connection {
      Connection::Open(paths) => {
        paths.insert(path);
        Ok(None)
      }
      Connection::Disconnected(lost) => {
        let elapsed = now.0 - lost.0;
        *connection = Connection::Open(BTreeSet::from([path]));

        Ok(match Duration::try_from_secs_f64(elapsed) {
          Ok(gone) => Some(Effect::Input(crate::effect::InputNotice::Reconnected(
            Reconnected {
              device: which,
              gone,
            },
          ))),
          Err(_invalid_interval) => None,
        })
      }
    }
  }

  fn closed(&mut self, which: From, path: &str, now: Seconds) -> Result<(), Never> {
    match self.0.get_mut(&which) {
      Some(Connection::Open(paths)) => {
        paths.remove(path);

        match paths.first() {
          Some(_) => return Ok(()),
          None => {}
        }
      }
      Some(Connection::Disconnected(_)) | None => return Ok(()),
    }

    let Ok(wants) = Wants::for_device(which);

    match wants {
      Wants::One => {
        self.0.insert(which, Connection::Disconnected(now));
      }
      Wants::Every => {
        self.0.remove(&which);
      }
    }

    Ok(())
  }

  pub(super) fn paths(&self, which: From) -> Result<Option<&BTreeSet<String>>, Never> {
    Ok(match self.0.get(&which) {
      Some(Connection::Open(paths)) => Some(paths),
      Some(Connection::Disconnected(_)) | None => None,
    })
  }

  pub(super) fn missing(&self) -> Result<impl Iterator<Item = From> + '_, Never> {
    Ok(READ.into_iter().flat_map(|which| match self.0.get(&which) {
      Some(Connection::Open(_)) => None,
      Some(Connection::Disconnected(_)) | None => Some(which),
    }))
  }

  pub(super) fn open(&self) -> Result<Vec<(From, String)>, Never> {
    let mut open = Vec::new();

    for (&which, connection) in &self.0 {
      match connection {
        Connection::Open(paths) => open.extend(paths.iter().map(|path| (which, path.clone()))),
        Connection::Disconnected(_) => {}
      }
    }

    Ok(open)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn repeated_disconnects_preserve_the_first_loss_and_report_it_once() {
    let Ok(initial) = Connections::initialize(&(), None);
    let mut devices = initial.state;
    let which = From::Pad;
    let connect = |now| Change::Opened {
      which,
      path: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from(
        "pad",
      ),
      now: Seconds(now),
    };
    let disconnect = |now| Change::Closed {
      which,
      path: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from(
        "pad",
      ),
      now: Seconds(now),
    };

    assert_eq!(devices.apply(connect(1.0)), Ok(None));
    assert_eq!(devices.apply(disconnect(2.0)), Ok(None));
    assert_eq!(devices.apply(disconnect(3.0)), Ok(None));
    assert_eq!(
      devices.apply(connect(5.0)),
      Ok(Some(Effect::Input(
        crate::effect::InputNotice::Reconnected(Reconnected {
          device: which,
          gone: Duration::from_secs(3),
        })
      )))
    );
    assert_eq!(devices.apply(connect(6.0)), Ok(None));
  }

  #[test]
  fn keyboards_disappear_independently_and_do_not_report_reconnections() {
    let mut devices = Connections::default();
    let which = From::Typing;
    let now = Seconds(1.0);

    for path in ["a", "b"] {
      assert_eq!(
        devices.apply(Change::Opened {
          which,
          path: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from(
            path
          ),
          now
        }),
        Ok(None)
      );
    }

    let Ok(_) = devices.apply(Change::Closed {
      which,
      path: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from("a"),
      now,
    });
    assert_eq!(
      devices.open(),
      Ok(vec![(
        which,
        <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from("b")
      )])
    );
    let Ok(_) = devices.apply(Change::Closed {
      which,
      path: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from("b"),
      now,
    });
    assert_eq!(devices.paths(which), Ok(None));
    assert_eq!(
      devices.apply(Change::Opened {
        which,
        path: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from(
          "c"
        ),
        now
      }),
      Ok(None)
    );
  }
}
