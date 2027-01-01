//! A forecast fetch occupies one worker slot. Only its matching reply can
//! request decoding. The host decodes synchronously and returns an observation.
//! The parent keeps the last usable weather for picture selection.

use console_device_external_programs::Program;
use console_core_state_machine::{EffectCollector, MultiEffectMachine, Never, single_flight};
use console_core_time::{Duration, DurationArithmetic};
use console_device_geolocation::Coordinates;
use console_program_contract::{
  Answer, Command, Effect, Fork, JobId, JobOwner, Subscription, Task, Timer,
};
use console_weather_client::conditions::{self, Weather};

use super::{Going, TimerMatch, WallpaperEffect, change_timer};

const ASK_AGAIN: Duration = Duration::from_secs(1200);
const ASK_SOONER: Duration = Duration::from_secs(60);
const WEATHER_TIMER: &str = "wallpaper weather";
const WEATHER_OWNER: JobOwner = JobOwner("wallpaper weather");

#[derive(Debug, Clone, Default)]
pub(super) struct Forecast {
  attempt: u64,
  job: single_flight::State<Task>,
  periodic: Option<Periodic>,
}

#[derive(Debug, Clone)]
struct Periodic {
  timer: Option<Timer>,
  retry: Duration,
}

pub(super) enum Request {
  Tick(Timer),
  Fetch(Coordinates),
  Replied(Answer),
  Observed(Option<Weather>),
}

#[doc = "Owner = the forecast owns its active weather task and timer"]
#[doc = "Lifetime = 1 turn per weather event"]
#[doc = "Cost = 1 active fetch per forecast"]
#[doc = "Failure = leave the next attempt to the schedule"]
#[doc = "Recovery = reschedule from the latest observation"]
#[doc = "Late events = require the active job before reading the reply"]
#[doc = "Authorize Initialize by wallpaper session -> none"]
#[doc = "Authorize Fetch by location driver -> Fork"]
#[doc = "Authorize Observed by weather reader -> Custom, Subscribe, Unsubscribe"]
#[doc = "Authorize Replied by weather task -> Custom"]
#[doc = "Authorize Tick by forecast timer -> Custom"]
#[doc = "Forbid Interrupt, Notify, Print, Prompt, Run, Spawn, Stop, Stream, Write"]
impl MultiEffectMachine for Forecast {
  type Input = Going;
  type State = Self;
  type Request = Request;
  type Effect = Effect<WallpaperEffect>;

  fn initialize(
    going: &Going,
    _: Option<Self>,
    _: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    let periodic = match going {
      Going::Once => None,
      Going::KeepGoing => Some(Periodic {
        timer: None,
        retry: ASK_SOONER,
      }),
    };

    Ok(Self {
      periodic,
      ..Self::default()
    })
  }

  fn handle(
    mut state: Self,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self, Never> {
    let Ok(()) = match (request, &mut state.periodic) {
      (Request::Fetch(at), _) => state.fetch(&at, effects),
      (Request::Replied(answer), _) => state.replied(answer, effects),
      (Request::Tick(timer), Some(schedule)) => schedule.tick(timer, effects),
      (Request::Observed(weather), Some(schedule)) => schedule.observed(weather, effects),
      (Request::Observed(_) | Request::Tick(_), None) => Ok(()),
    };

    Ok(state)
  }
}

impl Forecast {
  pub(super) fn send(
    &mut self,
    request: Request,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    let Ok(next) = Self::handle(std::mem::take(self), request, effects);
    *self = next;
    Ok(())
  }

  pub(super) fn attempts(&self) -> Result<u64, Never> {
    Ok(self.attempt)
  }

  fn fetch(
    &mut self,
    at: &Coordinates,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    let next = match self.attempt.checked_add(1) {
      Some(next) => next,
      None => return Ok(()),
    };
    let candidate = Task {
      owner: WEATHER_OWNER,
      id: JobId(next),
    };
    let Ok(accepted) = self.job.admit(candidate);
    let job = match accepted {
      Some(task) => task,
      None => return Ok(()),
    };
    self.attempt = job.id.0;
    let Ok(url) = conditions::request_url(at);
    let Ok(arguments) = conditions::request_arguments(&url);
    let Ok(command) = Command::external(Program::Curl, &arguments);

    effects.offer(Effect::Fork(Fork { job, command }))
  }

