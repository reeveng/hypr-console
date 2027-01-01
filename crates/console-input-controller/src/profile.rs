//! ProfileState profile the pad is wearing, and the one switch left that really is
//! one.
//!
//! ```text
//! controller-profile router    every button, said as itself, for the daemon
//! controller-profile game      buttons stay a gamepad, for Steam and games
//! controller-profile           print which one is active
//! ```
//!
//! `desktop` and `tabs` are the same file as `router` now and are kept as
//! words for it. There used to be one profile for the desktop and another for
//! while a picker was up, and swapping them destroyed the pad and built a new
//! one on every menu open and close. What a button means with a picker up is
//! decided by `console_input_actions::actions::Table`, so there is one
//! profile and nothing to swap.
//!
//! Two more words went the same way and for a better reason. `keyboard` and
//! `asking` each translated nothing; they were loaded so one program could
//! have the front of the machine to itself while its surface was up, which is
//! a thing a profile cannot promise -- six programs can load one and the last
//! one wins. That is asked of the kernel now, with EVIOCGRAB, by
//! `console_input_focus`, and nothing has to be undone when a program dies
//! because the kernel lets go when the process does.
//!
//! So the pad wears the router from login to shutdown, and the one switch left
//! is leaving for Game Mode and coming back.
//!
//! **The wait is the reason this is a state machine at all.** InputPlumber
//! waits for udev to finish enumerating the controllers before it starts, so
//! at login it is not on the bus yet, and the script this replaced sat in a
//! `sleep 1` loop for up to a minute. A loop with a sleep in it is a decision
//! that can only be observed by waiting for it; a program that asks for a
//! stretch and is told when it has gone by can be handed sixty of them in no
//! time at all. A failed read schedules one retry after a second. The timer
//! expires before the next read, so a slow command has no tick waiting for it.
//!
//! **A machine with no pad is not a machine whose bus is late.** They arrive
//! here looking the same -- nothing answers -- and waiting a minute for the
//! second is right where waiting a minute for the first is a minute of every
//! login spent on a question that was answered before it was asked. So the
//! answer comes in as a word: `--pad` is the machine saying it has one, the
//! binary reads the kernel's own list of devices to decide, and without it
//! this says there is nothing to put a profile on and stops well. A machine
//! that has a pad and a bus that never came still fails, which is the whole
//! reason the two are told apart rather than both forgiven.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;

use console_core_never::Never;
use console_core_words::Words;
pub use console_device_preferences::haptics::Buzz;
use console_device_preferences::{Store, haptics};
use console_input_gamepad::devices::Has;
use console_input_gamepad::front;
use console_input_gamepad::router::{self, PROFILES};

const THE_PROFILE: &str = "the profile";

use console_core_arguments::{CommandLine, Operands, Subcommand};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_program_contract::{Command, Effect, Event, Exit, ExitStatus, Subscription, Timer};

const AGAIN: Timer = Timer {
  name: "the bus",
  interval: Duration::from_secs(1),
};

const MOST: u32 = 60;

const GAME: &str = "game.yaml";

const NO_PAD: &str = "this machine has no pad, so there is nothing to put a profile on";

pub const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "controller-profile",
  about: "the profile the pad wears, or which one it is wearing when none is named",
  flags: &[],
  operands: Operands::None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum ProfileName {
  #[words(
    word = "router",
    about = "every button, said as itself, for the daemon"
  )]
  Router,
  #[words(
    word = "desktop",
    about = "the router, by the word the desktop used to have"
  )]
  Desktop,
  #[words(word = "tabs", about = "the router, by the word a picker used to have")]
  Tabs,
  #[words(word = "game", about = "buttons stay a gamepad, for Steam and games")]
  Game,
}

