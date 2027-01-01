//! What the wallpaper daemon does about what it found, and when it wakes next.
//!
//! Three of the four things this program holds between one look and the next
//! are here, and the fourth -- what the sky outside is doing -- only ever
//! arrives from somewhere else. What is decided is the settling: a wallpaper
//! that has just been covered is not put away at once, because the thing in
//! front of it may be a menu someone is about to close, and swapping a moving
//! picture for a still one and back again is worse than leaving it moving for
//! a few seconds.
//!
//! The still picture is put up before the moving one rather than after,
//! whenever the moving one is going up for the first time. A frame is what the
//! wallpaper daemon holds while anything is in front of it, so the first frame
//! of an animation someone has not seen yet is a picture rather than whatever
//! the decoder happened to hand over.
//!
//! A weather that did not arrive is not a weather. Asking is over a network on
//! a handheld that is carried out of range of one, and a curl that timed out
//! says nothing about the sky -- so the last answer stays where it is and the
//! picture goes on being the one for the rain it was raining, rather than
//! falling back to the no-weather picture every time the wifi drops and
//! climbing back out of it a minute later.
//!
//! Waking is an effect here rather than a wait in the loop. Between the three
//! reasons it wakes this program is asleep, and that is the whole of what it
//! costs a handheld -- so how long to sleep for is a decision like any other,
//! and one a test can hold against the clock rather than against a stopwatch.

use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

use crate::units::UnixSeconds;
use console_core_arguments::{Command, Flag, Operands, Presence, Takes};
use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, SingleEffectMachine,
};
use console_device_geolocation::Coordinates;
use console_program_contract::{
  Answer, Change, Effect, Elapsed, Event, EventGroup, Exit, JobId, Subscription, Timer,
};
use console_weather_client::conditions::Weather;

use crate::choose::{self, Outside, Picture, Selection, Turn, Wanted};
use crate::covered::{self, Covered, Worth};
use crate::rules::{self, Rules};
use crate::scene::Light;

mod forecast;
mod scenes;
use forecast::Forecast;
pub use scenes::{SceneAction, SceneOutcome};
use scenes::{SceneRequest, Scenes};

pub const NOW: Flag = Flag {
  spelling: "--now",
  takes: Takes::None,
  about: "put one picture up and stop, rather than keeping it up to date",
};

pub const RUN_SCENE: Flag = Flag {
  spelling: "--run-scene",
  takes: Takes::None,
  about: "run the selected live wallpaper for the session's wallpaper service",
};

pub const COMMAND: Command = Command {
  name: "console-wallpaper",
  about: "the picture behind the desktop, kept up to date with the weather and the time of day",
  flags: &[NOW, RUN_SCENE],
  operands: Operands::None,
};

pub const LOOK_AGAIN: Duration = Duration::from_secs(300);

pub const TRY_AGAIN: Duration = Duration::from_secs(2);

pub const SETTLE: Duration = Duration::from_secs(15);

pub const SOONEST: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Going {
  Once,
  KeepGoing,
}

