use console_core_time::Duration;
use std::error::Error;
use std::path::PathBuf;

use console_core_never::Never;
use console_core_state_machine::MultiEffectMachine;
use console_device_external_programs::Program;
use console_device_geolocation::{Coordinates, Latitude, Longitude};
use console_program_contract::{
  Answer, Change, Command, Effect, Event, EventGroup, Exit, ExitStatus, Fork, JobId, JobOwner,
  Subscription, Task, Timer,
};
use console_program_runtime::simulation::{After, Expected, Simulation};
use console_program_runtime::{Limit, Subscribed, Wake, execute};
use console_wallpaper::choose::{Selection, Set, Wanted};
use console_wallpaper::covered::Covered;
use console_wallpaper::keeping::{
  Chosen, Going, Input, Observation, PinnedFile, Rendered, SceneAction, SceneOutcome, Sun,
  WallpaperEffect, WallpaperEvent,
};
use console_wallpaper::units::UnixSeconds;
use console_weather_client::conditions::{self, Weather};

type Failure = Box<dyn Error>;
type Script = Expected<WallpaperEvent, WallpaperEffect>;

const AT: Coordinates = Coordinates {
  latitude: Latitude(50.85),
  longitude: Longitude(4.35),
};
const SUNSET: UnixSeconds = UnixSeconds(1_781_812_200.0);
const DUSK: UnixSeconds = UnixSeconds(1_781_812_500.0);
const COMPOSITOR: Subscription = Subscription::EventGroup(EventGroup::Compositor);

#[must_use]
fn plain(effect: Effect<WallpaperEffect>) -> Result<Script, Never> {
  Ok(Script {
    effect,
    replies: Vec::new(),
  })
}

#[must_use]
fn custom(effect: WallpaperEffect, event: WallpaperEvent) -> Result<Script, Never> {
  Ok(Script {
    effect: Effect::Custom(effect),
    replies: vec![After {
      delay: Duration::ZERO,
      event: Event::Custom(event),
    }],
  })
}

#[must_use]
fn observation(seconds: UnixSeconds, elapsed: u64, wanted: Wanted) -> Result<Script, Never> {
  custom(
    WallpaperEffect::Observe,
    WallpaperEvent::Observed(Observation {
      seconds,
      elapsed: Duration::from_secs(elapsed),
      at: AT,
      wanted,
      pinned_file: PinnedFile::Absent,
      rules: Default::default(),
      covered: Covered::No,
      scene: None,
    }),
  )
}

#[must_use]
fn locate() -> Result<Script, Never> {
  custom(
    WallpaperEffect::WeatherLocation,
    WallpaperEvent::WeatherLocation(AT),
  )
}

#[must_use]
fn attempt(id: u64, delay: Duration, status: ExitStatus) -> Result<(Script, Answer), Never> {
  let Ok(url) = conditions::request_url(&AT);
  let Ok(arguments) = conditions::request_arguments(&url);
  let Ok(command) = Command::external(Program::Curl, &arguments);
  let job = Task {
    owner: JobOwner("wallpaper weather"),
    id: JobId(id),
  };
  let answer = Answer {
    job: Some(job),
    command: command.clone(),
    output: String::new(),
    error_output: String::new(),
    status,
  };
  let script = Script {
    effect: Effect::Fork(Fork { job, command }),
    replies: vec![After {
      delay,
      event: Event::Replied(answer.clone()),
    }],
  };

  Ok((script, answer))
}

