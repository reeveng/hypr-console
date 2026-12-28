//! The active screen belongs to the display service. A connected pair owns
//! the other screen. Never release the PCI slot until the internal screen
//! is active and the last external framebuffer reference has been dropped.

use console_core_state_machine::{Never, portable::Effect};

pub(super) trait Displays<Frame> {
  type Fault;

  fn exchange(&mut self, spare: &mut Frame) -> Result<(), Self::Fault>;

  fn requests(&mut self) -> Result<u32, Never>;

  fn eject(&mut self) -> Result<(), Never>;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Position {
  Internal,
  External,
}

pub(super) enum Connection<Frame> {
  Alone,
  Paired { spare: Frame, active: Position },
}

#[derive(Clone, Copy)]
pub(super) enum Request {
  Defer,
  Toggle,
  Home,
  Poll,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Change {
  Unchanged,
  Unavailable,
  Switched,
  Detached,
}

enum Action {
  Finish(Outcome),
  Exchange {
    destination: Position,
    success: Outcome,
  },
}

#[derive(Clone, Copy)]
enum Event {
  Toggle,
  Home,
  Eject,
}

#[doc = "Uses no services."]
#[doc = "Reject unknown services."]
fn decide(active: Position, event: Event) -> Result<Action, Never> {
  use Event::{Eject, Home, Toggle};
  use Position::{External, Internal};

  Ok(match (active, event) {
    (Internal, Home) => Action::Finish(Outcome::Keep(Change::Unchanged)),
    (Internal, Toggle) => Action::Exchange {
      destination: External,
      success: Outcome::Keep(Change::Switched),
    },
    (External, Home | Toggle) => Action::Exchange {
      destination: Internal,
      success: Outcome::Keep(Change::Switched),
    },
    (Internal, Eject) => Action::Finish(Outcome::Retire(Change::Unchanged)),
    (External, Eject) => Action::Exchange {
      destination: Internal,
      success: Outcome::Retire(Change::Detached),
    },
  })
}

impl Request {
  #[doc = "A workspace request already owns the display until its reply is handled."]
  pub(super) fn toggle(pending: Option<()>) -> Result<Self, Never> {
    Ok(pending.map_or(Self::Toggle, |()| Self::Defer))
  }

  fn sample<Frame>(self, provider: &mut impl Displays<Frame>) -> Result<Option<Event>, Never> {
    Ok(match self {
      Self::Defer => None,
      Self::Toggle => Some(Event::Toggle),
      Self::Home => Some(Event::Home),
      Self::Poll => {
        let Ok(requests) = provider.requests();
        (requests & 1 != 0).then_some(Event::Eject)
      }
    })
  }
}

impl<Frame> Connection<Frame> {
  #[must_use = "run the effect on the display provider to commit the change"]
  pub(super) fn handle<Provider: Displays<Frame>>(
    &mut self,
    request: Request,
  ) -> impl Effect<Change, Never, Provider> {
    move |provider: &mut Provider| {
      let Ok(change) = match self {
        Self::Alone => return request.alone(),
        Self::Paired { active, spare } => request.update(active, spare, provider),
      };

      match change {
        Outcome::Keep(result) => Ok(result),
        Outcome::Retire(result) => {
          *self = Self::Alone;
          let Ok(()) = provider.eject();
          Ok(result)
        }
      }
    }
  }
}

impl Request {
  fn alone(self) -> Result<Change, Never> {
    Ok(match self {
      Self::Toggle => Change::Unavailable,
      Self::Home | Self::Poll | Self::Defer => Change::Unchanged,
    })
  }

  fn update<Frame>(
    self,
    active: &mut Position,
    spare: &mut Frame,
    provider: &mut impl Displays<Frame>,
  ) -> Result<Outcome, Never> {
    let Ok(sample) = self.sample(provider);
    let event = match sample {
      Some(event) => event,
      None => return Ok(Outcome::Keep(Change::Unchanged)),
    };
    let Ok(action) = decide(*active, event);
    action.execute(active, spare, provider)
  }
}

enum Outcome {
  Keep(Change),
  Retire(Change),
}

impl Action {
  fn execute<Frame>(
    self,
    active: &mut Position,
    spare: &mut Frame,
    provider: &mut impl Displays<Frame>,
  ) -> Result<Outcome, Never> {
    let (next, outcome) = match self {
      Self::Finish(result) => return Ok(result),
      Self::Exchange {
        destination,
        success,
      } => (destination, success),
    };

    match provider.exchange(spare) {
      Ok(()) => {
        *active = next;
        Ok(outcome)
      }
      Err(_no_active_screen) => Ok(Outcome::Keep(Change::Unavailable)),
    }
  }
}

pub(super) struct Bars {
  pub(super) base: u64,
  pub(super) registers: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct InvalidMapping;

#[doc = "The fixture reserves an aligned 16 MiB framebuffer and a separate 4 KiB register page in the identity-mapped 32-bit PCI window."]
pub(super) fn validate(bars: Bars) -> Result<(), InvalidMapping> {
  let Bars { base, registers } = bars;
  let framebuffer = (base, base & 0x00ff_ffff);
  let page = (registers, registers & 4095);

  match (framebuffer, page, registers.abs_diff(base)) {
    ((0x8000_0000..=0xfe00_0000, 0), (0x8000_0000..=0xffff_f000, 0), 0x0100_0000..) => Ok(()),
    _ => Err(InvalidMapping),
  }
}
