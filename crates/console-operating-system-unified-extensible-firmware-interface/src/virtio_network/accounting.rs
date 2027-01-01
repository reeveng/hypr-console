//! The trusted desktop selects the client at dispatch. One serial exchange
//! owns the entire interface, including DHCP, ARP and DNS. Keep four fixed
//! totals until logout. Never carry the session counters across accounts.
use console_core_never::Never;
use console_operating_system_consoleos::login::seat::{State, User};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Client {
  Files,
  Panel,
  Diagnostics,
  Reconnect,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Usage {
  pub(crate) delivered: u64,
  pub(crate) completed: u64,
  pub(crate) submitted: u64,
  pub(crate) payload: u64,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Total {
  #[default]
  Empty,
  Measured(Usage),
  Gap,
}

impl Usage {
  fn plus(self, next: Self) -> Option<Self> {
    Some(Self {
      delivered: self.delivered.checked_add(next.delivered)?,
      completed: self.completed.checked_add(next.completed)?,
      submitted: self.submitted.checked_add(next.submitted)?,
      payload: self.payload.checked_add(next.payload)?,
    })
  }
}

#[derive(Default)]
pub(crate) struct Accounting {
  files: Total,
  panel: Total,
  diagnostics: Total,
  reconnect: Total,
  wake: Wake,
}

#[derive(Default)]
enum Wake {
  #[default]
  Offline,
  Used,
  Suspended(User),
}

impl Accounting {
  pub(crate) fn record(&mut self, client: Client, sample: Option<Usage>) -> Result<(), Never> {
    let total = match client {
      Client::Files => &mut self.files,
      Client::Panel => &mut self.panel,
      Client::Diagnostics => &mut self.diagnostics,
      Client::Reconnect => &mut self.reconnect,
    };
    *total = match (*total, sample) {
      (Total::Empty, Some(value)) => Total::Measured(value),
      (Total::Measured(previous), Some(value)) => match previous.plus(value) {
        Some(sum) => Total::Measured(sum),
        None => Total::Gap,
      },
      (Total::Gap, _) | (_, None) => Total::Gap,
    };
    Ok(())
  }

  pub(crate) fn totals(&self) -> Result<[(Client, Total); 4], Never> {
    Ok([
      (Client::Files, self.files),
      (Client::Panel, self.panel),
      (Client::Diagnostics, self.diagnostics),
      (Client::Reconnect, self.reconnect),
    ])
  }

  pub(super) fn connected(&mut self) -> Result<(), Never> {
    self.wake = Wake::Used;
    Ok(())
  }

  pub(crate) fn suspend(&mut self, seat: State) -> Result<(), Never> {
    self.wake = match (&self.wake, seat) {
      (Wake::Used, State::Locked(user)) => Wake::Suspended(user),
      _ => Wake::Offline,
    };
    Ok(())
  }

  pub(crate) fn resume(&mut self, seat: State) -> Result<Option<()>, Never> {
    Ok(match (core::mem::take(&mut self.wake), seat) {
      (Wake::Suspended(owner), State::Active(user)) if owner == user => Some(()),
      _ => None,
    })
  }
}