#[test]
fn weather_only_delivers_the_active_task_once() {
  let input = Input {
    going: Going::KeepGoing,
    pictures: &[],
    rule_directory: None,
  };
  let locate = || Event::Custom(WallpaperEvent::WeatherLocation(AT));
  let Ok(start) = Sun::initial_transition(&input, None);
  let Ok((first, answer)) = attempt(1, Duration::ZERO, ExitStatus::Success);
  let Ok(sent) = Sun::transition(start.state, locate());
  assert_eq!(sent.effects, [first.effect]);
  let Ok(busy) = Sun::transition(sent.state, locate());
  assert!(busy.effects.is_empty());

  let mut other = answer.clone();
  other.job = Some(Task {
    owner: JobOwner("another owner"),
    id: JobId(1),
  });
  let Ok(stale) = Sun::transition(busy.state, Event::Replied(other));
  assert!(stale.effects.is_empty());
  let Ok(done) = Sun::transition(stale.state, Event::Replied(answer.clone()));
  assert_eq!(
    done.effects,
    [Effect::Custom(WallpaperEffect::ReadWeather(answer.clone()))]
  );

  let Ok((next, second)) = attempt(2, Duration::ZERO, ExitStatus::Success);
  let Ok(retry) = Sun::transition(done.state, locate());
  assert_eq!(retry.effects, [next.effect]);
  let Ok(duplicate) = Sun::transition(retry.state, Event::Replied(answer));
  assert!(duplicate.effects.is_empty());
  let Ok(stopped) = Sun::transition(duplicate.state, Event::Stopping);
  let Ok(late) = Sun::transition(stopped.state, Event::Replied(second));
  assert!(late.effects.is_empty());
  let Ok(closed) = Sun::transition(late.state, locate());
  assert!(closed.effects.is_empty());
}

#[must_use]
fn painting(name: &str, elapsed: u64) -> Result<[Result<Script, Never>; 2], Never> {
  let path = PathBuf::from(format!("/pictures/{name}.gif"));
  Ok([
    custom(
      WallpaperEffect::Resolve {
        name: name.to_string(),
        elapsed: Duration::from_secs(elapsed),
        covered: Covered::No,
      },
      WallpaperEvent::Looked {
        elapsed: Duration::from_secs(elapsed),
        covered: Covered::No,
        chosen: Some(Chosen {
          moving: path.clone(),
          still: None,
        }),
      },
    ),
    custom(
      WallpaperEffect::Paint(path.clone()),
      WallpaperEvent::Rendered {
        at: path,
        went: Rendered::Yes,
      },
    ),
  ])
}

#[test]
fn a_runtime_timer_selects_dusk_and_shutdown_discards_the_pending_forecast() -> Result<(), Failure>
{
  let table: Set = toml::from_str(
    r#"
    [[picture]]
    name = "sunset"
    says = "Sunset"
    sky = ["sunset"]

    [[picture]]
    name = "dusk"
    says = "Dusk"
    sky = ["dusk"]
  "#,
  )?;
  let Ok((weather, _)) = attempt(1, Duration::from_secs(1_000), ExitStatus::Success);
  let mut expected = vec![
    plain(Effect::Subscribe(COMPOSITOR)),
    locate(),
    observation(SUNSET, 0, Wanted::default()),
    Ok(weather),
  ];
  let Ok(sunset) = painting("sunset", 0);
  expected.extend(sunset);
  expected.push(observation(DUSK, 300, Wanted::default()));
  let Ok(dusk) = painting("dusk", 300);
  expected.extend(dusk);
  expected.push(plain(Effect::Unsubscribe(COMPOSITOR)));
  let Ok(script) = expected.into_iter().collect::<Result<Vec<_>, Never>>();
  let Ok(mut simulation) = Simulation::new(script, Subscribed::No);
  simulation.schedule(Duration::from_secs(301), Wake::Stop(Exit::Success))?;

  let input = Input {
    going: Going::KeepGoing,
    pictures: &table.pictures,
    rule_directory: None,
  };
  let finished = console_program_runtime::Effect::run(
    execute::<Sun, _>(
      &input,
      Limit::Budget {
        turns: 40,
        deadline: Duration::from_secs(302),
        effects: 32,
        queued: 8,
      },
    ),
    &mut simulation,
  )?;

  assert_eq!(
    finished.state.showing,
    Some(PathBuf::from("/pictures/dusk.gif"))
  );
  assert_eq!(finished.exit, Exit::Success);
  assert!(simulation.events.contains(&Event::Stopping));
  assert!(
    !simulation
      .events
      .iter()
      .any(|event| matches!(event, Event::Replied(_)))
  );
  simulation.finish()?;

  Ok(())
}

