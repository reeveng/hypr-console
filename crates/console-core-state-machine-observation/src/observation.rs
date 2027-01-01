//! Last successful reading and the status of the latest attempt.
//! The caller serializes reads or rejects superseded replies first.
use console_core_state_machine_contract::Never;

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub enum Observation<T, E> {
  #[default]
  Empty,
  Reading(Option<T>),
  Ready(T),
  Failed {
    previous: Option<T>,
    error: E,
  },
}

impl<T, E> Observation<T, E> {
  pub fn snapshot(&self) -> Result<Option<&T>, Never> {
    Ok(match self {
      Self::Empty => None,
      Self::Ready(value) => Some(value),
      Self::Reading(previous) | Self::Failed { previous, .. } => previous.as_ref(),
    })
  }

  fn take_snapshot(&mut self) -> Result<Option<T>, Never> {
    let snapshot = core::mem::take(self);
    Ok(match snapshot {
      Self::Empty => None,
      Self::Ready(value) => Some(value),
      Self::Reading(previous) | Self::Failed { previous, .. } => previous,
    })
  }

  pub fn begin(&mut self) -> Result<(), Never> {
    let Ok(previous) = self.take_snapshot();
    *self = Self::Reading(previous);
    Ok(())
  }

  pub fn resolve(&mut self, result: Result<T, E>) -> Result<(), Never> {
    *self = match result {
      Ok(value) => Self::Ready(value),
      Err(error) => {
        let Ok(previous) = self.take_snapshot();
        Self::Failed { previous, error }
      }
    };
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_empty_read_is_data_and_survives_repeated_failures() {
    let mut observation = Observation::default();
    let Ok(()) = observation.resolve(Err("offline"));
    assert_eq!(observation.snapshot(), Ok(None));
    let Ok(()) = observation.resolve(Ok(""));

    for error in ["timeout", "offline"] {
      let Ok(()) = observation.begin();
      assert_eq!(observation.snapshot(), Ok(Some(&"")));
      let Ok(()) = observation.resolve(Err(error));
      assert_eq!(
        observation,
        Observation::Failed {
          previous: Some(""),
          error
        }
      );
    }

    let Ok(()) = observation.resolve(Ok("changed"));
    assert_eq!(observation, Observation::Ready("changed"));
  }
}
