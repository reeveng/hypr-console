//! Taking back what `console save` committed on the device.
//!
//! The loop on the machine itself is to edit the live file, try it, and run
//! `console save`, which commits. This is the other end of that: the same
//! commits arrive here and the tests run against them.
//!
//! A rebase onto commits from somewhere else is the one operation here that can
//! lose work that was never pushed anywhere, so a tree with anything
//! uncommitted in it is refused rather than stashed. Refusing is the only
//! answer that cannot be wrong.

use console_device_external_programs::Program;
use console_core_never::Never;
use console_core_state_machine::{EffectCollector, MultiEffectMachine, Transition};
use console_program_contract::{Command, Effect, Event, Exit, ExitStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pulling {
  Initial(Named),
  Querying(String),
  Fetching(String),
  Rebasing,
  Logging,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
  Device(String),
  Nowhere,
}

impl Named {
  pub fn of(said: Option<&str>) -> Result<Self, Never> {
    Ok(match said {
      Some(host) => match host.len() {
        0 => Named::Nowhere,
        1.. => Named::Device(host.to_string()),
      },
      None => Named::Nowhere,
    })
  }
}

pub struct Pull;

#[doc = "Owner = the pull run owns the selected remote and checkout"]
#[doc = "Lifetime = 1 turn per command reply"]
#[doc = "Cost = 1 command per step"]
#[doc = "Failure = stop on missing device or command failure"]
#[doc = "Recovery = recheck the checkout on the next pull"]
#[doc = "Late events = ignore replies outside the pending step"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by runtime -> none"]
#[doc = "Authorize Custom by runtime -> none"]
#[doc = "Authorize Modified by runtime -> none"]
#[doc = "Authorize Opened by pull driver -> Run, Stop"]
#[doc = "Authorize Replied by command runner -> Run, Print, Stop"]
#[doc = "Authorize Stopping by runtime -> none"]
#[doc = "Authorize Tick by runtime -> none"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Custom, Fork, Interrupt, Notify, Prompt, Spawn, Stream, Subscribe, Unsubscribe, Write"]
impl MultiEffectMachine for Pull {
  type Input = Named;
  type State = Pulling;
  type Request = Event<console_core_never::Never>;
  type Effect = Effect<console_core_never::Never>;

  fn initialize(
    named: &Named,
    _previous: Option<Pulling>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Pulling, Never> {
    let Ok(opening) = initial(named);

    opening.offered(effects)
  }

  fn handle(
    state: Pulling,
    event: Event<console_core_never::Never>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Pulling, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

fn initial(
  named: &Named,
) -> Result<Transition<Pulling, Effect<console_core_never::Never>>, Never> {
  let Ok(opening) = Transition::without_effects(Pulling::Initial(named.clone()));

  Ok(opening)
}

fn decide(
  state: &Pulling,
  event: &Event<console_core_never::Never>,
) -> Result<Transition<Pulling, Effect<console_core_never::Never>>, Never> {
  match (state, event) {
    (Pulling::Initial(Named::Nowhere), Event::Opened) => {
      let Ok(turn) = Transition::new(
        state.clone(),
        vec![Effect::Stop(Exit::Failure(
          "CONSOLE_HOST is not set, so there is no device to talk to. Set it to the \
                 device, as in CONSOLE_HOST=root@handheld."
            .to_string(),
        ))],
      );
      Ok(turn)
    }
    (Pulling::Initial(Named::Device(host)), Event::Opened) => {
      let Ok(turn) = {
        let Ok(asking) = Command::external(Program::Git, &["status", "--porcelain"]);

        Transition::new(Pulling::Querying(host.clone()), vec![Effect::Run(asking)])
      };
      Ok(turn)
    }
    split_rest => decide_continued(split_rest.0, split_rest.1),
  }
}

fn decide_continued(
  state: &Pulling,
  event: &Event<console_core_never::Never>,
) -> Result<Transition<Pulling, Effect<console_core_never::Never>>, Never> {
  match (state, event) {
    (Pulling::Querying(host), Event::Replied(answer)) => {
      let Ok(turn) = match answer.output.trim().as_bytes() {
        [] => {
          let Ok(fetching) = fetching(host);

          Transition::new(Pulling::Fetching(host.clone()), vec![Effect::Run(fetching)])
        }
        [_, ..] => Transition::new(
          state.clone(),
          vec![
            Effect::Print(answer.output.trim_end().to_string()),
            Effect::Stop(Exit::Failure(
              "there are changes here that are not committed; commit or drop them".to_string(),
            )),
          ],
        ),
      };
      Ok(turn)
    }
    split_rest => decide_continued_2(split_rest.0, split_rest.1),
  }
}

fn decide_continued_2(
  state: &Pulling,
  event: &Event<console_core_never::Never>,
) -> Result<Transition<Pulling, Effect<console_core_never::Never>>, Never> {
  match (state, event) {
    (Pulling::Fetching(_), Event::Replied(answer)) => {
      let Ok(turn) = match answer.status {
        ExitStatus::Success => {
          let Ok(rebasing) = Command::external(Program::Git, &["rebase", "FETCH_HEAD"]);

          Transition::new(Pulling::Rebasing, vec![Effect::Run(rebasing)])
        }
        ExitStatus::Failure(_) | ExitStatus::Interrupt => {
          stopped(state, "the device would not say what it has")
        }
      };
      Ok(turn)
    }
    split_rest => decide_continued_3(split_rest.0, split_rest.1),
  }
}

fn decide_continued_3(
  state: &Pulling,
  event: &Event<console_core_never::Never>,
) -> Result<Transition<Pulling, Effect<console_core_never::Never>>, Never> {
  match (state, event) {
    (Pulling::Rebasing, Event::Replied(answer)) => {
      let Ok(turn) = match answer.status {
        ExitStatus::Success => {
          let Ok(telling) = Command::external(Program::Git, &["log", "--oneline", "-5"]);

          Transition::new(Pulling::Logging, vec![Effect::Run(telling)])
        }
        ExitStatus::Failure(_) | ExitStatus::Interrupt => {
          stopped(state, "what the device committed would not go on top")
        }
      };
      Ok(turn)
    }
    (Pulling::Logging, Event::Replied(answer)) => {
      let Ok(turn) = Transition::new(
        state.clone(),
        vec![
          Effect::Print(answer.output.trim_end().to_string()),
          Effect::Stop(Exit::Success),
        ],
      );
      Ok(turn)
    }
    split_rest => decide_continued_4(split_rest.0, split_rest.1),
  }
}

fn decide_continued_4(
  state: &Pulling,
  event: &Event<console_core_never::Never>,
) -> Result<Transition<Pulling, Effect<console_core_never::Never>>, Never> {
  match (state, event) {
    (_, _) => {
      let Ok(turn) = Transition::without_effects(state.clone());
      Ok(turn)
    }
  }
}

pub fn fetching(host: &str) -> Result<Command, Never> {
  Command::external(
    Program::Git,
    &["fetch", &format!("ssh://{host}/etc/console"), "master"],
  )
}

fn stopped(state: &Pulling, why: &str) -> Result<Transition<Pulling, Effect<Never>>, Never> {
  Transition::new(
    state.clone(),
    vec![Effect::Stop(Exit::Failure(why.to_string()))],
  )
}

#[cfg(test)]
mod tests {
  use console_core_iteration::reject::*;
  use console_core_state_machine::run;
  use console_program_contract::Answer;

  use super::*;

  fn reply(ran: Command, said: &str, went: ExitStatus) -> Result<Event<Never>, Never> {
    Ok(Event::Replied(Answer {
      job: None,
      command: ran,
      output: said.to_string(),
      error_output: String::new(),
      status: went,
    }))
  }

  fn status(said: &str) -> Result<Event<Never>, Never> {
    let Ok(runs) = Command::external(Program::Git, &["status", "--porcelain"]);

    reply(runs, said, ExitStatus::Success)
  }

  fn well(said: &str) -> Result<Event<Never>, Never> {
    let Ok(runs) = Command::external(Program::Git, &["log"]);

    reply(runs, said, ExitStatus::Success)
  }

  #[test]
  fn a_machine_that_names_no_device_is_told_so_and_asks_git_nothing() {
    let Ok(said) = run::<Pull>(&Named::Nowhere, &[Event::Opened]);
    let Ok(effects) = said.effects();

    assert!(
      effects
        .iter()
        .all(|effect| !matches!(effect, Effect::Run(_))),
      "it reached for git without a device to pull from"
    );
  }

  #[test]
  fn a_tree_with_uncommitted_work_in_it_is_refused_before_anything_is_fetched() {
    let Ok(arguments) = Named::of(Some("root@handheld"));
    let Ok(dirty) = status(" M crates/console-panel-user-interface/src/panel.rs\n");
    let Ok(said) = run::<Pull>(&arguments, &[Event::Opened, dirty]);

    let Ok(effects) = said.effects();

    assert_eq!(
      effects
        .iter()
        .reject(|effect| !matches!(effect, Effect::Run(_)))
        .count(),
      1,
      "it fetched over a tree that had work in it"
    );
    assert!(matches!(
      effects.last(),
      Some(Effect::Stop(Exit::Failure(_)))
    ));
  }

  #[test]
  fn a_clean_tree_fetches_from_the_device_and_rebases_onto_what_came() {
    let Ok(arguments) = Named::of(Some("root@handheld"));
    let Ok(clean) = status("");
    let Ok(fetched) = well("");
    let Ok(rebased) = well("");
    let Ok(logged) = well("cfeddd3 panels: a clause, and a second clause\n");
    let Ok(said) = run::<Pull>(
      &arguments,
      &[Event::Opened, clean, fetched, rebased, logged],
    );

    let Ok(fetching) = fetching("root@handheld");
    let Ok(rebasing) = Command::external(Program::Git, &["rebase", "FETCH_HEAD"]);

    assert_eq!(said.on(1), Ok(Some([Effect::Run(fetching)].as_slice())));
    assert_eq!(said.on(2), Ok(Some([Effect::Run(rebasing)].as_slice())));
    assert_eq!(
      said.on(4),
      Ok(Some(
        [
          Effect::Print("cfeddd3 panels: a clause, and a second clause".to_string()),
          Effect::Stop(Exit::Success),
        ]
        .as_slice()
      ))
    );
  }

  #[test]
  fn a_rebase_that_would_not_go_on_top_stops_rather_than_carrying_on() {
    let Ok(arguments) = Named::of(Some("root@handheld"));
    let Ok(rebase) = Command::external(Program::Git, &["rebase"]);
    let Ok(clean) = status("");
    let Ok(fetched) = well("");
    let Ok(refused) = reply(rebase, "", ExitStatus::Failure(Some(1)));
    let Ok(said) = run::<Pull>(&arguments, &[Event::Opened, clean, fetched, refused]);

    let Ok(effects) = said.effects();

    assert!(matches!(
      effects.last(),
      Some(Effect::Stop(Exit::Failure(_)))
    ));
  }

  #[test]
  fn the_device_is_read_from_the_environment_and_an_empty_one_is_no_device() {
    let Ok(device) = Named::of(Some("root@handheld"));
    let Ok(empty) = Named::of(Some(""));
    let Ok(unset) = Named::of(None);

    assert_eq!(device, Named::Device("root@handheld".to_string()));
    assert_eq!(empty, Named::Nowhere);
    assert_eq!(unset, Named::Nowhere);
  }
}