fn rule_script(watch: &Subscription) -> Result<Vec<Script>, Failure> {
  let Ok((weather, _)) = attempt(1, Duration::from_secs(30), ExitStatus::Success);
  let mut expected = vec![
    plain(Effect::Subscribe(COMPOSITOR)),
    plain(Effect::Subscribe(watch.clone())),
    locate(),
    observation(SUNSET, 0, Wanted::default()),
    Ok(weather),
  ];
  let Ok(bundled) = painting("bundled", 0);
  expected.extend(bundled);
  let custom_rule = toml::from_str("automatic = true\nsky = ['sunset']")?;
  expected.push(custom(
    WallpaperEffect::Observe,
    WallpaperEvent::Observed(Observation {
      seconds: SUNSET,
      elapsed: Duration::from_secs(1),
      at: AT,
      wanted: Wanted::default(),
      pinned_file: PinnedFile::Absent,
      rules: [("my-photo".to_string(), custom_rule)]
        .into_iter()
        .collect(),
      covered: Covered::No,
      scene: None,
    }),
  ));
  let Ok(configured) = painting("my-photo", 1);
  expected.extend(configured);
  expected.extend([
    plain(Effect::Unsubscribe(COMPOSITOR)),
    plain(Effect::Unsubscribe(watch.clone())),
  ]);

  let Ok(script) = expected.into_iter().collect::<Result<Vec<_>, Never>>();

  Ok(script)
}

#[test]
fn a_rule_saved_while_the_daemon_is_running_changes_the_wallpaper() -> Result<(), Failure> {
  let table: Set = toml::from_str("[[picture]]\nname = 'bundled'\nsays = 'Bundled'")?;
  let folder = PathBuf::from("/home/ada/.config/console");
  let directory = folder.join("wallpaper-rules");
  let Ok(path) = console_operating_system::files::file_paths::encode(&folder);
  let group = EventGroup::Path(path);
  let watch = Subscription::EventGroup(group.clone());
  let script = rule_script(&watch)?;
  let showing = show_rule(&table, &directory, group, script)?;

  assert_eq!(showing, Some(PathBuf::from("/pictures/my-photo.gif")));

  Ok(())
}

fn show_rule(
  table: &Set,
  directory: &std::path::Path,
  group: EventGroup,
  script: Vec<Script>,
) -> Result<Option<PathBuf>, Failure> {
  let Ok(mut simulation) = Simulation::new(script, Subscribed::No);
  simulation.schedule(
    Duration::from_secs(1),
    Wake::Event(Event::Modified(Change {
      event_group: group,
      text: directory.join("my-photo.toml").display().to_string(),
    })),
  )?;
  simulation.schedule(Duration::from_secs(2), Wake::Stop(Exit::Success))?;

  let input = Input {
    going: Going::KeepGoing,
    pictures: &table.pictures,
    rule_directory: Some(directory),
  };
  let finished = console_program_runtime::Effect::run(
    execute::<Sun, _>(&input, Limit::Turns(40)),
    &mut simulation,
  )?;
  simulation.finish()?;

  Ok(finished.state.showing)
}

#[test]
fn offline_retries_back_off_and_a_success_restores_the_normal_interval() -> Result<(), Failure> {
  let mut expected = vec![
    plain(Effect::Subscribe(COMPOSITOR)),
    locate(),
    observation(SUNSET, 0, Wanted::default()),
  ];

  for (id, at, weather, status) in [
    (1, 1, None, ExitStatus::Failure(Some(28))),
    (2, 62, None, ExitStatus::Failure(Some(28))),
    (3, 183, Some(Weather::Rain), ExitStatus::Success),
  ] {
    let Ok(()) = record_attempt(
      &mut expected,
      self::RecordAttemptArguments { id, at },
      weather,
      status,
    );
  }

  expected.push(plain(Effect::Unsubscribe(COMPOSITOR)));
  let Ok(script) = expected.into_iter().collect::<Result<Vec<_>, Never>>();
  let Ok(mut simulation) = Simulation::new(script, Subscribed::No);
  simulation.schedule(Duration::from_secs(184), Wake::Stop(Exit::Success))?;

  let input = Input {
    going: Going::KeepGoing,
    pictures: &[],
    rule_directory: None,
  };
  let finished = console_program_runtime::Effect::run(
    execute::<Sun, _>(&input, Limit::Turns(50)),
    &mut simulation,
  )?;
  let attempts: Vec<_> = simulation
    .events
    .iter()
    .flat_map(|event| {
      let Ok(tick) = weather_tick(event);

      tick
    })
    .collect();
  let delays: Vec<_> = simulation
    .effects
    .iter()
    .flatten()
    .flat_map(|effect| {
      let Ok(delay) = weather_delay(effect);

      delay
    })
    .collect();

  assert_eq!(attempts, [61, 182]);
  assert_eq!(delays, [60, 120, 1200]);
  assert_eq!(finished.state.weather, Some(Weather::Rain));

  Ok(())
}