impl Subcommand for ProfileName {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(ProfileName::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    ProfileName::about(self)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileState {
  Router(Buzz),
  Game(Buzz),
  Attempt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
  pub profile: ProfileState,
  pub pad: Has,
}

impl Switch {
  #[must_use = "read touchpad feedback once when switching a connected pad"]
  pub fn of<S: Store>(
    line: &CommandLine<ProfileName>,
    pad: Has,
  ) -> impl console_operating_system_atomic_writes::Effect<Switch, Never, S> {
    use console_operating_system_atomic_writes::Effect;

    let Ok(named) = line.subcommand();
    move |store: &mut S| {
      let settings = match (pad, named) {
        (Has::Yes, Some(_)) => {
          let Ok(snapshot) = console_device_preferences::snapshot().run(store);
          snapshot
        }
        (Has::No, Some(_) | None) | (Has::Yes, None) => {
          console_device_preferences::Profile::default()
        }
      };
      let Ok(profile) = ProfileState::of(named, &settings);

      Ok(Switch { profile, pad })
    }
  }
}

impl ProfileState {
  pub fn of(
    named: Option<ProfileName>,
    settings: &console_device_preferences::Profile,
  ) -> Result<Self, Never> {
    Ok(match named {
      None => ProfileState::Attempt,
      Some(ProfileName::Router | ProfileName::Desktop | ProfileName::Tabs) => {
        let Ok(buzz) = haptics::ROUTER.resolve(settings);
        ProfileState::Router(buzz)
      }
      Some(ProfileName::Game) => {
        let Ok(buzz) = haptics::GAME.resolve(settings);
        ProfileState::Game(buzz)
      }
    })
  }

  pub fn file(&self) -> Result<Option<String>, Never> {
    Ok(match self {
      ProfileState::Router(_) => Some(format!("{PROFILES}{}", router::FILE)),
      ProfileState::Game(_) => Some(format!("{PROFILES}{GAME}")),
      ProfileState::Attempt => None,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileEffect {
  Buzzing(Buzz),
}

impl EffectDependencies for ProfileEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Buzzing(_) => &[Service::Input],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Initial,
  Waiting,
  RetryScheduled,
  Loading,
  Sender,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
  pub subscriptions: ProfileState,
  pub pad: Has,
  pub step: Step,
  pub tried: u32,
}

pub struct Profile;

#[doc = "Owner = the profile switch owns the pending profile and retry count"]
#[doc = "Lifetime = 1 turn per profile event"]
#[doc = "Cost = 1 retry timer per failed lookup"]
#[doc = "Failure = stop on failure or retry exhaustion"]
#[doc = "Recovery = retry lookup when the scheduled timer fires"]
#[doc = "Late events = ignore timer ticks outside the retry phase"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by runtime -> none"]
#[doc = "Authorize Custom by runtime -> none"]
#[doc = "Authorize Modified by runtime -> none"]
#[doc = "Authorize Opened by profile driver -> Run, Print, Stop, Custom"]
#[doc = "Authorize Replied by command runner -> Print, Stop, Run, Subscribe"]
#[doc = "Authorize Stopping by runtime -> none"]
#[doc = "Authorize Tick by retry timer -> Run, Stop"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Notify, Prompt, Spawn, Stream, Unsubscribe, Write"]
impl MultiEffectMachine for Profile {
  type Input = Switch;
  type State = Attempt;
  type Request = Event<console_core_never::Never>;
  type Effect = Effect<ProfileEffect>;

  fn initialize(
    switch: &Switch,
    _previous: Option<Attempt>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Attempt, Never> {
    Ok(Attempt {
      subscriptions: switch.profile.clone(),
      pad: switch.pad,
      step: Step::Initial,
      tried: 0,
    })
  }

  fn handle(
    state: Attempt,
    event: Event<console_core_never::Never>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Attempt, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

fn decide(
  state: &Attempt,
  event: &Event<console_core_never::Never>,
) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  let Ok(turn) = match (state.pad, &state.subscriptions, event) {
    (
      Has::No,
      ProfileState::Attempt | ProfileState::Router(_) | ProfileState::Game(_),
      Event::Opened,
    ) => Transition::new(
      state.clone(),
      vec![
        Effect::Print(NO_PAD.to_string()),
        Effect::Stop(Exit::Success),
      ],
    ),

    (Has::Yes, ProfileState::Attempt, Event::Opened) => {
      let Ok(reading) = reading();

      Transition::new(
        Attempt {
          step: Step::Sender,
          ..state.clone()
        },
        vec![Effect::Run(reading)],
      )
    }

    (Has::Yes, ProfileState::Router(buzz) | ProfileState::Game(buzz), Event::Opened) => {
      let Ok(reading) = reading();

      Transition::new(
        Attempt {
          step: Step::Waiting,
          ..state.clone()
        },
        vec![
          Effect::Custom(ProfileEffect::Buzzing(*buzz)),
          Effect::Run(reading),
        ],
      )
    }

    (_, _, Event::Replied(answer)) => on_exit(state, &answer.status, &answer.output),

    (
      _,
      _,
      Event::Tick(_, _)
      | Event::Modified(_)
      | Event::Written(_)
      | Event::Chosen(_)
      | Event::Stopping
      | Event::Custom(_),
    ) => decide_rest(state, event),
  };

  Ok(turn)
}

fn decide_rest(
  state: &Attempt,
  event: &Event<console_core_never::Never>,
) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  match event {
    Event::Tick(AGAIN, _) => match state.step {
      Step::RetryScheduled => tried(state),
      Step::Initial | Step::Waiting | Step::Loading | Step::Sender => {
        Transition::without_effects(state.clone())
      }
    },
    Event::Modified(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Tick(_, _)
    | Event::Stopping
    | Event::Custom(_)
    | Event::Opened
    | Event::Replied(_) => Transition::without_effects(state.clone()),
  }
}

fn on_exit(
  state: &Attempt,
  went: &ExitStatus,
  said: &str,
) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  match state.step {
    Step::Waiting => waiting_exit(state, went),
    Step::Loading => loading_exit(state, went),
    Step::Sender => sender_exit(state, went, said),
    Step::Initial | Step::RetryScheduled => Transition::without_effects(state.clone()),
  }
}

fn waiting_exit(
  state: &Attempt,
  went: &ExitStatus,
) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  match went {
    ExitStatus::Failure(_) | ExitStatus::Interrupt => Transition::new(
      Attempt {
        step: Step::RetryScheduled,
        ..state.clone()
      },
      vec![Effect::Subscribe(Subscription::Once(AGAIN))],
    ),
    ExitStatus::Success => waiting_loaded(state),
  }
}

fn waiting_loaded(state: &Attempt) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  let Ok(file) = state.subscriptions.file();

  match file {
    Some(file_2) => {
      let Ok(loading) = loading(&file_2);

      Transition::new(
        Attempt {
          step: Step::Loading,
          ..state.clone()
        },
        vec![Effect::Run(loading)],
      )
    }
    None => Transition::new(state.clone(), vec![Effect::Stop(Exit::Success)]),
  }
}

fn loading_exit(
  state: &Attempt,
  went: &ExitStatus,
) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  match went {
    ExitStatus::Success => Transition::new(state.clone(), vec![Effect::Stop(Exit::Success)]),
    ExitStatus::Failure(_) | ExitStatus::Interrupt => loading_failed(state),
  }
}

fn loading_failed(state: &Attempt) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  let Ok(file) = state.subscriptions.file();
  let named = match file {
    Some(named) => named,
    None => THE_PROFILE.to_string(),
  };

  Transition::new(
    state.clone(),
    vec![Effect::Stop(Exit::Failure(format!(
      "{named} would not load"
    )))],
  )
}

fn sender_exit(
  state: &Attempt,
  went: &ExitStatus,
  said: &str,
) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  match went {
    ExitStatus::Success => sender_named(state, said),
    ExitStatus::Failure(_) | ExitStatus::Interrupt => Transition::new(
      state.clone(),
      vec![Effect::Stop(Exit::Failure(
        "InputPlumber is not on the bus, so nothing can say which profile is on".to_string(),
      ))],
    ),
  }
}

fn sender_named(
  state: &Attempt,
  said: &str,
) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  let Ok(named) = parse_profile_name(said);

