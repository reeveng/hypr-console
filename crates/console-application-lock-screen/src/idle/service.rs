//! Drive idle policy using the events and effects supplied by the session host.

use std::fmt;

use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_core_state_machine::portable;
use console_core_state_machine::{MultiEffectMachine, Transition};

use super::policy::{
  Delivery, Display, Effect, Idle, Input, Report, Request, Scheduled, Session, Sleep, State,
  Timing,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
  Display(Display),
  StartLock,
  Suspend,
}

pub trait Host {
  type Error: fmt::Display;

  fn wait(&mut self) -> Result<(), Self::Error>;

  fn next_login(&mut self) -> Result<Option<Request>, Self::Error>;

  fn next_screen_saver(&mut self, session: Session) -> Result<Option<Request>, Self::Error>;

  fn next_power(&mut self) -> Result<Option<Request>, Self::Error>;

  fn seat_requests(&mut self) -> Result<Vec<Request>, Never>;

  fn schedule(&mut self, work: Work) -> Result<(), Self::Error>;

  fn hold_sleep_delay(&mut self) -> Result<(), Self::Error>;

  fn release_sleep_delay(&mut self) -> Result<(), Never>;

  fn reset_timers(&mut self) -> Result<(), Self::Error>;

  fn report_login(&mut self, session: Session) -> Result<(), Self::Error>;

  fn report_screen_saver(&mut self, session: Session) -> Result<(), Self::Error>;

  fn ready(&mut self) -> Result<(), Self::Error>;
}

#[derive(Debug)]
pub enum ServiceError<HostFault> {
  Host(HostFault),
  Iteration(Endless),
}

impl<HostFault: fmt::Display> fmt::Display for ServiceError<HostFault> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Host(fault) => write!(formatter, "{fault}"),
      Self::Iteration(fault) => write!(formatter, "{fault}"),
    }
  }
}

impl<HostFault: fmt::Debug + fmt::Display> std::error::Error for ServiceError<HostFault> {}

#[must_use = "this effect does nothing until it is run"]
pub fn serve<Dependency: Host>(
  input: Input,
) -> impl portable::Effect<(), ServiceError<Dependency::Error>, Dependency> {
  move |host: &mut Dependency| {
    let Ok(initial) = Idle::initial_transition(&input, None);

    run(initial, host)
  }
}

fn run<Dependency: Host>(
  initial: Transition<State, Effect>,
  host: &mut Dependency,
) -> Result<(), ServiceError<Dependency::Error>> {
  let initialized = perform(initial, host).map_err(ServiceError::Host)?;
  let state = seat_events(initialized, host).map_err(ServiceError::Host)?;
  let Ok(session) = state.session();

  match session {
    Session::Securing | Session::Locked => {}
    Session::Unlocked => host.report_login(session).map_err(ServiceError::Host)?,
  }

  run_iterate(host, state)
}

fn run_iterate<Dependency: Host>(
  host: &mut Dependency,
  state: State,
) -> Result<(), ServiceError<Dependency::Error>> {
  host.ready().map_err(ServiceError::Host)?;

  iterate((host, state), |(services, current)| {
    Ok(match next(current, services) {
      Ok(advanced) => Step::Again((services, advanced)),
      Err(fault) => Step::Halt(Err(ServiceError::Host(fault))),
    })
  })
  .map_err(ServiceError::Iteration)?
}

fn next<Dependency: Host>(
  state: State,
  host: &mut Dependency,
) -> Result<State, Dependency::Error> {
  let after_login = next_after_login(state, host)?;
  let Ok(session) = after_login.session();
  let inhibition = host.next_screen_saver(session)?;
  let after_inhibitors = observed(after_login, inhibition, host)?;
  let power = host.next_power()?;
  let after_power = observed(after_inhibitors, power, host)?;

  seat_events(after_power, host)
}

fn next_after_login<Dependency: Host>(
  state: State,
  host: &mut Dependency,
) -> Result<State, Dependency::Error> {
  host.wait()?;
  let login = host.next_login()?;
  observed(state, login, host)
}

fn seat_events<Dependency: Host>(
  mut state: State,
  host: &mut Dependency,
) -> Result<State, Dependency::Error> {
  let Ok(requests) = host.seat_requests();

  for request in requests {
    let next = observed(state, Some(request), host)?;
    state = next;
  }

  Ok(state)
}

fn observed<Dependency: Host>(
  state: State,
  request: Option<Request>,
  host: &mut Dependency,
) -> Result<State, Dependency::Error> {
  match request {
    Some(event) => {
      let Ok(turn) = Idle::transition(state, event);

      perform(turn, host)
    }
    None => Ok(state),
  }
}

fn perform<Dependency: Host>(
  turn: Transition<State, Effect>,
  host: &mut Dependency,
) -> Result<State, Dependency::Error> {
  for effect in turn.effects {
    deliver(Delivery::from(effect), host)?;
  }

  Ok(turn.state)
}

fn deliver<H: Host>(delivery: Delivery, host: &mut H) -> Result<(), H::Error> {
  match delivery {
    Delivery::Scheduled(job) => {
      let Ok(work) = scheduled(job);
      host.schedule(work)
    }
    Delivery::Timing(action) => timing(action, host),
    Delivery::Report(event) => report(event, host),
  }
}