#[test]
fn a_pinned_picture_can_be_put_up_once_without_a_forecast() -> Result<(), Failure> {
  let table: Set = toml::from_str(
    r#"
    [[picture]]
    name = "pinned"
    says = "Pinned"
  "#,
  )?;
  let wanted = Wanted {
    selection: Selection::Still,
    picture: "pinned".to_string(),
  };
  let mut expected = vec![observation(SUNSET, 0, wanted)];
  let Ok(pinned) = painting("pinned", 0);
  expected.extend(pinned);
  let Ok(script) = expected.into_iter().collect::<Result<Vec<_>, Never>>();
  let Ok(mut simulation) = Simulation::new(script, Subscribed::No);
  let input = Input {
    going: Going::Once,
    pictures: &table.pictures,
    rule_directory: None,
  };

  let finished = console_program_runtime::Effect::run(
    execute::<Sun, _>(&input, Limit::Turns(10)),
    &mut simulation,
  )?;

  assert_eq!(finished.exit, Exit::Success);
  assert!(
    !simulation
      .effects
      .iter()
      .flatten()
      .any(|effect| matches!(effect, Effect::Subscribe(_)))
  );

  Ok(())
}

#[test]
fn an_imported_picture_can_be_pinned_without_a_catalogue_entry() -> Result<(), Failure> {
  let mut expected = vec![custom(
    WallpaperEffect::Observe,
    WallpaperEvent::Observed(Observation {
      seconds: SUNSET,
      elapsed: Duration::ZERO,
      at: AT,
      wanted: Wanted {
        selection: Selection::Still,
        picture: "my-photo".to_string(),
      },
      pinned_file: PinnedFile::Available,
      rules: Default::default(),
      covered: Covered::No,
      scene: None,
    }),
  )];
  let Ok(pinned) = painting("my-photo", 0);
  expected.extend(pinned);
  let Ok(script) = expected.into_iter().collect::<Result<Vec<_>, Never>>();
  let Ok(mut simulation) = Simulation::new(script, Subscribed::No);
  let input = Input {
    going: Going::Once,
    pictures: &[],
    rule_directory: None,
  };

  let finished = console_program_runtime::Effect::run(
    execute::<Sun, _>(&input, Limit::Turns(10)),
    &mut simulation,
  )?;

  assert_eq!(finished.exit, Exit::Success);
  simulation.finish()?;

  Ok(())
}

fn scene_reading(elapsed: u64, scene: Option<&str>) -> Result<WallpaperEvent, Never> {
  let Ok(reading) = scene_observation(elapsed, scene);
  Ok(WallpaperEvent::Observed(reading))
}

fn scene_observation(elapsed: u64, scene: Option<&str>) -> Result<Observation, Never> {
  Ok(Observation {
    seconds: SUNSET,
    elapsed: Duration::from_secs(elapsed),
    at: AT,
    wanted: Wanted::default(),
    pinned_file: PinnedFile::Absent,
    rules: Default::default(),
    covered: Covered::No,
    scene: scene.map(PathBuf::from),
  })
}

fn sunlight() -> Result<Effect<WallpaperEffect>, Never> {
  let Ok(outside) = console_wallpaper::choose::Outside::at(&AT, SUNSET, None);
  Ok(Effect::Custom(WallpaperEffect::PublishLight(
    outside.into(),
  )))
}