  Transition::new(
    state.clone(),
    vec![
      Effect::Print(match named {
        Some(named_2) => named_2,
        None => String::new(),
      }),
      Effect::Stop(Exit::Success),
    ],
  )
}

fn tried(state: &Attempt) -> Result<Transition<Attempt, Effect<ProfileEffect>>, Never> {
  let tried = state.tried.within_limits_add(1);

  match ::core::cmp::PartialOrd::partial_cmp(&(tried), &(MOST)) {
    Some(::core::cmp::Ordering::Less) => {
      let Ok(reading) = reading();

      Transition::new(
        Attempt {
          step: Step::Waiting,
          tried,
          ..state.clone()
        },
        vec![Effect::Run(reading)],
      )
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
      Transition::new(
        Attempt {
          tried,
          ..state.clone()
        },
        vec![Effect::Stop(Exit::Failure(
          "InputPlumber never appeared on the bus".to_string(),
        ))],
      )
    }
  }
}

fn reading() -> Result<Command, Never> {
  front::profile_name()
}

fn loading(file: &str) -> Result<Command, Never> {
  front::load_profile(file)
}

pub fn parse_profile_name(said: &str) -> Result<Option<String>, Never> {
  let Ok(quoted) = front::quoted_string(said);

  Ok(quoted.map(str::to_owned))
}

