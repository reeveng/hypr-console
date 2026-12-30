//! The calibration window owns every input until dismissal. Muting selects
//! a silent DMA loop, so only pausing releases the idle sleep inhibitor.
//! Covering the session stops playback without redrawing the workspace.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
  Full,
  Quiet,
  Muted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Playback {
  Closed,
  Paused,
  Playing(Level),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Request {
  Open,
  Close,
  Tick,
  Escape,
  Press(u16),
  Other,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Route {
  Forward,
  Consumed,
  Restore,
  Suspend,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
  Route(Route),
  Status(Status),
  Play(Level),
  Extend,
  Stop(AfterStop),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AfterStop {
  Pause,
  Close(Route),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Status {
  Paused,
  Deferred,
}

impl EffectDependencies for Status {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Paused => &[Service::Display, Service::Console],
      Self::Deferred => &[Service::Console],
    })
  }
}

impl EffectDependencies for Command {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Route(_) => &[],
      Self::Stop(AfterStop::Close(_)) | Self::Extend => &[Service::Audio],
      Self::Status(status) => return status.services(),
      Self::Play(_) => &[Service::Audio, Service::Console],
      Self::Stop(AfterStop::Pause) => &[Service::Audio, Service::Display, Service::Console],
    })
  }
}

type Turn = SingleTransition<Playback, Command>;

#[doc = "Reject unknown services."]
#[doc = "Authorize Initialize by session owner -> none"]
#[doc = "Authorize Open by launcher -> Stop, Status"]
#[doc = "Authorize Close by session owner -> Stop, Route"]
#[doc = "Authorize Tick by idle dispatcher -> Extend"]
#[doc = "Authorize Escape by focused input -> Route, Stop"]
#[doc = "Authorize Press by focused input -> Play, Stop, Route, Status"]
#[doc = "Authorize Other by input router -> Route"]
#[doc = "Owner = The session owns one playback device and its fixed stereo buffers."]
#[doc = "Lifetime = 1 input turn per command, repeated only on a fresh tick or key."]
#[doc = "Cost = 1 synchronous command on the owned codec per turn."]
#[doc = "Failure = A missing device prevents opening the calibration window."]
#[doc = "Recovery = Stop resets the channel before changing the list or leaving playback."]
#[doc = "Late events = Ticks after close or pause produce no DMA extension."]
impl SingleEffectMachine for Playback {
  type Input = ();
  type State = Self;
  type Effect = Command;
  type Request = Request;

  fn initialize((): &(), previous: Option<Self>) -> Result<Turn, Never> {
    let state = match previous {
      None => Self::Closed,
      Some(saved) => saved,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<Turn, Never> {
    use Request::{Close, Escape, Open, Other, Press, Tick};

    match request {
      Open => state.pause(),
      Close => state.dismiss(Route::Consumed),
      Tick => state.tick(),
      Escape | Press(_) | Other => state.input(request),
    }
  }
}

impl Playback {
  fn tick(self) -> Result<Turn, Never> {
    let effect = match self {
      Self::Playing(_) => Some(Command::Extend),
      Self::Closed | Self::Paused => None,
    };
    Ok(SingleTransition {
      state: self,
      effect,
    })
  }

  fn pause(self) -> Result<Turn, Never> {
    let command = match self {
      Self::Playing(_) => Command::Stop(AfterStop::Pause),
      Self::Closed | Self::Paused => Command::Status(Status::Paused),
    };
    Ok(SingleTransition {
      state: Self::Paused,
      effect: Some(command),
    })
  }

  fn dismiss(self, route: Route) -> Result<Turn, Never> {
    let command = match self {
      Self::Playing(_) => Command::Stop(AfterStop::Close(route)),
      Self::Closed | Self::Paused => Command::Route(route),
    };
    Ok(SingleTransition {
      state: Self::Closed,
      effect: Some(command),
    })
  }

  fn input(self, request: Request) -> Result<Turn, Never> {
    let effect = match (self, request) {
      (Self::Closed, _) => Some(Command::Route(Route::Forward)),
      (_, Request::Escape) => return self.dismiss(Route::Restore),
      (Self::Paused, Request::Press(key)) => return Self::paused_key(key),
      (Self::Playing(level), Request::Press(key)) => return level.press(key),
      _ => None,
    };
    Ok(SingleTransition {
      state: self,
      effect,
    })
  }

  fn paused_key(key: u16) -> Result<Turn, Never> {
    let effect = match key {
      SPACE => return Self::play(Level::Full),
      SLEEP => Some(Command::Route(Route::Suspend)),
      _ => None,
    };
    Ok(SingleTransition {
      state: Self::Paused,
      effect,
    })
  }

  fn play(level: Level) -> Result<Turn, Never> {
    Ok(SingleTransition {
      state: Self::Playing(level),
      effect: Some(Command::Play(level)),
    })
  }
}

const SPACE: u16 = 0x2c;
const SLEEP: u16 = 0x16;
const LEFT: u16 = 0x50;
const RIGHT: u16 = 0x4f;
const MUTE: u16 = 0x10;

impl Level {
  fn press(self, key: u16) -> Result<Turn, Never> {
    let state = Playback::Playing(self);

    match (key, self) {
      (SPACE, _) => state.pause(),
      (LEFT, _) => Playback::play(Self::Quiet),
      (RIGHT, _) | (MUTE, Self::Muted) => Playback::play(Self::Full),
      (MUTE, Self::Full | Self::Quiet) => Playback::play(Self::Muted),
      _ => Ok(SingleTransition {
        state,
        effect: (key == SLEEP).then_some(Command::Status(Status::Deferred)),
      }),
    }
  }
}

pub(super) trait Output {
  fn stop(&mut self) -> Result<(), Never>;

  fn start(&mut self, level: Level) -> Result<(), Never>;

  fn extend(&mut self) -> Result<(), Never>;

  fn show(&mut self, status: Status) -> Result<(), Never>;
}

impl Playback {
  #[must_use = "run on the codec and its status display"]
  pub(super) fn dispatch<Provider: Output>(
    &mut self,
    request: Request,
  ) -> impl Effect<Route, Never, Provider> {
    move |output: &mut Provider| {
      let Ok(command) = self.observe(request);

      match command {
        None => Ok(Route::Consumed),
        Some(work) => work.perform(output),
      }
    }
  }
}

impl Command {
  fn perform(self, output: &mut impl Output) -> Result<Route, Never> {
    let Ok(()) = match self {
      Self::Route(route) => return Ok(route),
      Self::Stop(after) => {
        let Ok(()) = output.stop();
        return after.finish(output);
      }
      Self::Play(level) => output.start(level),
      Self::Extend => output.extend(),
      Self::Status(status) => output.show(status),
    };
    Ok(Route::Consumed)
  }
}

impl AfterStop {
  fn finish(self, output: &mut impl Output) -> Result<Route, Never> {
    match self {
      Self::Close(route) => Ok(route),
      Self::Pause => {
        let Ok(()) = output.show(Status::Paused);
        Ok(Route::Consumed)
      }
    }
  }
}