fn scene_change(
  id: JobId,
  action: SceneAction,
  outcome: SceneOutcome,
  delay: Duration,
) -> Result<Script, Never> {
  Ok(Script {
    effect: Effect::Custom(WallpaperEffect::ChangeScene { id, action }),
    replies: vec![After {
      delay,
      event: Event::Custom(WallpaperEvent::SceneChanged { id, outcome }),
    }],
  })
}

fn record_attempt(
  expected: &mut Vec<Result<Script, Never>>,
  RecordAttemptArguments { id, at }: RecordAttemptArguments,
  weather: Option<Weather>,
  status: ExitStatus,
) -> Result<(), Never> {
  match id {
    1 => {}
    _retry => expected.push(locate()),
  }

  let Ok((asking, answer)) = attempt(id, Duration::from_secs(1), status);
  expected.extend([
    Ok(asking),
    custom(
      WallpaperEffect::ReadWeather(answer),
      WallpaperEvent::Weather(weather),
    ),
  ]);

  match weather {
    Some(observed) => {
      let publish = WallpaperEffect::PublishWeather(observed);
      expected.push(plain(Effect::Custom(publish)));
    }
    None => {}
  }

  expected.push(observation(SUNSET, at, Wanted::default()));

  Ok(())
}

struct RecordAttemptArguments {
  id: u64,
  at: u64,
}

fn weather_tick(event: &Event<WallpaperEvent>) -> Result<Option<u64>, Never> {
  Ok(match event {
    Event::Tick(
      Timer {
        name: "wallpaper weather",
        ..
      },
      elapsed,
    ) => Some(elapsed.as_secs()),
    Event::Tick(..)
    | Event::Opened
    | Event::Modified(_)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping
    | Event::Custom(_) => None,
  })
}

fn weather_delay(effect: &Effect<WallpaperEffect>) -> Result<Option<u64>, Never> {
  Ok(match effect {
    Effect::Subscribe(Subscription::Once(Timer {
      name: "wallpaper weather",
      interval,
    })) => Some(interval.as_secs()),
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
  })
}

fn schedule_readings(
  simulation: &mut Simulation<WallpaperEvent, WallpaperEffect>,
  readings: [(u64, Option<&str>); 4],
) -> Result<(), Failure> {
  for (elapsed, selection) in readings {
    let Ok(reading) = scene_reading(elapsed, selection);
    simulation.schedule(
      Duration::from_secs(elapsed),
      Wake::Event(Event::Custom(reading)),
    )?;
  }

  Ok(())
}

#[test]
fn live_scene_changes_retry_and_follow_the_latest_selection() -> Result<(), Failure> {
  let first = Some("/scenes/sea");
  let second = Some("/scenes/forest");
  let Ok(opening) = scene_reading(0, first);
  let Ok((weather, _)) = attempt(1, Duration::from_secs(30), ExitStatus::Success);
  let Ok(light) = sunlight();
  let Ok(script) = [
    plain(Effect::Subscribe(COMPOSITOR)),
    locate(),
    custom(WallpaperEffect::Observe, opening),
    Ok(weather),
    plain(light.clone()),
    scene_change(
      JobId(1),
      SceneAction::Start,
      SceneOutcome::Failed,
      Duration::ZERO,
    ),
    plain(light.clone()),
    scene_change(
      JobId(2),
      SceneAction::Restart,
      SceneOutcome::Applied,
      Duration::from_secs(3),
    ),
    plain(light.clone()),
    scene_change(
      JobId(3),
      SceneAction::Restart,
      SceneOutcome::Applied,
      Duration::ZERO,
    ),
    plain(Effect::Custom(WallpaperEffect::CheckCoverage(Covered::No))),
    plain(light),
    scene_change(
      JobId(4),
      SceneAction::Stop,
      SceneOutcome::Applied,
      Duration::ZERO,
    ),
    plain(Effect::Unsubscribe(COMPOSITOR)),
  ]
  .into_iter()
  .collect::<Result<Vec<_>, Never>>();
  let Ok(mut simulation) = Simulation::new(script, Subscribed::No);

  schedule_readings(
    &mut simulation,
    [(1, first), (3, second), (5, second), (6, None)],
  )?;

  simulation.schedule(
    Duration::from_secs(2),
    Wake::Event(Event::Custom(WallpaperEvent::SceneChanged {
      id: JobId(1),
      outcome: SceneOutcome::Applied,
    })),
  )?;
  simulation.schedule(Duration::from_secs(7), Wake::Stop(Exit::Success))?;

  let input = Input {
    going: Going::KeepGoing,
    pictures: &[],
    rule_directory: None,
  };
  let finished = console_program_runtime::Effect::run(
    execute::<Sun, _>(&input, Limit::Turns(40)),
    &mut simulation,
  )?;

  assert_eq!(finished.exit, Exit::Success);
  simulation.finish()?;

  Ok(())
}