#[cfg(test)]
mod tests {
  use std::path::{Path, PathBuf};

  use console_core_state_machine::run;
  use console_device_preferences::{Setting, Unread};
  use console_program_contract::Answer;

  use super::*;
  use console_core_arguments::{Reason, ValidationError, read_with};

  #[derive(Default)]
  struct Defaults {
    text: String,
    reads: u32,
  }

  impl Store for Defaults {
    fn path(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(Some(PathBuf::from("defaults")))
    }

    fn read(&mut self, _: &Path) -> Result<String, Unread> {
      self.reads = self.reads.within_limits_add(1);
      Ok(self.text.clone())
    }

    fn set(&mut self, _: &Path, setting: Setting<'_>) -> Result<(), Never> {
      let Ok(updated) = console_device_preferences::with_setting(&self.text, setting);
      self.text = updated;
      Ok(())
    }
  }

  fn switch(words: &[&str], pad: Has) -> Result<Switch, ValidationError> {
    switch_with(words, pad, &mut Defaults::default())
  }

  fn switch_with(
    words: &[&str],
    pad: Has,
    defaults: &mut Defaults,
  ) -> Result<Switch, ValidationError> {
    use console_operating_system_atomic_writes::Effect;

    let read = read_with::<ProfileName, &str>(&COMMAND, words);
    let line = read?;
    let Ok(switched) = Switch::of(&line, pad).run(defaults);

    Ok(switched)
  }

  fn answered_with(went: ExitStatus, said: &str) -> Result<Event<Never>, Never> {
    let Ok(reading) = reading();

    Ok(Event::Replied(Answer {
      job: None,
      command: reading,
      output: said.to_string(),
      error_output: String::new(),
      status: went,
    }))
  }

  #[test]
  fn the_desktops_word_and_the_router_are_the_same_file() -> Result<(), ValidationError> {
    let desktop = switch(&["desktop"], Has::Yes)?;
    let tabs = switch(&["tabs"], Has::Yes)?;
    let router = switch(&["router"], Has::Yes)?;

    assert_eq!(desktop.profile, ProfileState::Router(Buzz::Off));
    assert_eq!(tabs.profile, desktop.profile);
    assert_eq!(router.profile, desktop.profile);

    Ok(())
  }