impl Going {
  pub fn of(now: Presence) -> Result<Self, Never> {
    Ok(match now {
      Presence::Present => Going::Once,
      Presence::Absent => Going::KeepGoing,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
  PutIt,
  NotYet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rendered {
  Yes,
  No,
}

enum TimerMatch {
  Current,
  Other,
}

impl From<bool> for TimerMatch {
  fn from(current: bool) -> Self {
    match current {
      true => Self::Current,
      false => Self::Other,
    }
  }
}

// A lock, DPMS change or the end of a layer fade can lack a compositor event.
// Only check visibility on this timer. Keep file and forecast work off it.
const VISIBILITY: Timer = Timer {
  name: "wallpaper visibility",
  interval: Duration::from_secs(5),
};

const LOOK_TIMER: &str = "wallpaper look";
const COMPOSITOR: Subscription = Subscription::EventGroup(EventGroup::Compositor);

pub struct Input<'a> {
  pub going: Going,
  pub pictures: &'a [Picture],
  pub rule_directory: Option<&'a Path>,
}

#[derive(Debug, Clone)]
pub struct Sky<'a> {
  pub showing: Option<PathBuf>,
  pub covered_since: Option<Elapsed>,
  pub weather: Option<Weather>,
  going: Going,
  pictures: &'a [Picture],
  rule_directory: Option<&'a Path>,
  look_timer: Option<Timer>,
  session: Option<Session>,
}

#[doc = "Dropping the session revokes both children while retaining the last picture and weather in Sky."]
#[derive(Debug, Clone)]
struct Session {
  forecast: Forecast,
  scenes: Scenes,
  live: Option<Covered>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinnedFile {
  Available,
  Absent,
}

impl From<bool> for PinnedFile {
  fn from(available: bool) -> Self {
    match available {
      true => Self::Available,
      false => Self::Absent,
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
  pub seconds: UnixSeconds,
  pub elapsed: Elapsed,
  pub at: Coordinates,
  pub wanted: Wanted,
  pub pinned_file: PinnedFile,
  pub rules: Rules,
  pub covered: Covered,
  pub scene: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WallpaperEvent {
  Reconnected,
  Observed(Observation),
  WeatherLocation(Coordinates),
  Weather(Option<Weather>),
  Looked {
    elapsed: Elapsed,
    covered: Covered,
    chosen: Option<Chosen>,
  },
  Rendered {
    at: PathBuf,
    went: Rendered,
  },
  SceneChanged {
    id: JobId,
    outcome: SceneOutcome,
  },
}

enum Update {
  Desktop(Desktop),
  Conditions(Conditions),
  Display(Display),
}

enum Desktop {
  Reconnected,
  Observed(Observation),
}

enum Conditions {
  WeatherLocation(Coordinates),
  Weather(Option<Weather>),
}

enum Display {
  Looked {
    elapsed: Elapsed,
    covered: Covered,
    chosen: Option<Chosen>,
  },
  Rendered {
    at: PathBuf,
    went: Rendered,
  },
  SceneChanged {
    id: JobId,
    outcome: SceneOutcome,
  },
}

impl From<WallpaperEvent> for Update {
  fn from(message: WallpaperEvent) -> Self {
    match message {
      WallpaperEvent::Reconnected => Self::Desktop(Desktop::Reconnected),
      WallpaperEvent::Observed(observed) => Self::Desktop(Desktop::Observed(observed)),
      WallpaperEvent::WeatherLocation(at) => Self::Conditions(Conditions::WeatherLocation(at)),
      WallpaperEvent::Weather(weather) => Self::Conditions(Conditions::Weather(weather)),
      WallpaperEvent::Looked {
        elapsed,
        covered,
        chosen,
      } => Self::Display(Display::Looked {
        elapsed,
        covered,
        chosen,
      }),
      WallpaperEvent::Rendered { at, went } => Self::Display(Display::Rendered { at, went }),
      WallpaperEvent::SceneChanged { id, outcome } => {
        Self::Display(Display::SceneChanged { id, outcome })
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
  pub moving: PathBuf,
  pub still: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallpaperEffect {
  Observe,
  Resolve {
    name: String,
    elapsed: Elapsed,
    covered: Covered,
  },
  Paint(PathBuf),
  Freeze(PathBuf),
  WeatherLocation,
  ReadWeather(Answer),
  PublishWeather(Weather),
  ChangeScene {
    id: JobId,
    action: SceneAction,
  },
  CheckCoverage(Covered),
  PublishLight(Light),
}

pub enum WallpaperTask<'a> {
  PictureTask(PictureTask<'a>),
  WeatherTask(WeatherTask<'a>),
  SceneTask(SceneTask<'a>),
}

pub enum PictureTask<'a> {
  Observe,
  Resolve {
    name: &'a String,
    elapsed: &'a Elapsed,
    covered: &'a Covered,
  },
  Paint(&'a PathBuf),
  Freeze(&'a PathBuf),
}

pub enum WeatherTask<'a> {
  WeatherLocation,
  ReadWeather(&'a Answer),
  PublishWeather(&'a Weather),
}

pub enum SceneTask<'a> {
  ChangeScene {
    id: &'a JobId,
    action: &'a SceneAction,
  },
  CheckCoverage(&'a Covered),
  PublishLight(&'a Light),
}

impl<'a> From<&'a WallpaperEffect> for WallpaperTask<'a> {
  fn from(message: &'a WallpaperEffect) -> Self {
    match message {
      WallpaperEffect::Observe => Self::PictureTask(PictureTask::Observe),
      WallpaperEffect::Resolve {
        name,
        elapsed,
        covered,
      } => Self::PictureTask(PictureTask::Resolve {
        name,
        elapsed,
        covered,
      }),
      WallpaperEffect::Paint(picture) => Self::PictureTask(PictureTask::Paint(picture)),
      WallpaperEffect::Freeze(picture) => Self::PictureTask(PictureTask::Freeze(picture)),
      WallpaperEffect::WeatherLocation => Self::WeatherTask(WeatherTask::WeatherLocation),
      WallpaperEffect::ReadWeather(answer) => Self::WeatherTask(WeatherTask::ReadWeather(answer)),
      WallpaperEffect::PublishWeather(weather) => {
        Self::WeatherTask(WeatherTask::PublishWeather(weather))
      }
      WallpaperEffect::ChangeScene { id, action } => {
        Self::SceneTask(SceneTask::ChangeScene { id, action })
      }
      WallpaperEffect::CheckCoverage(previous) => {
        Self::SceneTask(SceneTask::CheckCoverage(previous))
      }
      WallpaperEffect::PublishLight(light) => Self::SceneTask(SceneTask::PublishLight(light)),
    }
  }
}

impl EffectDependencies for WallpaperEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Observe => &[
        Service::Clock,
        Service::Compositor,
        Service::Configuration,
        Service::FileSystem,
      ],
      Self::Resolve { .. } | Self::PublishWeather(_) => &[Service::FileSystem],
      Self::WeatherLocation => &[Service::Clock, Service::Configuration],
      Self::ReadWeather(_) => &[],
      Self::Paint(_) | Self::Freeze(_) => &[Service::FileSystem, Service::Display],
      Self::ChangeScene { .. } => &[Service::Process],
      Self::CheckCoverage(_) => &[Service::Compositor],
      Self::PublishLight(_) => &[Service::FileSystem],
    })
  }
}

pub struct Sun<'a>(PhantomData<&'a [Picture]>);

#[doc = "Owner = the wallpaper session owns scene and weather subscriptions"]
#[doc = "Lifetime = 1 turn per wallpaper event"]
#[doc = "Cost = 1 pending forecast per session"]
#[doc = "Failure = report one-shot render failure"]
#[doc = "Recovery = observe again on a relevant change"]
#[doc = "Late events = ignore events after the session is taken on stop"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by runtime -> none"]
#[doc = "Authorize Custom by wallpaper driver -> Custom, Fork, Stop, Subscribe, Unsubscribe"]
#[doc = "Authorize Modified by configuration watcher -> Custom"]
#[doc = "Authorize Opened by runtime -> Subscribe, Custom"]
#[doc = "Authorize Replied by forecast worker -> Custom"]
#[doc = "Authorize Stopping by runtime -> Unsubscribe"]
#[doc = "Authorize Tick by timer driver -> Custom"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Interrupt, Notify, Print, Prompt, Run, Spawn, Stream, Write"]
impl<'a> MultiEffectMachine for Sun<'a> {
  type Input = Input<'a>;
  type State = Sky<'a>;
  type Request = Event<WallpaperEvent>;
  type Effect = Effect<WallpaperEffect>;

  fn initialize(
    input: &Input<'a>,
    _previous: Option<Sky<'a>>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Sky<'a>, Never> {
    let Ok(forecast) = Forecast::initialize(&input.going, None, effects);
    Ok(Sky {
      showing: None,
      covered_since: None,
      weather: None,
      going: input.going,
      pictures: input.pictures,
      rule_directory: input.rule_directory,
      look_timer: None,
      session: Some(Session {
        forecast,
        scenes: Scenes::default(),
        live: None,
      }),
    })
  }

  fn handle(
    mut state: Sky<'a>,
    event: Event<WallpaperEvent>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Sky<'a>, Never> {
    state.session = match (state.session.take(), event) {
      (None, _) => None,
      (Some(mut session), Event::Stopping) => {
        let Ok(()) = session.watch(None, effects);
        let Ok(()) = stop(&mut state, effects);
        let Ok(()) = session.forecast.stop(effects);
        None
      }
      (Some(mut session), Event::Custom(update)) => {
        let Ok(()) = session.custom(&mut state, update, effects);
        Some(session)
      }
      (Some(mut session), runtime) => {
        let Ok(()) = session.runtime(&state, runtime, effects);
        Some(session)
      }
    };

    Ok(state)
  }
}

impl Session {
  fn runtime(
    &mut self,
    state: &Sky<'_>,
    event: Event<WallpaperEvent>,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    match event {
      Event::Opened => opened(state, effects),
      Event::Modified(change) => modified(state, change, effects),
      Event::Tick(timer, _) => self.tick(state, timer, effects),
      Event::Replied(answer) => self
        .forecast
        .send(forecast::Request::Replied(answer), effects),
      Event::Written(_) | Event::Chosen(_) | Event::Stopping | Event::Custom(_) => Ok(()),
    }
  }

  fn custom(
    &mut self,
    state: &mut Sky<'_>,
    event: WallpaperEvent,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    match Update::from(event) {
      Update::Desktop(Desktop::Reconnected) => {
        effects.offer(Effect::Custom(WallpaperEffect::Observe))
      }
      Update::Desktop(Desktop::Observed(reading)) => self.observe(state, reading, effects),
      Update::Conditions(Conditions::WeatherLocation(at)) => {
        self.forecast.send(forecast::Request::Fetch(at), effects)
      }
      Update::Conditions(Conditions::Weather(weather)) => {
        let Ok(()) = self
          .forecast
          .send(forecast::Request::Observed(weather), effects);
        state.weather = weather.or(state.weather);
        effects.offer(Effect::Custom(WallpaperEffect::Observe))
      }
      Update::Display(display) => self.display(state, display, effects),
    }
  }

  fn display(
    &mut self,
    state: &mut Sky<'_>,
    display: Display,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    match display {
      Display::Looked {
        elapsed,
        covered,
        chosen,
      } => looked(state, elapsed, covered, chosen.as_ref(), effects),
      Display::Rendered { at, went } => rendered(state, at, went, effects),
      Display::SceneChanged { id, outcome } => {
        self.scene(SceneRequest::Finished(id, outcome), effects)
      }
    }
  }

  fn scene(
    &mut self,
    request: SceneRequest,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    let Ok(start) = Scenes::apply_to(&mut self.scenes, request);
    effects.offer_all(start.map(|command| {
      Effect::Custom(WallpaperEffect::ChangeScene {
        id: command.id,
        action: command.value,
      })
    }))
  }

  fn tick(
    &mut self,
    state: &Sky<'_>,
    timer: Timer,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    match (timer, self.live) {
      (VISIBILITY, Some(previous)) => {
        let Ok(check) = self.scenes.check(previous);
        return effects.offer(Effect::Custom(check));
      }
      (VISIBILITY, None) => return Ok(()),
      _ => {}
    }
    match TimerMatch::from(state.look_timer == Some(timer)) {
      TimerMatch::Current => effects.offer(Effect::Custom(WallpaperEffect::Observe)),
      TimerMatch::Other => self.forecast.send(forecast::Request::Tick(timer), effects),
    }
  }

  fn watch(
    &mut self,
    next: Option<Covered>,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    match (std::mem::replace(&mut self.live, next), next) {
      (None, Some(_)) => effects.offer(Effect::Subscribe(Subscription::Timer(VISIBILITY))),
      (Some(_), None) => effects.offer(Effect::Unsubscribe(Subscription::Timer(VISIBILITY))),
      (None, None) | (Some(_), Some(_)) => Ok(()),
    }
  }

  fn observe(
    &mut self,
    state: &mut Sky<'_>,
    mut reading: Observation,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    let selected = reading.scene.take();
    let live = selected.as_ref().map(|_| reading.covered);
    match state.going {
      Going::KeepGoing => {
        let Ok(()) = self.watch(live, effects);
        match live {
          Some(Covered::No) => {
            let Ok(outside) = Outside::at(&reading.at, reading.seconds, state.weather);
            let light = Light::from(outside);
            let Ok(()) = effects.offer(Effect::Custom(WallpaperEffect::PublishLight(light)));
          }
          Some(Covered::Yes) | None => {}
        }
        let Ok(()) = self.scene(SceneRequest::Select(selected, reading.covered), effects);
      }
      Going::Once => {}
    }

    reading.covered = match live {
      Some(_) => Covered::Yes,
      None => reading.covered,
    };
    let Ok(pinned) = pinned_name(state, &reading);
    let Ok(attempt) = self.forecast.attempts();
    let Ok(next) = after_pin(state.going, attempt, pinned);

    match next {
      AfterPin::Ask => self
        .forecast
        .send(forecast::Request::Fetch(reading.at), effects),
      AfterPin::Choose(name) => resolve_picture(state, &reading, name, effects),
    }
  }
}

fn modified(
  state: &Sky<'_>,
  change: Change,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match change {
    Change {
      event_group: EventGroup::Compositor,
      text,
    } => {
      let Ok(worth) = covered::worth_waking_for(&text);

      offer_if_waking(worth, effects)
    }
    Change {
      event_group: EventGroup::Path(folder),
      text,
    } => {
      let Ok(directory) = console_operating_system::files::file_paths::decode(&folder);
      let Ok(change_2) = configuration_changed(state.rule_directory, directory, Path::new(&text));

      offer_if_waking(change_2, effects)
    }
    Change { .. } => Ok(()),
  }
}

fn offer_if_waking(
  worth: Worth,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match worth {
    Worth::Waking => effects.offer(Effect::Custom(WallpaperEffect::Observe)),
    Worth::Ignoring => Ok(()),
  }
}

fn opened(
  state: &Sky<'_>,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match state.going {
    Going::KeepGoing => {
      let Ok(()) = effects.offer(Effect::Subscribe(COMPOSITOR));
      let Ok(watch) = configuration_watch(state.rule_directory);

      match watch {
        Some(subscription) => {
          let Ok(()) = effects.offer(Effect::Subscribe(subscription));
        }
        None => {}
      }

      let Ok(()) = effects.offer(Effect::Custom(WallpaperEffect::WeatherLocation));
    }
    Going::Once => {}
  }

  effects.offer(Effect::Custom(WallpaperEffect::Observe))
}

fn rendered(
  state: &mut Sky<'_>,
  at: PathBuf,
  went: Rendered,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match (went, state.going) {
    (Rendered::Yes, going) => {
      state.showing = Some(at);

      match going {
        Going::Once => effects.offer(Effect::Stop(Exit::Success)),
        Going::KeepGoing => Ok(()),
      }
    }
    (Rendered::No, Going::Once) => effects.offer(Effect::Stop(Exit::Failure(
      "the wallpaper could not be painted".to_string(),
    ))),
    (Rendered::No, Going::KeepGoing) => {
      let Ok(retry) = look_timer(TRY_AGAIN);
      change_timer(
        &mut state.look_timer,
        Some(retry),
        Subscription::Timer,
        effects,
      )
    }
  }
}

fn configuration_watch(directory: Option<&Path>) -> Result<Option<Subscription>, Never> {
  Ok(directory.and_then(Path::parent).map(|folder| {
    let Ok(path) = console_operating_system::files::file_paths::encode(folder);
    Subscription::EventGroup(EventGroup::Path(path))
  }))
}

fn configuration_changed(
  directory: Option<&Path>,
  folder: &Path,
  changed: &Path,
) -> Result<Worth, Never> {
  let rules = match directory {
    Some(rules) => rules,
    None => return Ok(Worth::Ignoring),
  };
  let scenes = folder.join(crate::scene::DIRECTORY);
  let parent = changed.parent();
  let under_rules =
    (parent, changed.extension()) == (Some(rules), Some(std::ffi::OsStr::new("toml")));
  let listed = [
    folder,
    rules,
    &folder.join(crate::place::SELECTION),
    &scenes,
  ]
  .contains(&changed);

  Ok(
    match (
      rules.parent() == Some(folder),
      listed,
      parent == Some(&scenes),
      under_rules,
    ) {
      (true, true, _, _) | (true, _, true, _) | (true, _, _, true) => Worth::Waking,
      (false, _, _, _) | (true, false, false, false) => Worth::Ignoring,
    },
  )
}

enum AfterPin<'a> {
  Ask,
  Choose(Option<&'a str>),
}

fn pinned_name<'a>(state: &Sky<'a>, reading: &'a Observation) -> Result<Option<&'a str>, Never> {
  Ok(match (&reading.pinned_file, &reading.wanted.selection) {
    (PinnedFile::Available, Selection::Still | Selection::Live(_)) => {
      Some(reading.wanted.picture.as_str())
    }
    (PinnedFile::Available, Selection::Following) | (PinnedFile::Absent, _) => {
      let Ok(pinned) = choose::pinned(state.pictures, &reading.wanted);

      pinned.map(|picture| picture.name.as_str())
    }
  })
}

fn after_pin<'a>(
  going: Going,
  attempt: u64,
  pinned: Option<&'a str>,
) -> Result<AfterPin<'a>, Never> {
  Ok(match (going, attempt, pinned) {
    (Going::Once, 0, None) => AfterPin::Ask,
    (Going::Once, 0, Some(name)) => AfterPin::Choose(Some(name)),
    (Going::Once, 1.., name) | (Going::KeepGoing, _, name) => AfterPin::Choose(name),
  })
}

fn resolve_picture(
  state: &mut Sky<'_>,
  reading: &Observation,
  pinned: Option<&str>,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  let Ok(wanted) = wanted_name(state, reading, pinned);

  match wanted {
    Some(name) => effects.offer(Effect::Custom(WallpaperEffect::Resolve {
      name: name.to_string(),
      elapsed: reading.elapsed,
      covered: reading.covered,
    })),
    None => looked(state, reading.elapsed, reading.covered, None, effects),
  }
}

fn wanted_name<'a>(
  state: &Sky<'a>,
  reading: &'a Observation,
  pinned: Option<&'a str>,
) -> Result<Option<&'a str>, Never> {
  match pinned {
    Some(name) => Ok(Some(name)),
    None => {
      let Ok(outside) = Outside::at(&reading.at, reading.seconds, state.weather);
      let Ok(turn) = Turn::at(reading.seconds);
      rules::pick(&reading.rules, state.pictures, &outside, turn)
    }
  }
}

fn stop(
  state: &mut Sky<'_>,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match state.going {
    Going::KeepGoing => {
      let Ok(()) = effects.offer(Effect::Unsubscribe(COMPOSITOR));

      let Ok(watch) = configuration_watch(state.rule_directory);

      match watch {
        Some(subscription) => {
          let Ok(()) = effects.offer(Effect::Unsubscribe(subscription));
        }
        None => {}
      }
    }
    Going::Once => {}
  }

  change_timer(&mut state.look_timer, None, Subscription::Timer, effects)
}

fn change_timer(
  current: &mut Option<Timer>,
  next: Option<Timer>,
  subscription: fn(Timer) -> Subscription,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match std::mem::replace(current, next) {
    Some(timer) => {
      let Ok(()) = effects.offer(Effect::Unsubscribe(subscription(timer)));
    }
    ::core::option::Option::None => {}
  }

  match next {
    Some(timer) => {
      let Ok(()) = effects.offer(Effect::Subscribe(subscription(timer)));
    }
    ::core::option::Option::None => {}
  }

  Ok(())
}

#[must_use]
fn look_timer(interval: Duration) -> Result<Timer, Never> {
  Ok(Timer {
    name: LOOK_TIMER,
    interval,
  })
}

fn looked(
  state: &mut Sky<'_>,
  elapsed: Elapsed,
  covered: Covered,
  chosen: Option<&Chosen>,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  let Ok(since) = covered_since(state.covered_since, covered, elapsed);
  state.covered_since = since;
  let Ok(settling) = settling_for(state.covered_since, elapsed);
  let Ok(away) = away_of(settling);
  let Ok(()) = apply_chosen(state, chosen, away, effects);

  schedule_look(state, settling, away, effects)
}

fn covered_since(
  current: Option<Elapsed>,
  covered: Covered,
  elapsed: Elapsed,
) -> Result<Option<Elapsed>, Never> {
  Ok(match covered {
    Covered::Yes => current.or(Some(elapsed)),
    Covered::No => None,
  })
}

fn settling_for(since: Option<Elapsed>, elapsed: Elapsed) -> Result<Option<Duration>, Never> {
  Ok(since.map(|started| SETTLE.within_limits_subtract(elapsed.within_limits_subtract(started))))
}

fn away_of(settling: Option<Duration>) -> Result<Away, Never> {
  Ok(match settling {
    Some(Duration::ZERO) => Away::PutIt,
    Some(_) | None => Away::NotYet,
  })
}

fn apply_chosen(
  state: &mut Sky<'_>,
  chosen: Option<&Chosen>,
  away: Away,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match chosen {
    Some(chosen_2) => {
      let Ok(put) = putting(state, chosen_2, away);

      effects.offer_all(put)
    }
    None => match state.going {
      Going::Once => effects.offer(Effect::Stop(Exit::Success)),
      Going::KeepGoing => Ok(()),
    },
  }
}

fn schedule_look(
  state: &mut Sky<'_>,
  settling: Option<Duration>,
  away: Away,
  effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
) -> Result<(), Never> {
  match state.going {
    Going::Once => Ok(()),
    Going::KeepGoing => {
      let Ok(waiting) = wait_for(settling, away);
      let Ok(next) = look_timer(waiting);

      change_timer(
        &mut state.look_timer,
        Some(next),
        Subscription::Timer,
        effects,
      )
    }
  }
}

fn wait_for(settling: Option<Duration>, away: Away) -> Result<Duration, Never> {
  Ok(match settling.reject(|_| away != Away::NotYet) {
    Some(left) => LOOK_AGAIN.min(left.max(SOONEST)),
    None => LOOK_AGAIN,
  })
}

fn putting(
  state: &Sky<'_>,
  chosen: &Chosen,
  away: Away,
) -> Result<Vec<Effect<WallpaperEffect>>, Never> {
  let Ok(resting) = resting_of(away, &chosen.still);
  let Ok(put_up) = picture_to_put(resting, chosen);
  let mut effects = Vec::new();
  let Ok(()) = paint_first(&mut effects, state, chosen, away, &put_up);
  let Ok(effect) = final_effect(away, resting, put_up);
  effects.push(Effect::Custom(effect));

  Ok(effects)
}

fn resting_of(away: Away, still: &Option<PathBuf>) -> Result<Resting, Never> {
  Ok(match (away, still) {
    (Away::PutIt, Some(_)) => Resting::Yes,
    (Away::PutIt, None) | (Away::NotYet, _) => Resting::No,
  })
}

fn picture_to_put(resting: Resting, chosen: &Chosen) -> Result<PathBuf, Never> {
  Ok(match (resting, &chosen.still) {
    (Resting::Yes, Some(still)) => still.clone(),
    (Resting::Yes, None) | (Resting::No, _) => chosen.moving.clone(),
  })
}

fn paint_first(
  effects: &mut Vec<Effect<WallpaperEffect>>,
  state: &Sky<'_>,
  chosen: &Chosen,
  away: Away,
  put_up: &Path,
) -> Result<(), Never> {
  let already_showing =
    [Some(put_up), chosen.still.as_deref()].contains(&state.showing.as_deref());

  match (away, already_showing, &chosen.still, state.going) {
    (Away::NotYet, false, Some(still), Going::KeepGoing) => {
      effects.push(Effect::Custom(WallpaperEffect::Paint(still.clone())));

      Ok(())
    }
    (_, _, _, _) => Ok(()),
  }
}

fn final_effect(away: Away, resting: Resting, put_up: PathBuf) -> Result<WallpaperEffect, Never> {
  Ok(match (away, resting) {
    (Away::PutIt, Resting::No) => WallpaperEffect::Freeze(put_up),
    (_, _) => WallpaperEffect::Paint(put_up),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resting {
  Yes,
  No,
}

#[cfg(test)]
mod tests {
  use console_core_state_machine::{Trace, Transition, run_from};

  use super::*;

  #[test]
  fn selecting_or_removing_a_scene_wakes_the_keeper() {
    let folder = Path::new("/config/console");
    let rules = folder.join("wallpaper-rules");
    let scenes = folder.join(crate::scene::DIRECTORY);

    for changed in [
      folder.join(crate::place::SELECTION),
      scenes.join("seascape"),
      scenes,
    ] {
      assert!(matches!(
        configuration_changed(Some(&rules), folder, &changed),
        Ok(Worth::Waking)
      ));
    }

    assert!(matches!(
      configuration_changed(Some(&rules), folder, &folder.join("status-bar.json")),
      Ok(Worth::Ignoring)
    ));
  }

  fn scheduled_look(effects: &[Effect<WallpaperEffect>]) -> Result<Option<Duration>, Never> {
    Ok(effects.iter().find_map(|effect| match effect {
      Effect::Subscribe(Subscription::Timer(Timer {
        name: LOOK_TIMER,
        interval,
      })) => Some(*interval),
      Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Write(_)
      | Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Stop(_)
      | Effect::Custom(_) => None,
    }))
  }

  enum Step {
    Looked(f64, Covered),
    Rendered(&'static str),
    Event(WallpaperEvent),
  }

  fn sky() -> Result<Sky<'static>, Never> {
    let Ok(Transition { state, effects: _ }) = Sun::initial_transition(
      &Input {
        going: Going::KeepGoing,
        pictures: &[],
        rule_directory: None,
      },
      None,
    );

    Ok(state)
  }

  fn said(
    from: &Sky<'static>,
    steps: Vec<Step>,
  ) -> Result<Trace<Sky<'static>, Event<WallpaperEvent>, Effect<WallpaperEffect>>, Never> {
    let events: Vec<Event<WallpaperEvent>> = steps
      .into_iter()
      .map(|step| match step {
        Step::Looked(seconds, covered) => WallpaperEvent::Looked {
          elapsed: Duration::from_secs_f64(seconds),
          covered,
          chosen: Some(Chosen {
            moving: PathBuf::from("/pictures/rain.gif"),
            still: Some(PathBuf::from("/pictures/rain.png")),
          }),
        },
        Step::Rendered(at) => WallpaperEvent::Rendered {
          at: PathBuf::from(at),
          went: Rendered::Yes,
        },
        Step::Event(event) => event,
      })
      .map(Event::Custom)
      .collect();

    run_from::<Sun>(from.clone(), &events)
  }

  #[test]
  fn the_still_one_goes_up_before_the_moving_one_the_first_time() {
    let Ok(sky) = sky();

    let Ok(after) = said(&sky, vec![Step::Looked(0.0, Covered::No)]);

    let Ok(effects) = after.effects();

    assert_eq!(
      effects.first(),
      Some(&Effect::Custom(WallpaperEffect::Paint(PathBuf::from(
        "/pictures/rain.png"
      ))))
    );
    assert_eq!(
      effects.get(1),
      Some(&Effect::Custom(WallpaperEffect::Paint(PathBuf::from(
        "/pictures/rain.gif"
      ))))
    );
  }

  #[test]
  fn a_picture_already_up_is_reconciled_without_replacing_it_with_a_still() {
    let Ok(sky) = sky();

    let Ok(up) = said(
      &sky,
      vec![
        Step::Looked(0.0, Covered::No),
        Step::Rendered("/pictures/rain.png"),
        Step::Rendered("/pictures/rain.gif"),
      ],
    );
    let Ok(again) = said(&up.state, vec![Step::Looked(1.0, Covered::No)]);

    let Ok(timer) = look_timer(LOOK_AGAIN);
    assert_eq!(
      again.effects(),
      Ok(vec![
        Effect::Custom(WallpaperEffect::Paint(PathBuf::from("/pictures/rain.gif"))),
        Effect::Unsubscribe(Subscription::Timer(timer)),
        Effect::Subscribe(Subscription::Timer(timer))
      ])
    );
  }

  #[test]
  fn something_in_front_of_it_does_not_put_it_away_at_once() {
    let Ok(sky) = sky();

    let Ok(up) = said(
      &sky,
      vec![
        Step::Looked(0.0, Covered::No),
        Step::Rendered("/pictures/rain.png"),
        Step::Rendered("/pictures/rain.gif"),
      ],
    );
    let Ok(covered) = said(&up.state, vec![Step::Looked(1.0, Covered::Yes)]);

    let Ok(effects) = covered.effects();

    assert!(
      !effects
        .iter()
        .any(|effect| matches!(effect, Effect::Custom(WallpaperEffect::Freeze(_)))),
      "it was put away the moment something covered it"
    );
    assert_eq!(covered.state.covered_since, Some(Duration::from_secs(1)));
  }

  #[test]
  fn it_wakes_for_the_end_of_the_settling_rather_than_for_the_sun() {
    let Ok(sky) = sky();

    let Ok(up) = said(
      &sky,
      vec![
        Step::Looked(0.0, Covered::No),
        Step::Rendered("/pictures/rain.gif"),
      ],
    );
    let Ok(covered) = said(&up.state, vec![Step::Looked(1.0, Covered::Yes)]);

    let Ok(effects) = covered.effects();

    assert_eq!(scheduled_look(&effects), Ok(Some(SETTLE)));

    let Ok(later) = said(&covered.state, vec![Step::Looked(10.0, Covered::Yes)]);
    let Ok(after) = later.effects();

    assert_eq!(
      scheduled_look(&after),
      Ok(Some(Duration::from_secs_f64(6.0)))
    );
  }

  #[test]
  fn once_it_has_settled_the_still_one_goes_up_and_it_sleeps_for_the_sun() {
    let Ok(sky) = sky();

    let Ok(up) = said(
      &sky,
      vec![
        Step::Looked(0.0, Covered::No),
        Step::Rendered("/pictures/rain.png"),
        Step::Rendered("/pictures/rain.gif"),
      ],
    );
    let Ok(covered) = said(&up.state, vec![Step::Looked(1.0, Covered::Yes)]);
    let Ok(away) = said(&covered.state, vec![Step::Looked(17.0, Covered::Yes)]);

    let Ok(effects) = away.effects();

    assert!(
      effects.contains(&Effect::Custom(WallpaperEffect::Paint(PathBuf::from(
        "/pictures/rain.png"
      ))))
    );
    assert_eq!(scheduled_look(&effects), Ok(Some(LOOK_AGAIN)));
  }

  #[test]
  fn uncovering_it_starts_the_settling_over() {
    let Ok(sky) = sky();

    let Ok(covered) = said(
      &sky,
      vec![
        Step::Looked(0.0, Covered::Yes),
        Step::Looked(5.0, Covered::Yes),
      ],
    );

    assert_eq!(covered.state.covered_since, Some(Duration::from_secs(0)));

    let Ok(seen) = said(&covered.state, vec![Step::Looked(6.0, Covered::No)]);

    assert_eq!(seen.state.covered_since, None);

    let Ok(again) = said(&seen.state, vec![Step::Looked(7.0, Covered::Yes)]);

    assert_eq!(again.state.covered_since, Some(Duration::from_secs(7)));
  }

  #[test]
  fn a_wallpaper_that_would_not_take_is_tried_again_sooner() {
    let Ok(sky) = sky();

    let Ok(after) = said(
      &sky,
      vec![Step::Event(WallpaperEvent::Rendered {
        at: PathBuf::from("/pictures/rain.gif"),
        went: Rendered::No,
      })],
    );

    let Ok(timer) = look_timer(TRY_AGAIN);
    assert_eq!(
      after.effects(),
      Ok(vec![Effect::Subscribe(Subscription::Timer(timer))])
    );
    assert_eq!(after.state.showing, None);
  }

  #[test]
  fn now_puts_one_up_and_stops() {
    let Ok(Transition {
      state: once,
      effects: _,
    }) = Sun::initial_transition(
      &Input {
        going: Going::Once,
        pictures: &[],
        rule_directory: None,
      },
      None,
    );

    let Ok(after) = said(&once, vec![Step::Looked(0.0, Covered::No)]);
    let Ok(effects) = after.effects();

    assert_eq!(
      effects.as_slice(),
      &[Effect::Custom(WallpaperEffect::Paint(PathBuf::from(
        "/pictures/rain.gif"
      )))]
    );
    let Ok(painted) = said(&after.state, vec![Step::Rendered("/pictures/rain.gif")]);
    assert_eq!(painted.effects(), Ok(vec![Effect::Stop(Exit::Success)]));
    assert_eq!(scheduled_look(&effects), Ok(None));
  }

  #[test]
  fn nothing_chosen_is_nothing_done_and_it_waits_for_the_sun() {
    let Ok(sky) = sky();

    let Ok(after) = said(
      &sky,
      vec![Step::Event(WallpaperEvent::Looked {
        elapsed: Duration::ZERO,
        covered: Covered::No,
        chosen: None,
      })],
    );

    let Ok(timer) = look_timer(LOOK_AGAIN);
    assert_eq!(
      after.effects(),
      Ok(vec![Effect::Subscribe(Subscription::Timer(timer))])
    );
  }

  #[test]
  fn what_the_sky_is_doing_only_ever_arrives_from_somewhere_else() {
    let Ok(sky) = sky();

    let Ok(after) = said(
      &sky,
      vec![Step::Event(WallpaperEvent::Weather(Some(Weather::Rain)))],
    );
    let Ok(effects) = after.effects();

    assert_eq!(after.state.weather, Some(Weather::Rain));
    assert!(effects.contains(&Effect::Custom(WallpaperEffect::Observe)));
  }

  #[test]
  fn a_weather_nobody_could_ask_for_leaves_the_last_one_where_it_was() {
    let Ok(sky) = sky();

    let Ok(after) = said(
      &sky,
      vec![
        Step::Event(WallpaperEvent::Weather(Some(Weather::Rain))),
        Step::Event(WallpaperEvent::Weather(None)),
      ],
    );

    assert_eq!(after.state.weather, Some(Weather::Rain));

    let Ok(after_2) = said(
      &after.state,
      vec![Step::Event(WallpaperEvent::Weather(Some(Weather::Snow)))],
    );

    assert_eq!(after_2.state.weather, Some(Weather::Snow));
  }
}