#[test]
fn shutdown_revokes_both_children_and_unsubscribes_each_timer_once() {
  let input = Input {
    going: Going::KeepGoing,
    pictures: &[],
    rule_directory: None,
  };
  let Ok(initial) = Sun::initial_transition(&input, None);
  let Ok(opening) = scene_reading(0, Some("/scenes/sea"));
  let Ok(first) = Sun::transition(initial.state, Event::Custom(opening));
  let Ok(light) = sunlight();
  let visibility = Timer {
    name: "wallpaper visibility",
    interval: Duration::from_secs(5),
  };
  let look = Timer {
    name: "wallpaper look",
    interval: Duration::from_secs(15),
  };
  assert_eq!(
    first.effects,
    [
      Effect::Subscribe(Subscription::Timer(visibility)),
      light,
      Effect::Custom(WallpaperEffect::ChangeScene {
        id: JobId(1),
        action: SceneAction::Start
      }),
      Effect::Subscribe(Subscription::Timer(look)),
    ]
  );
  let Ok(selection) = scene_reading(1, None);
  let Ok(queued) = Sun::transition(first.state, Event::Custom(selection));
  assert!(
    queued
      .effects
      .contains(&Effect::Unsubscribe(Subscription::Timer(visibility)))
  );
  let look = Timer {
    interval: Duration::from_secs(300),
    ..look
  };
  let rain = WallpaperEvent::Weather(Some(Weather::Rain));
  let Ok(observed) = Sun::transition(queued.state, Event::Custom(rain));
  let weather = Timer {
    name: "wallpaper weather",
    interval: Duration::from_secs(1200),
  };
  assert_eq!(
    observed.effects,
    [
      Effect::Custom(WallpaperEffect::PublishWeather(Weather::Rain)),
      Effect::Subscribe(Subscription::Once(weather)),
      Effect::Custom(WallpaperEffect::Observe),
    ]
  );

  let Ok(stopped) = Sun::transition(observed.state, Event::Stopping);
  assert_eq!(
    stopped.effects,
    [
      Effect::Unsubscribe(COMPOSITOR),
      Effect::Unsubscribe(Subscription::Timer(look)),
      Effect::Unsubscribe(Subscription::Once(weather)),
    ]
  );
  let Ok(late) = late_events(look, weather);
  let mut state = stopped.state;

  for event in late {
    let Ok(step) = Sun::transition(state, event);
    assert!(step.effects.is_empty());
    assert_eq!(step.state.weather, Some(Weather::Rain));
    state = step.state;
  }
}

fn late_events(look: Timer, weather: Timer) -> Result<[Event<WallpaperEvent>; 7], Never> {
  let Ok(late) = scene_reading(2, Some("/scenes/forest"));

  Ok([
    Event::Custom(WallpaperEvent::SceneChanged {
      id: JobId(1),
      outcome: SceneOutcome::Applied,
    }),
    Event::Custom(WallpaperEvent::Weather(Some(Weather::Snow))),
    Event::Tick(look, Duration::from_secs(300)),
    Event::Tick(weather, Duration::from_secs(1200)),
    Event::Custom(late),
    Event::Custom(WallpaperEvent::Reconnected),
    Event::Stopping,
  ])
}

