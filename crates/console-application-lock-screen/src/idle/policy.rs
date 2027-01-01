//! Seat, compositor and logind observations drive one idle policy.

use console_core_computer_concepts::Equality;
use std::collections::BTreeSet;

use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

use console_device_lock_configuration::LockScreen;
use console_device_lock_configuration::idle::{Action, Profile, Timer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
  On,
  Dim,
  Off,
}

pub type Session = console_compositor::native::Protection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sleep {
  Active,
  AwaitingLock,
  Preparing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inhibition {
  Clear,
  Acquired,
}

impl From<bool> for Inhibition {
  fn from(inhibited: bool) -> Self {
    match inhibited {
      true => Self::Acquired,
      false => Self::Clear,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inhibitor {
  Logind,
  ScreenSaver,
}

pub struct Input {
  pub power: Profile,
  pub lock_before_sleep: LockScreen,
  pub logind_idle: Inhibition,
}

pub enum Request {
  Idled(Timer),
  Activity,
  Power(Profile),
  Inhibit(Inhibitor, Inhibition),
  LockRequested,
  Session(Session),
  PreparingForSleep,
  ResumedFromSleep,
}

enum Event {
  ActivityEvent(ActivityEvent),
  SessionEvent(SessionEvent),
}

enum ActivityEvent {
  Idled(Timer),
  Activity,
  Power(Profile),
  Inhibit(Inhibitor, Inhibition),
}

enum SessionEvent {
  LockRequested,
  Session(Session),
  PreparingForSleep,
  ResumedFromSleep,
}

impl From<Request> for Event {
  fn from(message: Request) -> Self {
    match message {
      Request::Idled(timer) => Self::ActivityEvent(ActivityEvent::Idled(timer)),
      Request::Activity => Self::ActivityEvent(ActivityEvent::Activity),
      Request::Power(profile) => Self::ActivityEvent(ActivityEvent::Power(profile)),
      Request::Inhibit(source, state) => {
        Self::ActivityEvent(ActivityEvent::Inhibit(source, state))
      }
      Request::LockRequested => Self::SessionEvent(SessionEvent::LockRequested),
      Request::Session(status) => Self::SessionEvent(SessionEvent::Session(status)),
      Request::PreparingForSleep => Self::SessionEvent(SessionEvent::PreparingForSleep),
      Request::ResumedFromSleep => Self::SessionEvent(SessionEvent::ResumedFromSleep),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  Display(Display),
  StartLock,
  Suspend,
  HoldSleepDelay,
  ReleaseSleepDelay,
  ResetTimers,
  ReportSession(Session),
  ReportSleep(Sleep),
}

pub(super) enum Delivery {
  Scheduled(Scheduled),
  Timing(Timing),
  Report(Report),
}

pub(super) enum Scheduled {
  Display(Display),
  StartLock,
  Suspend,
}

pub(super) enum Timing {
  HoldSleepDelay,
  ReleaseSleepDelay,
  ResetTimers,
}

pub(super) enum Report {
  ReportSession(Session),
  ReportSleep(Sleep),
}

impl From<Effect> for Delivery {
  fn from(message: Effect) -> Self {
    match message {
      Effect::Display(display) => Self::Scheduled(Scheduled::Display(display)),
      Effect::StartLock => Self::Scheduled(Scheduled::StartLock),
      Effect::Suspend => Self::Scheduled(Scheduled::Suspend),
      Effect::HoldSleepDelay => Self::Timing(Timing::HoldSleepDelay),
      Effect::ReleaseSleepDelay => Self::Timing(Timing::ReleaseSleepDelay),
      Effect::ResetTimers => Self::Timing(Timing::ResetTimers),
      Effect::ReportSession(status) => Self::Report(Report::ReportSession(status)),
      Effect::ReportSleep(status) => Self::Report(Report::ReportSleep(status)),
    }
  }
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Display(_) | Self::StartLock | Self::Suspend => &[Service::Process],
      Self::HoldSleepDelay | Self::ReleaseSleepDelay => &[Service::Session],
      Self::ResetTimers => &[Service::Session],
      Self::ReportSession(_) | Self::ReportSleep(_) => &[Service::Session],
    })
  }
}

enum SuspendRequest {
  Ready,
  Sent,
}

pub struct State {
  power: Profile,
  lock_before_sleep: LockScreen,
  session: Session,
  display: Display,
  sleep: Sleep,
  logind_idle: Inhibition,
  screen_saver: Inhibition,
  due: BTreeSet<Timer>,
  suspend_request: SuspendRequest,
}

impl State {
  pub fn session(&self) -> Result<Session, Never> {
    Ok(self.session)
  }

  fn inhibited(&self) -> Result<Inhibition, Never> {
    Ok(match (self.logind_idle, self.screen_saver) {
      (Inhibition::Clear, Inhibition::Clear) => Inhibition::Clear,
      (Inhibition::Acquired, _) | (_, Inhibition::Acquired) => Inhibition::Acquired,
    })
  }

  fn display(
    &mut self,
    wanted: Display,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match Equality::from(self.display == wanted) {
      Equality::Unequal => {
        self.display = wanted;
        effects.offer(Effect::Display(wanted))
      }
      Equality::Equal => Ok(()),
    }
  }

  fn lock(&self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    match self.session {
      Session::Unlocked => effects.offer(Effect::StartLock),
      Session::Securing | Session::Locked => Ok(()),
    }
  }

  fn timing(&self, action: Action) -> Result<Timer, Never> {
    Ok(Timer {
      action,
      profile: self.power,
    })
  }

  fn display_due(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    let Ok(dim) = self.timing(Action::Dim);
    let Ok(blank) = self.timing(Action::Blank);
    let wanted = match (self.due.contains(&dim), self.due.contains(&blank)) {
      (_, true) => Display::Off,
      (true, false) => Display::Dim,
      (false, false) => Display::On,
    };
    self.display(wanted, effects)
  }

  fn lock_due(&self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    let Ok(timer) = self.timing(Action::Lock);

    match Equality::from(self.due.contains(&timer)) {
      Equality::Equal => self.lock(effects),
      Equality::Unequal => Ok(()),
    }
  }

  fn suspend_due(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    let Ok(timer) = self.timing(Action::Suspend);

    match (&self.suspend_request, self.due.contains(&timer)) {
      (SuspendRequest::Ready, true) => {
        self.suspend_request = SuspendRequest::Sent;
        effects.offer(Effect::Suspend)
      }
      (SuspendRequest::Ready, false) | (SuspendRequest::Sent, _) => Ok(()),
    }
  }

  fn timeout(
    &mut self,
    timer: Timer,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let Ok(inhibition) = self.inhibited();

    match (inhibition, self.sleep) {
      (Inhibition::Acquired, _) | (_, Sleep::AwaitingLock | Sleep::Preparing) => Ok(()),
      (Inhibition::Clear, Sleep::Active) => {
        let _inserted = self.due.insert(timer);

        self.timeout_for_active(timer, effects)
      }
    }
  }

  fn timeout_for_active(
    &mut self,
    timer: Timer,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match (timer.profile == self.power).then_some(timer.action) {
      Some(Action::Dim | Action::Blank) => self.display_due(effects),
      Some(Action::Lock) => self.lock_due(effects),
      Some(Action::Suspend) => self.suspend_due(effects),
      None => Ok(()),
    }
  }

  fn power(
    &mut self,
    profile: Profile,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let changed = self.power != profile;
    self.power = profile;
    let Ok(inhibition) = self.inhibited();

    match (changed, inhibition, self.sleep) {
      (true, Inhibition::Clear, Sleep::Active) => {
        let Ok(()) = self.display_due(effects);
        let Ok(()) = self.lock_due(effects);
        self.suspend_due(effects)
      }
      (false, _, _)
      | (_, Inhibition::Acquired, _)
      | (_, _, Sleep::AwaitingLock | Sleep::Preparing) => Ok(()),
    }
  }

  fn reset(&mut self) -> Result<(), Never> {
    self.due.clear();
    self.suspend_request = SuspendRequest::Ready;
    Ok(())
  }

  fn inhibit(
    &mut self,
    source: Inhibitor,
    now: Inhibition,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let Ok(before) = self.inhibited();

    match source {
      Inhibitor::Logind => self.logind_idle = now,
      Inhibitor::ScreenSaver => self.screen_saver = now,
    }

    let Ok(after) = self.inhibited();

    match (before, after) {
      (Inhibition::Clear, Inhibition::Acquired) => {
        let Ok(()) = self.reset();
        self.display(Display::On, effects)
      }
      (Inhibition::Acquired, Inhibition::Clear) => effects.offer(Effect::ResetTimers),
      (Inhibition::Clear, Inhibition::Clear) | (Inhibition::Acquired, Inhibition::Acquired) => {
        Ok(())
      }
    }
  }

  fn session_changed(
    &mut self,
    now: Session,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    let before = self.session;
    self.session = now;

    match (Equality::from(before == now), now) {
      (Equality::Unequal, Session::Unlocked | Session::Locked) => {
        let Ok(()) = effects.offer(Effect::ReportSession(now));
      }
      (Equality::Equal, _) | (Equality::Unequal, Session::Securing) => {}
    }

    match (self.sleep, before, now) {
      (Sleep::AwaitingLock, _, Session::Locked) => {
        self.sleep = Sleep::Preparing;
        effects.offer(Effect::ReleaseSleepDelay)
      }
      (Sleep::AwaitingLock, Session::Securing, Session::Unlocked) => self.lock(effects),
      (Sleep::Active | Sleep::Preparing, _, _)
      | (Sleep::AwaitingLock, Session::Unlocked | Session::Locked, Session::Unlocked)
      | (Sleep::AwaitingLock, _, Session::Securing) => Ok(()),
    }
  }

  fn preparing(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    match self.sleep {
      Sleep::Active => {
        let Ok(()) = effects.offer(Effect::ReportSleep(Sleep::Preparing));

        match (self.lock_before_sleep, self.session) {
          (LockScreen::On, Session::Unlocked | Session::Securing) => {
            self.sleep = Sleep::AwaitingLock;
            self.lock(effects)
          }
          (LockScreen::On, Session::Locked) => {
            self.sleep = Sleep::Preparing;
            effects.offer(Effect::ReleaseSleepDelay)
          }
          (LockScreen::Off, _) => {
            self.sleep = Sleep::Preparing;
            Ok(())
          }
        }
      }
      Sleep::AwaitingLock | Sleep::Preparing => Ok(()),
    }
  }

  fn resumed(&mut self, effects: &mut impl EffectCollector<Effect>) -> Result<(), Never> {
    self.sleep = Sleep::Active;
    self.display = Display::On;
    let Ok(()) = self.reset();
    let Ok(()) = effects.offer(Effect::ReportSleep(Sleep::Active));
    let Ok(()) = effects.offer(Effect::ResetTimers);
    let Ok(()) = effects.offer(Effect::Display(Display::On));

    match self.lock_before_sleep {
      LockScreen::On => effects.offer(Effect::HoldSleepDelay),
      LockScreen::Off => Ok(()),
    }
  }
}

impl State {
  fn activity(
    &mut self,
    event: ActivityEvent,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match event {
      ActivityEvent::Idled(timer) => self.timeout(timer, effects),
      ActivityEvent::Activity => {
        let Ok(()) = self.reset();
        self.display(Display::On, effects)
      }
      ActivityEvent::Power(profile) => self.power(profile, effects),
      ActivityEvent::Inhibit(source, now) => self.inhibit(source, now, effects),
    }
  }

  fn session_event(
    &mut self,
    event: SessionEvent,
    effects: &mut impl EffectCollector<Effect>,
  ) -> Result<(), Never> {
    match event {
      SessionEvent::LockRequested => self.lock(effects),
      SessionEvent::Session(now) => self.session_changed(now, effects),
      SessionEvent::PreparingForSleep => self.preparing(effects),
      SessionEvent::ResumedFromSleep => self.resumed(effects),
    }
  }
}

pub struct Idle;

#[doc = "Owner = Session idle policy"]
#[doc = "Lifetime = 1 session"]
#[doc = "Cost = 1 timer per profile and action and one outstanding suspend request"]
#[doc = "Failure = Keep the lock requirement in force until the session reports a lock."]
#[doc = "Recovery = Activity and resume clear due timers and rearm suspension."]
#[doc = "Late events = Ignore idle timeouts while inhibited or preparing for sleep and defer inactive profile timers."]
#[doc = "Authorize Initialize by session host -> HoldSleepDelay"]
#[doc = "Authorize Idled by idle or power monitor -> Display, StartLock, Suspend"]
#[doc = "Authorize Power by idle or power monitor -> Display, StartLock, Suspend"]
#[doc = "Authorize Activity by seat -> Display"]
#[doc = "Authorize Inhibit by inhibition monitor -> ResetTimers, Display"]
#[doc = "Authorize LockRequested by session manager -> StartLock"]
#[doc = "Authorize Session by lock monitor -> ReportSession, ReleaseSleepDelay, StartLock"]
#[doc = "Authorize PreparingForSleep by session manager -> ReportSleep, ReleaseSleepDelay, StartLock"]
#[doc = "Authorize ResumedFromSleep by session manager -> ReportSleep, ResetTimers, Display, HoldSleepDelay"]
impl MultiEffectMachine for Idle {
  type Input = Input;
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    input: &Input,
    _previous: Option<State>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    match input.lock_before_sleep {
      LockScreen::On => {
        let Ok(()) = effects.offer(Effect::HoldSleepDelay);
      }
      LockScreen::Off => {}
    }

    Ok(State {
      power: input.power,
      lock_before_sleep: input.lock_before_sleep,
      session: Session::Unlocked,
      display: Display::On,
      sleep: Sleep::Active,
      logind_idle: input.logind_idle,
      screen_saver: Inhibition::Clear,
      due: BTreeSet::new(),
      suspend_request: SuspendRequest::Ready,
    })
  }

  fn handle(
    mut state: State,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    let Ok(()) = match Event::from(request) {
      Event::ActivityEvent(event) => state.activity(event, effects),
      Event::SessionEvent(event) => state.session_event(event, effects),
    };

    Ok(state)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn effects(
    lock_before_sleep: LockScreen,
    requests: impl IntoIterator<Item = Request>,
  ) -> Result<Vec<Vec<Effect>>, Never> {
    let input = Input {
      power: Profile::PluggedIn,
      lock_before_sleep,
      logind_idle: Inhibition::Clear,
    };
    let Ok(initial) = Idle::initial_transition(&input, None);
    let mut state = initial.state;
    let mut seen = vec![initial.effects];

    for request in requests {
      let Ok(next) = Idle::transition(state, request);
      state = next.state;
      seen.push(next.effects);
    }

    Ok(seen)
  }

  #[test]
  fn a_blank_screen_wakes_once_even_when_dimming_is_disabled() {
    assert_eq!(
      effects(
        LockScreen::Off,
        [
          Request::Idled(Timer {
            action: Action::Blank,
            profile: Profile::PluggedIn
          }),
          Request::Idled(Timer {
            action: Action::Dim,
            profile: Profile::PluggedIn
          }),
          Request::Activity,
          Request::Activity,
        ],
      ),
      Ok(vec![
        vec![],
        vec![Effect::Display(Display::Off)],
        vec![],
        vec![Effect::Display(Display::On)],
        vec![],
      ]),
    );
  }

  #[test]
  fn suspend_waits_for_the_compositors_confirmation_and_rearms_on_resume() {
    assert_eq!(
      effects(
        LockScreen::On,
        [
          Request::PreparingForSleep,
          Request::Session(Session::Securing),
          Request::PreparingForSleep,
          Request::Session(Session::Locked),
          Request::ResumedFromSleep,
          Request::PreparingForSleep,
        ],
      ),
      Ok(vec![
        vec![Effect::HoldSleepDelay],
        vec![Effect::ReportSleep(Sleep::Preparing), Effect::StartLock],
        vec![],
        vec![],
        vec![
          Effect::ReportSession(Session::Locked),
          Effect::ReleaseSleepDelay
        ],
        vec![
          Effect::ReportSleep(Sleep::Active),
          Effect::ResetTimers,
          Effect::Display(Display::On),
          Effect::HoldSleepDelay
        ],
        vec![
          Effect::ReportSleep(Sleep::Preparing),
          Effect::ReleaseSleepDelay
        ],
      ]),
    );
  }

  #[test]
  fn an_in_progress_lock_is_not_requested_again_and_still_delays_sleep() {
    assert_eq!(
      effects(
        LockScreen::On,
        [
          Request::Session(Session::Securing),
          Request::PreparingForSleep,
          Request::Session(Session::Locked),
        ],
      ),
      Ok(vec![
        vec![Effect::HoldSleepDelay],
        vec![],
        vec![Effect::ReportSleep(Sleep::Preparing)],
        vec![
          Effect::ReportSession(Session::Locked),
          Effect::ReleaseSleepDelay
        ],
      ]),
    );
  }

  #[test]
  fn resume_restores_the_display_even_when_the_screen_was_on_and_unlocked() {
    assert_eq!(
      effects(
        LockScreen::Off,
        [Request::PreparingForSleep, Request::ResumedFromSleep],
      ),
      Ok(vec![
        vec![],
        vec![Effect::ReportSleep(Sleep::Preparing)],
        vec![
          Effect::ReportSleep(Sleep::Active),
          Effect::ResetTimers,
          Effect::Display(Display::On),
        ],
      ]),
    );
  }

  #[test]
  fn the_new_power_profile_uses_inactivity_already_elapsed() {
    assert_eq!(
      effects(
        LockScreen::Off,
        [
          Request::Idled(Timer {
            action: Action::Lock,
            profile: Profile::OnBattery
          }),
          Request::Power(Profile::OnBattery),
          Request::Activity,
          Request::Power(Profile::PluggedIn),
          Request::Power(Profile::OnBattery),
        ],
      ),
      Ok(vec![
        vec![],
        vec![],
        vec![Effect::StartLock],
        vec![],
        vec![],
        vec![]
      ]),
    );
  }

  #[test]
  fn switching_power_applies_elapsed_display_and_suspend_timers_once() {
    let battery = |action| Timer {
      action,
      profile: Profile::OnBattery,
    };
    let plugged = |action| Timer {
      action,
      profile: Profile::PluggedIn,
    };

    assert_eq!(
      effects(
        LockScreen::Off,
        [
          Request::Idled(battery(Action::Blank)),
          Request::Idled(plugged(Action::Dim)),
          Request::Power(Profile::OnBattery),
          Request::Power(Profile::PluggedIn),
          Request::Idled(battery(Action::Suspend)),
          Request::Power(Profile::OnBattery),
          Request::Idled(plugged(Action::Suspend)),
          Request::Power(Profile::PluggedIn),
          Request::Activity,
          Request::Idled(plugged(Action::Suspend)),
        ],
      ),
      Ok(vec![
        vec![],
        vec![],
        vec![Effect::Display(Display::Dim)],
        vec![Effect::Display(Display::Off)],
        vec![Effect::Display(Display::Dim)],
        vec![],
        vec![Effect::Display(Display::Off), Effect::Suspend],
        vec![],
        vec![Effect::Display(Display::Dim)],
        vec![Effect::Display(Display::On)],
        vec![Effect::Suspend],
      ]),
    );
  }

  #[test]
  fn idle_actions_stay_paused_until_both_inhibitors_are_released() {
    assert_eq!(
      effects(
        LockScreen::Off,
        [
          Request::Idled(Timer {
            action: Action::Dim,
            profile: Profile::PluggedIn
          }),
          Request::Inhibit(Inhibitor::Logind, Inhibition::Acquired),
          Request::Inhibit(Inhibitor::ScreenSaver, Inhibition::Acquired),
          Request::Idled(Timer {
            action: Action::Blank,
            profile: Profile::PluggedIn
          }),
          Request::Inhibit(Inhibitor::Logind, Inhibition::Clear),
          Request::Idled(Timer {
            action: Action::Suspend,
            profile: Profile::PluggedIn
          }),
          Request::LockRequested,
          Request::Inhibit(Inhibitor::ScreenSaver, Inhibition::Clear),
          Request::Idled(Timer {
            action: Action::Suspend,
            profile: Profile::PluggedIn
          }),
        ],
      ),
      Ok(vec![
        vec![],
        vec![Effect::Display(Display::Dim)],
        vec![Effect::Display(Display::On)],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![Effect::StartLock],
        vec![Effect::ResetTimers],
        vec![Effect::Suspend],
      ]),
    );
  }
}