  #[test]
  fn switching_reads_the_selected_preference_once_and_honours_router_aliases()
  -> Result<(), ValidationError> {
    use console_operating_system_atomic_writes::Effect;

    let mut defaults = Defaults::default();
    let _query = switch_with(&[], Has::Yes, &mut defaults)?;
    let _absent = switch_with(&["game"], Has::No, &mut defaults)?;
    assert_eq!(defaults.reads, 0);
    let Ok(()) = haptics::ROUTER.choose(Buzz::On).run(&mut defaults);
    let Ok(()) = haptics::GAME.choose(Buzz::Off).run(&mut defaults);

    for (word, expected) in [
      ("router", Buzz::On),
      ("desktop", Buzz::On),
      ("tabs", Buzz::On),
      ("game", Buzz::Off),
    ] {
      let switch = switch_with(&[word], Has::Yes, &mut defaults)?;
      let Ok(turn) = run::<Profile>(&switch, &[Event::Opened]);
      let Ok(effects) = turn.on(0);
      assert_eq!(
        effects.and_then(|all| all.first()),
        Some(&console_program_contract::Effect::Custom(
          ProfileEffect::Buzzing(expected)
        ))
      );
    }

    assert_eq!(defaults.reads, 4);
    let Ok(()) = haptics::GAME.choose(Buzz::On).run(&mut defaults);
    let game = switch_with(&["game"], Has::Yes, &mut defaults)?;
    assert_eq!(game.profile, ProfileState::Game(Buzz::On));
    Ok(())
  }

  #[test]
  fn malformed_feedback_falls_back_per_profile() -> Result<(), ValidationError> {
    let mut defaults = Defaults {
      text: "controller-router-haptics=true\ncontroller-game-haptics=false".to_owned(),
      ..Defaults::default()
    };
    let desktop = switch_with(&["router"], Has::Yes, &mut defaults)?;
    let game = switch_with(&["game"], Has::Yes, &mut defaults)?;
    assert_eq!(desktop.profile, ProfileState::Router(Buzz::Off));
    assert_eq!(game.profile, ProfileState::Game(Buzz::On));
    Ok(())
  }

  #[test]
  fn the_buzz_is_off_for_the_desktop_and_on_for_a_game() -> Result<(), ValidationError> {
    let router = switch(&["router"], Has::Yes)?;
    let playing = switch(&["game"], Has::Yes)?;
    let Ok(said) = run::<Profile>(&router, &[Event::Opened]);
    let Ok(game) = run::<Profile>(&playing, &[Event::Opened]);
    let Ok(first) = said.on(0);
    let Ok(began) = game.on(0);

    assert_eq!(
      first.and_then(|effects| effects.first()),
      Some(&Effect::Custom(ProfileEffect::Buzzing(Buzz::Off)))
    );
    assert_eq!(
      began.and_then(|effects| effects.first()),
      Some(&Effect::Custom(ProfileEffect::Buzzing(Buzz::On)))
    );

    Ok(())
  }

  #[test]
  fn the_wait_for_the_bus_ends_the_moment_it_answers() -> Result<(), ValidationError> {
    let Ok(refused) = answered_with(ExitStatus::Failure(Some(1)), "");
    let Ok(answered) = answered_with(ExitStatus::Success, "s \"router\"");
    let mut words = vec![Event::Opened, refused.clone()];

    for _ in 0..40 {
      words.push(Event::Tick(AGAIN, Duration::ZERO));
      words.push(refused.clone());
    }

    words.push(Event::Tick(AGAIN, Duration::ZERO));
    words.push(answered);

    let router = switch(&["router"], Has::Yes)?;
    let Ok(said) = run::<Profile>(&router, &words);
    let Ok(effects) = said.effects();
    let Ok(loading) = loading("/etc/inputplumber/profiles/router.yaml");

    assert_eq!(effects.last(), Some(&Effect::Run(loading)));

    Ok(())
  }

  #[test]
  fn a_bus_that_never_appears_is_said_out_loud_rather_than_waited_on_for_ever()
  -> Result<(), ValidationError> {
    let Ok(refused) = answered_with(ExitStatus::Failure(Some(1)), "");
    let mut words = vec![Event::Opened, refused.clone()];

    for _ in 1..MOST {
      words.push(Event::Tick(AGAIN, Duration::ZERO));
      words.push(refused.clone());
    }

    words.push(Event::Tick(AGAIN, Duration::ZERO));

    let router = switch(&["router"], Has::Yes)?;
    let Ok(said) = run::<Profile>(&router, &words);
    let Ok(effects) = said.effects();

    assert_eq!(said.state.tried, MOST);
    assert_eq!(
      effects.last(),
      Some(&Effect::Stop(Exit::Failure(
        "InputPlumber never appeared on the bus".to_string()
      )))
    );

    Ok(())
  }