#[test]
fn scene_and_forecast_replies_with_the_same_number_are_independent() -> Result<(), Failure> {
  let input = Input {
    going: Going::KeepGoing,
    pictures: &[],
    rule_directory: None,
  };
  let Ok(start) = Sun::initial_transition(&input, None);
  let Ok(sea) = scene_reading(0, Some("/scenes/sea"));
  let Ok(forest) = scene_reading(1, Some("/scenes/forest"));
  let Ok(first) = Sun::transition(start.state, Event::Custom(sea));
  let Ok(queued) = Sun::transition(first.state, Event::Custom(forest));
  let Ok(active) = Sun::transition(
    queued.state,
    Event::Custom(WallpaperEvent::WeatherLocation(AT)),
  );
  let Ok((fetch, answer)) = attempt(1, Duration::ZERO, ExitStatus::Success);
  assert_eq!(active.effects, [fetch.effect]);

  let scenes = [
    (
      Event::Custom(WallpaperEvent::SceneChanged {
        id: JobId(1),
        outcome: SceneOutcome::Applied,
      }),
      vec![Effect::Custom(WallpaperEffect::ChangeScene {
        id: JobId(2),
        action: SceneAction::Restart,
      })],
    ),
    (
      Event::Custom(WallpaperEvent::SceneChanged {
        id: JobId(2),
        outcome: SceneOutcome::Applied,
      }),
      Vec::new(),
    ),
  ];
  let forecast = [
    (
      Event::Replied(answer.clone()),
      vec![Effect::Custom(WallpaperEffect::ReadWeather(answer))],
    ),
    (
      Event::Custom(WallpaperEvent::Weather(None)),
      vec![
        Effect::Subscribe(Subscription::Once(Timer {
          name: "wallpaper weather",
          interval: Duration::from_secs(60),
        })),
        Effect::Custom(WallpaperEffect::Observe),
      ],
    ),
  ];
  let schedules = console_core_state_machine::interleavings(&[&scenes, &forecast], 6)?;
  assert_eq!(schedules.len(), 6);

  for schedule in schedules {
    let mut state = active.state.clone();

    for (event, expected) in schedule {
      let Ok(step) = Sun::transition(state, event);
      assert_eq!(step.effects, expected);
      state = step.state;
    }
  }

  Ok(())
}

#[test]
fn a_hidden_login_stops_an_inherited_scene_and_resumes_only_after_exposure() -> Result<(), Failure>
{
  let input = Input {
    going: Going::KeepGoing,
    pictures: &[],
    rule_directory: None,
  };
  let Ok(start) = Sun::initial_transition(&input, None);
  let mut state = start.state;
  let Ok(mut reading) = scene_observation(0, Some("/scenes/sea"));
  let Ok(light) = sunlight();

  for (covered, expected) in [
    (Covered::Yes, Some((JobId(1), SceneAction::Stop))),
    (Covered::Yes, None),
    (Covered::No, Some((JobId(2), SceneAction::Start))),
    (Covered::Yes, Some((JobId(3), SceneAction::Pause))),
    (Covered::Yes, None),
    (Covered::No, Some((JobId(4), SceneAction::Resume))),
  ] {
    reading.covered = covered;
    let event = Event::Custom(WallpaperEvent::Observed(reading.clone()));
    let Ok(step) = Sun::transition(state, event);
    state = step.state;
    let actions: Vec<_> = step
      .effects
      .iter()
      .flat_map(|effect| match effect {
        Effect::Custom(WallpaperEffect::ChangeScene { id, action }) => Some((*id, *action)),
        _ => None,
      })
      .collect();
    let lighting = step.effects.iter().find(|effect| *effect == &light);
    assert_eq!(
      lighting,
      match covered {
        Covered::Yes => None,
        Covered::No => Some(&light),
      }
    );
    assert_eq!(actions, expected.as_slice());
    match expected {
      Some((id, _)) => {
        let Ok(done) = Sun::transition(
          state,
          Event::Custom(WallpaperEvent::SceneChanged {
            id,
            outcome: SceneOutcome::Applied,
          }),
        );
        state = done.state;
      }
      None => {}
    }
  }

  let Ok(stopped) = Sun::transition(state, Event::Stopping);
  assert!(
    stopped
      .effects
      .contains(&Effect::Unsubscribe(Subscription::Timer(Timer {
        name: "wallpaper visibility",
        interval: Duration::from_secs(5),
      })))
  );
  Ok(())
}