fn scheduled(job: Scheduled) -> Result<Work, Never> {
  Ok(match job {
    Scheduled::Display(display) => Work::Display(display),
    Scheduled::StartLock => Work::StartLock,
    Scheduled::Suspend => Work::Suspend,
  })
}

fn timing<H: Host>(action: Timing, host: &mut H) -> Result<(), H::Error> {
  match action {
    Timing::HoldSleepDelay => match host.hold_sleep_delay() {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("Could not delay suspend until the session locks: {fault}")
      }
    },
    Timing::ReleaseSleepDelay => {
      let Ok(()) = host.release_sleep_delay();
    }
    Timing::ResetTimers => return host.reset_timers(),
  }

  Ok(())
}

fn report<H: Host>(event: Report, host: &mut H) -> Result<(), H::Error> {
  match event {
    Report::ReportSession(session) => return report_session(session, host),
    Report::ReportSleep(Sleep::Preparing | Sleep::AwaitingLock) => {
      console_core_logging::info!("System preparing to sleep");
    }
    Report::ReportSleep(Sleep::Active) => {
      console_core_logging::info!("System resumed from sleep")
    }
  }

  Ok(())
}

fn report_session<H: Host>(session: Session, host: &mut H) -> Result<(), H::Error> {
  match session {
    Session::Locked => console_core_logging::info!("Session locked"),
    Session::Unlocked => console_core_logging::info!("Session unlocked"),
    Session::Securing => return Ok(()),
  }

  host.report_login(session)?;
  host.report_screen_saver(session)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_lock_configuration::LockScreen;
  use console_device_lock_configuration::idle::Profile;
  use crate::idle::policy::Inhibition;
  use console_core_state_machine::portable::Effect;
  use std::collections::VecDeque;
  use std::io;

  #[derive(Debug, PartialEq, Eq)]
  enum Observed {
    HoldDelay,
    ReleaseDelay,
    ResetTimers,
    ReportLogin(Session),
    ReportScreenSaver(Session),
    Ready,
    ScreenSaverRead(Session),
    Scheduled(Work),
  }

  struct ScriptedHost {
    login: VecDeque<Request>,
    seat: VecDeque<Vec<Request>>,
    observed: Vec<Observed>,
  }

  impl Host for ScriptedHost {
    type Error = io::Error;

    fn wait(&mut self) -> io::Result<()> {
      match self.login.front() {
        Some(_request) => Ok(()),
        None => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
      }
    }

    fn next_login(&mut self) -> io::Result<Option<Request>> {
      Ok(self.login.pop_front())
    }

    fn next_screen_saver(&mut self, session: Session) -> io::Result<Option<Request>> {
      self.observed.push(Observed::ScreenSaverRead(session));

      Ok(None)
    }

    fn next_power(&mut self) -> io::Result<Option<Request>> {
      Ok(None)
    }

    fn seat_requests(&mut self) -> Result<Vec<Request>, Never> {
      Ok(match self.seat.pop_front() {
        Some(requests) => requests,
        None => Vec::new(),
      })
    }

    fn schedule(&mut self, work: Work) -> io::Result<()> {
      self.observed.push(Observed::Scheduled(work));

      Ok(())
    }

    fn hold_sleep_delay(&mut self) -> io::Result<()> {
      self.observed.push(Observed::HoldDelay);

      Ok(())
    }

    fn release_sleep_delay(&mut self) -> Result<(), Never> {
      self.observed.push(Observed::ReleaseDelay);

      Ok(())
    }

    fn reset_timers(&mut self) -> io::Result<()> {
      self.observed.push(Observed::ResetTimers);

      Ok(())
    }

    fn report_login(&mut self, session: Session) -> io::Result<()> {
      self.observed.push(Observed::ReportLogin(session));

      Ok(())
    }

    fn report_screen_saver(&mut self, session: Session) -> io::Result<()> {
      self.observed.push(Observed::ReportScreenSaver(session));

      Ok(())
    }

    fn ready(&mut self) -> io::Result<()> {
      self.observed.push(Observed::Ready);

      Ok(())
    }
  }

  #[test]
  fn serve_holds_sleep_until_the_seat_confirms_the_lock_and_rearms_after_resume() {
    let input = Input {
      power: Profile::PluggedIn,
      lock_before_sleep: LockScreen::On,
      logind_idle: Inhibition::Clear,
    };
    let mut host = ScriptedHost {
      login: VecDeque::from([Request::PreparingForSleep, Request::ResumedFromSleep]),
      seat: VecDeque::from([Vec::new(), vec![Request::Session(Session::Locked)]]),
      observed: Vec::new(),
    };

    let done = serve(input).run(&mut host);

    assert!(
      matches!(done, Err(ServiceError::Host(fault)) if fault.kind() == io::ErrorKind::BrokenPipe)
    );
    assert_eq!(
      host.observed,
      [
        Observed::HoldDelay,
        Observed::ReportLogin(Session::Unlocked),
        Observed::Ready,
        Observed::Scheduled(Work::StartLock),
        Observed::ScreenSaverRead(Session::Unlocked),
        Observed::ReportLogin(Session::Locked),
        Observed::ReportScreenSaver(Session::Locked),
        Observed::ReleaseDelay,
        Observed::ResetTimers,
        Observed::Scheduled(Work::Display(Display::On)),
        Observed::HoldDelay,
        Observed::ScreenSaverRead(Session::Locked),
      ]
    );
  }
}