  fn replied(
    &mut self,
    answer: Answer,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    let job = match answer.job {
      Some(task) => task,
      None => return Ok(()),
    };
    let Ok(completed) = self.job.complete(job);

    effects.offer_all(completed.map(|_| Effect::Custom(WallpaperEffect::ReadWeather(answer))))
  }

  pub(super) fn stop(
    self,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    match self.periodic.and_then(|schedule| schedule.timer) {
      Some(timer) => effects.offer(Effect::Unsubscribe(Subscription::Once(timer))),
      None => Ok(()),
    }
  }
}

impl Periodic {
  fn tick(
    &mut self,
    timer: Timer,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    match TimerMatch::from(self.timer == Some(timer)) {
      TimerMatch::Current => {
        self.timer = None;
        effects.offer(Effect::Custom(WallpaperEffect::WeatherLocation))
      }
      TimerMatch::Other => Ok(()),
    }
  }

  fn observed(
    &mut self,
    weather: Option<Weather>,
    effects: &mut impl EffectCollector<Effect<WallpaperEffect>>,
  ) -> Result<(), Never> {
    let interval = match weather {
      Some(observed) => {
        let Ok(()) = effects.offer(Effect::Custom(WallpaperEffect::PublishWeather(observed)));
        self.retry = ASK_SOONER;
        ASK_AGAIN
      }
      None => {
        let delay = self.retry;
        self.retry = delay.within_limits_multiply(2).min(ASK_AGAIN);
        delay
      }
    };
    let timer = Timer {
      name: WEATHER_TIMER,
      interval,
    };

    change_timer(&mut self.timer, Some(timer), Subscription::Once, effects)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_exhausted_weather_counter_never_reuses_a_fetch_id() {
    let forecast = Forecast {
      attempt: u64::MAX,
      ..Forecast::default()
    };
    let at = Coordinates {
      latitude: console_device_geolocation::Latitude(0.0),
      longitude: console_device_geolocation::Longitude(0.0),
    };

    let Ok(turn) = Forecast::transition(forecast, Request::Fetch(at));
    assert!(turn.effects.is_empty());
    assert_eq!(turn.state.attempt, u64::MAX);
  }

  #[test]
  fn retry_delays_are_capped_and_only_the_current_timer_can_fire_once() {
    let Ok(start) = Forecast::initial_transition(&Going::KeepGoing, None);
    let mut forecast = start.state;

    for seconds in [60, 120, 240, 480, 960, 1200, 1200] {
      let Ok(scheduled) = Forecast::transition(forecast, Request::Observed(None));
      let timer = Timer {
        name: WEATHER_TIMER,
        interval: Duration::from_secs(seconds),
      };
      assert_eq!(
        scheduled.effects,
        [Effect::Subscribe(Subscription::Once(timer))]
      );

      let unrelated = Timer {
        name: "wallpaper look",
        ..timer
      };
      let Ok(early) = Forecast::transition(scheduled.state, Request::Tick(unrelated));
      assert!(early.effects.is_empty());
      let Ok(due) = Forecast::transition(early.state, Request::Tick(timer));
      assert_eq!(
        due.effects,
        [Effect::Custom(WallpaperEffect::WeatherLocation)]
      );
      let Ok(duplicate) = Forecast::transition(due.state, Request::Tick(timer));
      assert!(duplicate.effects.is_empty());
      forecast = duplicate.state;
    }

    let Ok(recovered) = Forecast::transition(forecast, Request::Observed(Some(Weather::Clear)));
    let Ok(retry) = Forecast::transition(recovered.state, Request::Observed(None));
    let regular = Timer {
      name: WEATHER_TIMER,
      interval: ASK_AGAIN,
    };
    let soon = Timer {
      name: WEATHER_TIMER,
      interval: ASK_SOONER,
    };
    assert_eq!(
      retry.effects,
      [
        Effect::Unsubscribe(Subscription::Once(regular)),
        Effect::Subscribe(Subscription::Once(soon)),
      ]
    );
    let Ok(stale) = Forecast::transition(retry.state, Request::Tick(regular));
    assert!(stale.effects.is_empty());
    let Ok(due) = Forecast::transition(stale.state, Request::Tick(soon));
    assert_eq!(
      due.effects,
      [Effect::Custom(WallpaperEffect::WeatherLocation)]
    );
  }
}
