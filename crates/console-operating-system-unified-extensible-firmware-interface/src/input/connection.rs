//! A lost keyboard must retire its DMA ring before another poll. Send one
//! empty report through the ordinary edge queue to release held keys.
//! Reconnection never consumes the new device's first report.
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::input::BootReport;

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) enum Connection {
  #[default]
  Reading,
  Waiting,
}

pub(super) enum Sample {
  Report(Option<BootReport>),
  Disconnected,
}

pub(super) enum Event {
  Report(Option<BootReport>),
  Retired,
  Restored,
}

pub(super) trait Source {
  type Failure;

  fn sample(&mut self) -> Result<Sample, Self::Failure>;

  fn retire_ring(&mut self) -> Result<(), Self::Failure>;

  fn reconnect_port(&mut self) -> Result<Option<()>, Self::Failure>;
}

impl Connection {
  #[must_use = "provide the keyboard controller owning the report ring"]
  pub(super) fn poll<S: Source>(&mut self) -> impl Effect<Event, S::Failure, S> {
    move |device: &mut S| match self {
      Self::Reading => self.read(device),
      Self::Waiting => self.wait(device),
    }
  }

  fn read<S: Source>(&mut self, device: &mut S) -> Result<Event, S::Failure> {
    let sample = device.sample()?;

    match sample {
      Sample::Report(report) => Ok(Event::Report(report)),
      Sample::Disconnected => {
        device.retire_ring()?;
        *self = Self::Waiting;
        Ok(Event::Retired)
      }
    }
  }

  fn wait<S: Source>(&mut self, device: &mut S) -> Result<Event, S::Failure> {
    let connected = device.reconnect_port()?;

    let (state, event) = connected.map_or((Self::Waiting, Event::Report(None)), |()| {
      (Self::Reading, Event::Restored)
    });
    *self = state;
    Ok(event)
  }
}