  #[test]
  fn asking_which_profile_is_on_prints_the_name_out_of_what_the_bus_said()
  -> Result<(), ValidationError> {
    let pad = switch(&[], Has::Yes)?;
    let Ok(answered) = answered_with(ExitStatus::Success, "s \"router\"\n");
    let Ok(said) = run::<Profile>(&pad, &[Event::Opened, answered]);

    assert_eq!(
      said.on(1),
      Ok(Some(
        [
          Effect::Print("router".to_string()),
          Effect::Stop(Exit::Success)
        ]
        .as_slice()
      ))
    );

    Ok(())
  }

  #[test]
  fn the_machines_own_word_is_not_the_word_the_person_typed() -> Result<(), ValidationError> {
    let nothing = switch(&[], Has::Yes)?;
    let router = switch(&["router"], Has::Yes)?;

    assert_eq!(nothing.profile, ProfileState::Attempt);
    assert_eq!(router.profile, ProfileState::Router(Buzz::Off));

    Ok(())
  }

  #[test]
  fn a_machine_with_no_pad_says_so_rather_than_waiting_out_the_whole_minute()
  -> Result<(), ValidationError> {
    let router = switch(&["router"], Has::No)?;
    let Ok(said) = run::<Profile>(&router, &[Event::Opened]);

    assert_eq!(
      said.on(0),
      Ok(Some(
        [
          Effect::Print(NO_PAD.to_string()),
          Effect::Stop(Exit::Success)
        ]
        .as_slice()
      ))
    );

    Ok(())
  }

  #[test]
  fn a_machine_with_no_pad_asks_the_bus_nothing_and_waits_for_no_round()
  -> Result<(), ValidationError> {
    let router = switch(&["router"], Has::No)?;
    let Ok(said) = run::<Profile>(&router, &[Event::Opened]);
    let Ok(effects) = said.effects();

    assert_eq!(said.initialized, Vec::new());
    assert_eq!(
      effects,
      [
        Effect::Print(NO_PAD.to_string()),
        Effect::Stop(Exit::Success)
      ]
    );

    Ok(())
  }

  #[test]
  fn a_word_this_program_does_not_know_is_refused_with_the_usage() {
    let keyboard = switch(&["keyboard"], Has::Yes);

    assert_eq!(
      keyboard.map_err(|refusal| refusal.reason),
      Err(Reason::NoSuchSubcommand("keyboard".to_string()))
    );
  }

  #[test]
  fn only_a_failed_read_while_switching_profiles_schedules_a_retry() -> Result<(), ValidationError>
  {
    let pad = switch(&[], Has::Yes)?;
    let game = switch(&["game"], Has::Yes)?;
    let Ok(refused) = answered_with(ExitStatus::Failure(Some(1)), "");
    let tick = Event::Tick(AGAIN, Duration::from_secs(1));
    let unrelated = Event::Tick(
      Timer {
        name: "other",
        ..AGAIN
      },
      Duration::from_secs(1),
    );

    let Ok(asking) = run::<Profile>(&pad, &[Event::Opened, refused.clone()]);
    let Ok(loading) = run::<Profile>(
      &game,
      &[
        Event::Opened,
        tick.clone(),
        refused.clone(),
        refused,
        unrelated,
        tick.clone(),
        tick,
      ],
    );

    assert!(asking.initialized.is_empty());
    assert!(loading.initialized.is_empty());
    assert!(matches!(
      asking.on(1),
      Ok(Some([Effect::Stop(Exit::Failure(_))]))
    ));
    assert_eq!(loading.on(1), Ok(Some([].as_slice())));
    assert_eq!(
      loading.on(2),
      Ok(Some(
        [Effect::Subscribe(Subscription::Once(AGAIN))].as_slice()
      ))
    );
    assert_eq!(loading.on(3), Ok(Some([].as_slice())));
    assert_eq!(loading.on(4), Ok(Some([].as_slice())));
    assert!(matches!(loading.on(5), Ok(Some([Effect::Run(_)]))));
    assert_eq!(loading.on(6), Ok(Some([].as_slice())));

    Ok(())
  }
}
