//! Putting this checkout on the device and bringing the machine to match it.
//!
//! The device's `/etc/console` is a git repository and this pushes into it, so
//! the history of what the desktop is made of stays one history whether a
//! change was made here or made there and saved. Everything after the push is
//! the machine's own `console` doing what it always does.
//!
//! ## The tree a deploy is asked of
//!
//! What reaches the device is the history, so what `just ready` is asked of
//! has to be a commit and nothing beside it. That used to be the checkout this
//! runs in, refused whenever anything in it was uncommitted -- and several
//! sessions share that checkout, so it was refused most of the time, and the
//! way out was a clone made by hand somewhere no one was working. A clone made
//! by hand is a clone made cold: no `target` to build on, and no record of the
//! last tree that passed, because that lives in the clone's own git directory
//! and went with it. Every deploy out of one paid for the whole workspace, and
//! the one the documentation suggested was made under `/tmp`, which on the
//! laptop this runs on is memory and ran out in the middle of a build.
//!
//! So the clone is this program's own and it stays: a worktree at
//! `console-deploy.tree` in the git common directory, beside the lock and the
//! record of what passed, placed on the commit being sent at the start of
//! every deploy and cleared of everything but what git ignores. The `target`
//! inside it is warm from the last deploy, and a worktree shares the common
//! directory, so the tree that last passed is the one this checkout's own
//! `just ready` narrows from as well. Everything from the gate to the checks
//! after the apply runs inside it, which is the promise worth holding: no word
//! of the checkout people are working in is built, tested or sent. What is
//! uncommitted there is named, so somebody who forgot to commit is told, and
//! left where it is.
//!
//! The tree is still asked again at the last moment it could change anything,
//! and its commit compared with the one placed. Nobody works in it, so what is
//! asked now is whether the gate wrote into the tree it was passing.
//!
//! ## What is asked before anything is spent
//!
//! The apply this ends in builds the whole desktop on the device's disk, which
//! is the disk the games are on, so the first question is whether there is room
//! for it -- asked before `just ready` spends its minutes here, because a
//! refusal that arrives after the push is a device holding a checkout nothing
//! has applied. `console room` is the engine's own arithmetic and the answer is
//! the device's own sentence, watched rather than captured, so there is one
//! policy in one place. An engine older than the question is not a device
//! without room: it says so with its own code and the deploy carries on.
//!
//! The device builds with its own toolchain, from pacman, and this one is what
//! `just ready` passed with. A device behind it can fail halfway through the
//! apply on a feature or a lint this machine took for granted, so its `cargo
//! --version` is asked beside the room and a device that is older stops the
//! deploy before anything is spent. `Cargo.lock` needs no such question: it
//! travels in the history, so the crates are the same on both machines. An
//! answer that does not read as a version is said and not held against it.
//!
//! ## The lock
//!
//! Several sessions share this working tree and none of them can see what the
//! others are doing. `mkdir` is the lock because it is the one filesystem
//! operation that is atomic and says whether it was you who made it. It lives
//! under the git common directory rather than in the working tree, because a
//! lock that makes the tree dirty is a lock that fails the check it exists to
//! protect -- and asked for rather than spelled, because in a worktree `.git`
//! is a file and a lock under a file could never be taken.
//!
//! Held for `--check` as well as for a deploy: a check asks the device what it
//! looks like, and halfway through someone else's apply there is no answer to
//! that worth reading.
//!
//! A lock whose process is gone was left behind by a deploy that was killed,
//! and taking it over is right -- but only where this is the machine that made
//! it, because a pid from somewhere else says nothing about what is running
//! here. The shell this was ported from released the lock from a signal trap.
//! This does not: the loop drops it on the way out, and a run killed harder
//! than that leaves a lock the next run takes over by the rule above. What was
//! a trap is now the ordinary path.
//!
//! ## Who is asked
//!
//! `--yes` means a person already said so. Without it the question goes to the
//! device, as a card on the screen of whoever is holding it, because that is
//! whose machine is about to change and whose screen the checks take over for
//! several minutes. A device that has no card to raise yet -- the first deploy
//! carrying one -- says so and the question falls back to this terminal.
//!
//! `--untested` sends the tree without `just ready` in front of it and without
//! the checks behind it. The gate is the default because a deploy nobody
//! thought about should still have passed it; this is for the person who has
//! thought about it and is waiting on minutes of tests for a change they can
//! see. What it does not skip is the tree being placed, the toolchain and the
//! room on the device, which are seconds and are the ones that fail halfway
//! through an apply.

use console_core_computer_concepts::Equality;
use std::path::{Path, PathBuf};

use console_core_arguments::{CommandLine, Flag, NoSubcommand, Operands, Presence, Takes};
use console_device_external_programs::Program;
use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_program_contract::{Choice, Command, Effect, Event, Exit, ExitStatus, Prompt};
use console_session::reaching;

use console_deployment_device_name::HOST;

pub const TREE: &str = console_repository::DEVICE_ROOT;

pub const LOCK: &str = "console-deploy.lock";

pub const DEPLOY_TREE: &str = "console-deploy.tree";

pub const CHECK: Flag = Flag {
  spelling: "--check",
  takes: Takes::None,
  about: "ask the device what this would change, and send nothing",
};

pub const YES: Flag = Flag {
  spelling: "--yes",
  takes: Takes::None,
  about: "a person already said yes, so no one is asked",
};

pub const UNTESTED: Flag = Flag {
  spelling: "--untested",
  takes: Takes::None,
  about: "send the tree without `just ready` in front of it and the checks behind it",
};

pub const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-deploy",
  about: "send this tree to the device CONSOLE_HOST names, and apply it there",
  flags: &[CHECK, YES, UNTESTED],
  operands: Operands::None,
};

pub fn unasked() -> Result<i32, Never> {
  Ok(i32::from(console_device_internal_programs::CONFIRM_UNASKED))
}

pub const NO_CARD: i32 = 97;

pub const SAID_NO: i32 = 1;

pub const NO_ROOM: i32 = 1;

pub const NOT_ASKED: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deploying {
  Nowhere,
  At(Step, Going),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployment {
  pub host: String,
  pub how: How,
  pub tests: Tests,
}

impl Deployment {
  pub fn of(host: &str, line: &CommandLine<NoSubcommand>) -> Result<Deployment, Never> {
    let (Ok(check), Ok(yes), Ok(untested)) = (
      line.presence(CHECK),
      line.presence(YES),
      line.presence(UNTESTED),
    );
    let Ok(how) = how(check, yes);

    let tests = match untested {
      Presence::Present => Tests::Skipped,
      Presence::Absent => Tests::Run,
    };

    Ok(Deployment {
      host: host.to_string(),
      how,
      tests,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Going {
  pub host: String,
  pub how: How,
  pub lock: PathBuf,
  pub tree: PathBuf,
  pub was: String,
  pub whom: String,
  pub toolchain: String,
  pub tests: Tests,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tests {
  Run,
  Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
  Check,
  Confirm,
  Yes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
  Here,
  Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Release {
  pub major: u32,
  pub minor: u32,
  pub patch: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toolchain {
  Enough,
  Behind,
  Unread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toolchains<'a> {
  pub here: &'a str,
  pub device: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whether {
  Send,
  Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Rooting,
  Taking,
  Reading,
  Retaking,
  Still,
  Marking,
  Placing,
  Adding,
  Clearing,
  Toolchain(Side),
  Room,
  Ready,
  Fetching,
  Behind,
  Ahead,
  Spread,
  Checking,
  Finding(Whether),
  FindingUid(Whether),
  Wondering(Whether),
  Settling,
  Moved,
  Moving,
  Allowing,
  Pushing,
  Building,
  Installing,
  Applying,
  Pressing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployingEffect {
  Take(PathBuf),
  Read(PathBuf),
  Free(PathBuf),
}

impl EffectDependencies for DeployingEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Take(_) | Self::Read(_) | Self::Free(_) => &[Service::FileSystem],
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployingEvent {
  Took,
  Busy,
  Holder(Holder),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
  pub pid: String,
  pub on: String,
  pub since: String,
  pub here: String,
  pub alive: Alive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alive {
  Yes,
  No,
}

impl From<bool> for Alive {
  fn from(alive: bool) -> Self {
    match alive {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub struct Deploy;

#[doc = "Owner = the deployment run owns its target and deployment lock"]
#[doc = "Lifetime = 1 turn per deployment event"]
#[doc = "Cost = 1 command step per response"]
#[doc = "Failure = stop on lock contention or unsuccessful commands"]
#[doc = "Recovery = inspect the lock holder before retrying acquisition"]
#[doc = "Late events = route replies only to their active step"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by operator -> Run, Print, Stream, Stop"]
#[doc = "Authorize Custom by lock handler -> Run, Print, Stop, Custom"]
#[doc = "Authorize Modified by runtime -> none"]
#[doc = "Authorize Opened by deployment driver -> Run, Stop"]
#[doc = "Authorize Replied by command driver -> Run, Stream, Custom, Print, Stop, Prompt"]
#[doc = "Authorize Stopping by runtime -> none"]
#[doc = "Authorize Tick by runtime -> none"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Notify, Spawn, Subscribe, Unsubscribe, Write"]
impl MultiEffectMachine for Deploy {
  type Input = Deployment;
  type State = Deploying;
  type Request = Event<DeployingEvent>;
  type Effect = Effect<DeployingEffect>;

  fn initialize(
    deployment: &Deployment,
    _previous: Option<Deploying>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Deploying, Never> {
    let Ok(opening) = initial(deployment);

    opening.offered(effects)
  }

  fn handle(
    state: Deploying,
    event: Event<DeployingEvent>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Deploying, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

fn initial(
  deployment: &Deployment,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  let Ok(opening) = match deployment.host.trim().as_bytes() {
    [] => Transition::without_effects(Deploying::Nowhere),
    [_, ..] => Transition::without_effects(Deploying::At(
      Step::Rooting,
      Going {
        host: deployment.host.clone(),
        how: deployment.how,
        lock: PathBuf::new(),
        tree: PathBuf::new(),
        was: String::new(),
        whom: String::new(),
        toolchain: String::new(),
        tests: deployment.tests,
      },
    )),
  };

  Ok(opening)
}

fn decide(
  state: &Deploying,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  let Ok(turn) = match (state, event) {
    (Deploying::Nowhere, Event::Opened) => stopped(
      state,
      &format!(
        "{HOST} is not set, so there is no device to talk to. Set it to the \
                 device, as in {HOST}=root@handheld."
      ),
    ),

    (Deploying::At(step, going), word) => at(*step, going, word),

    (Deploying::Nowhere, _) => Transition::without_effects(state.clone()),
  };

  Ok(turn)
}

fn at(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Rooting, Event::Opened) => {
      let Ok(rooting) = Command::external(Program::Git, &["rev-parse", "--git-common-dir"]);

      Transition::new(
        Deploying::At(Step::Rooting, going.clone()),
        vec![Effect::Run(rooting)],
      )
    }
    (Step::Rooting, Event::Replied(answer)) => match answer.status {
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        stopped_at(step, going, "this is not a git repository")
      }
      ExitStatus::Success => {
        let common = PathBuf::from(answer.output.trim());
        let lock = common.join(LOCK);
        let going_2 = Going {
          lock: lock.clone(),
          tree: common.join(DEPLOY_TREE),
          ..going.clone()
        };

        Transition::new(
          Deploying::At(Step::Taking, going_2),
          vec![Effect::Custom(DeployingEffect::Take(lock))],
        )
      }
    },
    split_rest => at_continued(split_rest.0, going, split_rest.1),
  }
}

fn at_continued(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Taking | Step::Retaking, Event::Custom(DeployingEvent::Took)) => {
      let Ok(runs) = git_status();

      Transition::new(
        Deploying::At(Step::Still, going.clone()),
        vec![Effect::Run(runs)],
      )
    }
    (Step::Taking, Event::Custom(DeployingEvent::Busy)) => Transition::new(
      Deploying::At(Step::Reading, going.clone()),
      vec![Effect::Custom(DeployingEffect::Read(going.lock.clone()))],
    ),
    (Step::Retaking, Event::Custom(DeployingEvent::Busy)) => stopped_at(
      step,
      going,
      "someone took the lock while it was being taken over",
    ),
    (Step::Reading, Event::Custom(DeployingEvent::Holder(holder))) => whose(going, holder),
    split_rest => at_continued_2(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_2(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Still, Event::Replied(answer)) => {
      let Ok(marking) = Command::external(Program::Git, &["rev-parse", "HEAD"]);

      let mut effects = match answer.output.trim().as_bytes() {
        [] => Vec::new(),
        [_, ..] => vec![Effect::Print(format!(
          "not committed here, so not sent -- what is sent is the history:\n{}",
          answer.output.trim_end()
        ))],
      };

      effects.push(Effect::Run(marking));

      Transition::new(Deploying::At(Step::Marking, going.clone()), effects)
    }
    (Step::Marking, Event::Replied(answer)) => {
      let going_3 = Going {
        was: answer.output.trim().to_string(),
        ..going.clone()
      };
      let Ok(placed) = placing(&going_3.tree, &going_3.was);

      Transition::new(
        Deploying::At(Step::Placing, going_3),
        vec![Effect::Run(placed)],
      )
    }
    split_rest => at_continued_3(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_3(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Placing, Event::Replied(answer)) => match answer.status {
      ExitStatus::Success => {
        let Ok(clearing) = within(
          &going.tree,
          Program::Git,
          &["clean", "-d", "--force", "--quiet"],
        );

        Transition::new(
          Deploying::At(Step::Clearing, going.clone()),
          vec![Effect::Run(clearing)],
        )
      }
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        let Ok(added) = adding(&going.tree, &going.was);

        Transition::new(
          Deploying::At(Step::Adding, going.clone()),
          vec![
            Effect::Print(format!(
              "  the tree a deploy is asked of is made, at {}, and this once its gate builds from nothing",
              going.tree.display()
            )),
            Effect::Run(added),
          ],
        )
      }
    },
    split_rest => at_continued_4(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_4(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Adding | Step::Clearing, Event::Replied(answer)) => match answer.status {
      ExitStatus::Success => {
        let Ok(asked) = within(&going.tree, Program::Cargo, &["--version"]);

        Transition::new(
          Deploying::At(Step::Toolchain(Side::Here), going.clone()),
          vec![Effect::Run(asked)],
        )
      }
      ExitStatus::Failure(_) | ExitStatus::Interrupt => stopped_at(
        step,
        going,
        &format!(
          "the tree a deploy is asked of could not be placed at {tree}; \
                     `git worktree remove --force {tree}` lets the next deploy make it again",
          tree = going.tree.display()
        ),
      ),
    },
    (Step::Toolchain(Side::Here), Event::Replied(answer)) => {
      let going_4 = Going {
        toolchain: answer.output.trim().to_string(),
        ..going.clone()
      };
      let Ok(runs) = on(&going_4, "cargo --version");

      Transition::new(
        Deploying::At(Step::Toolchain(Side::Device), going_4),
        vec![Effect::Run(runs)],
      )
    }
    split_rest => at_continued_5(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_5(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Toolchain(Side::Device), Event::Replied(answer)) => {
      let device = answer.output.trim();
      let Ok(compared) = toolchain(Toolchains {
        here: &going.toolchain,
        device,
      });

      match compared {
        Toolchain::Enough => room(going, Vec::new()),
        Toolchain::Behind => stopped_at(
          step,
          going,
          &format!(
            "the device builds with {device}, which is older than {} that passed here; \
                         update it first (pacman -Syu on the device)",
            going.toolchain
          ),
        ),
        Toolchain::Unread => room(
          going,
          vec![Effect::Print(format!(
            "  the toolchains could not be compared (here: {:?}, device: {device:?}); carrying on",
            going.toolchain
          ))],
        ),
      }
    }
    split_rest => room_event(split_rest.0, going, split_rest.1),
  }
}

fn room_event(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Room, Event::Replied(answer)) => room_checked(step, going, &answer.status),
    split_rest => at_continued_7(split_rest.0, going, split_rest.1),
  }
}

fn room_checked(
  step: Step,
  going: &Going,
  status: &ExitStatus,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match status {
    ExitStatus::Success => schedule_tests(going, Vec::new()),
    ExitStatus::Failure(Some(NOT_ASKED)) => schedule_tests(
      going,
      vec![Effect::Print(
        "  the engine on the device is older than this checkout and does not know \
                         how to be asked yet; it will once this deploy has landed"
          .to_string(),
      )],
    ),
    ExitStatus::Failure(Some(NO_ROOM)) => stopped_at(
      step,
      going,
      "there is not room on the device for what this deploy would build",
    ),
    ExitStatus::Failure(_) | ExitStatus::Interrupt => {
      stopped_at(step, going, "the device would not say how much room it has")
    }
  }
}

fn schedule_tests(
  going: &Going,
  mut effects: Vec<Effect<DeployingEffect>>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match going.tests {
    Tests::Run => {
      effects.push(Effect::Print(
        "\n== everything that must hold, before anything is sent".to_string(),
      ));
      let Ok(ready) = gate(&going.tree);
      effects.push(Effect::Stream(ready));

      Transition::new(Deploying::At(Step::Ready, going.clone()), effects)
    }
    Tests::Skipped => {
      effects.push(Effect::Print(
        "\n== nothing is tested: --untested sends this tree as it is".to_string(),
      ));

      fetched(going, effects)
    }
  }
}

fn at_continued_7(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Ready, Event::Replied(answer)) => match answer.status {
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        stopped_at(step, going, "what must hold before a deploy does not")
      }
      ExitStatus::Success => fetched(going, Vec::new()),
    },
    split_rest => at_continued_8(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_8(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Fetching, Event::Replied(answer)) => match answer.status {
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        stopped_at(step, going, "the device would not say what it has")
      }
      ExitStatus::Success => {
        let Ok(runs) = git_log(&going.tree, "HEAD..FETCH_HEAD");

        Transition::new(
          Deploying::At(Step::Behind, going.clone()),
          vec![Effect::Run(runs)],
        )
      }
    },
    split_rest => at_continued_9(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_9(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Behind, Event::Replied(answer)) => match answer.output.trim().as_bytes() {
      [] => {
        let Ok(runs) = git_log(&going.tree, "FETCH_HEAD..HEAD");

        Transition::new(
          Deploying::At(Step::Ahead, going.clone()),
          vec![
            Effect::Print("  nothing".to_string()),
            Effect::Print("\n== what this has that the device does not".to_string()),
            Effect::Run(runs),
          ],
        )
      }
      [_, ..] => Transition::new(
        Deploying::At(step, going.clone()),
        vec![
          Effect::Print(answer.output.trim_end().to_string()),
          Effect::Stop(Exit::Failure("pull those first: just pull".to_string())),
        ],
      ),
    },
    (Step::Ahead, Event::Replied(answer)) => {
      let Ok(spread) = within(
        &going.tree,
        Program::Git,
        &["diff", "--stat", "FETCH_HEAD..HEAD"],
      );

      Transition::new(
        Deploying::At(Step::Spread, going.clone()),
        vec![
          Effect::Print(answer.output.trim_end().to_string()),
          Effect::Run(spread),
        ],
      )
    }
    split_rest => at_continued_10(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_10(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Spread, Event::Replied(answer)) => {
      let printed = Effect::Print(answer.output.trim_end().to_string());

      match going.how {
        How::Check => {
          let Ok(runs) = on(going, "console check");

          Transition::new(
            Deploying::At(Step::Checking, going.clone()),
            vec![
              printed,
              Effect::Print("\n== what the machine would say about itself".to_string()),
              Effect::Stream(runs),
            ],
          )
        }
        How::Yes => {
          let Ok(runs) = standing(&going.tree);

          Transition::new(
            Deploying::At(Step::Settling, going.clone()),
            vec![printed, Effect::Run(runs)],
          )
        }
        How::Confirm => {
          let Ok(homes) = console_deployment_device_name::homes_command();
          let Ok(runs) = on(going, &homes);

          Transition::new(
            Deploying::At(Step::Finding(Whether::Send), going.clone()),
            vec![printed, Effect::Run(runs)],
          )
        }
      }
    }
    split_rest => at_continued_11(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_11(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Checking, Event::Replied(_)) => Transition::new(
      Deploying::At(step, going.clone()),
      vec![Effect::Stop(Exit::Success)],
    ),
    (Step::Finding(which), Event::Replied(answer)) => {
      let Ok(owner) = console_deployment_device_name::sole_home(&answer.output);

      match (answer.status, owner) {
        (ExitStatus::Success, Some(whom)) => inviting(going, which, Some(whom)),
        _ => {
          let Ok(fallback) = console_deployment_device_name::fallback_command();
          let Ok(runs) = on(going, &fallback);

          Transition::new(
            Deploying::At(Step::FindingUid(which), going.clone()),
            vec![Effect::Run(runs)],
          )
        }
      }
    }
    split_rest => at_continued_12(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_12(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::FindingUid(which), Event::Replied(answer)) => {
      let Ok(whom) = match answer.status {
        ExitStatus::Success => console_deployment_device_name::account(&answer.output),
        ExitStatus::Failure(_) | ExitStatus::Interrupt => Ok(None),
      };
      inviting(going, which, whom)
    }
    split_rest => at_continued_13(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_13(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Wondering(which), Event::Replied(answer)) => match answer.status {
      ExitStatus::Success => on_choice(which, Choice::Yes, going),
      ExitStatus::Failure(Some(SAID_NO)) => on_choice(which, Choice::No, going),
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        let Ok(said) = putting(which, &going.host);

        Transition::new(
          Deploying::At(step, going.clone()),
          vec![
            Effect::Print(format!(
              "{} could not raise a card, so the question is here instead",
              going.host
            )),
            Effect::Prompt(said),
          ],
        )
      }
    },
    split_rest => at_continued_14(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_14(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Wondering(which), Event::Chosen(chose)) => on_choice(which, *chose, going),
    (Step::Settling, Event::Replied(answer)) => match answer.output.trim().as_bytes() {
      [] => {
        let Ok(moved) = within(&going.tree, Program::Git, &["rev-parse", "HEAD"]);

        Transition::new(
          Deploying::At(Step::Moved, going.clone()),
          vec![Effect::Run(moved)],
        )
      }
      [_, ..] => Transition::new(
        Deploying::At(step, going.clone()),
        vec![
          Effect::Print(format!(
            "\nthe tree `just ready` was asked of was written to while it ran:\n{}",
            answer.output.trim_end()
          )),
          Effect::Stop(Exit::Failure(
            "nothing sent. What passed is not what is committed: commit what the gate \
                         wrote, or find out why it writes"
              .to_string(),
          )),
        ],
      ),
    },
    split_rest => at_continued_15(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_15(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Moved, Event::Replied(answer)) => {
      match Equality::from(answer.output.trim() == going.was) {
        Equality::Equal => {
          let Ok(runs) = on(
            going,
            &format!("git -C {TREE} config receive.denyCurrentBranch updateInstead"),
          );

          Transition::new(
            Deploying::At(Step::Allowing, going.clone()),
            vec![Effect::Run(runs)],
          )
        }
        Equality::Unequal => {
          let Ok(runs) = git_log(&going.tree, &format!("{}..HEAD", going.was));

          Transition::new(
            Deploying::At(Step::Moving, going.clone()),
            vec![Effect::Run(runs)],
          )
        }
      }
    }
    (Step::Moving, Event::Replied(answer)) => Transition::new(
      Deploying::At(step, going.clone()),
      vec![
        Effect::Print(format!(
          "\nthe tree `just ready` was asked of moved while it ran:\n{}",
          answer.output.trim_end()
        )),
        Effect::Stop(Exit::Failure(
          "nothing sent. Those commits were not in what `just ready` passed.".to_string(),
        )),
      ],
    ),
    split_rest => at_continued_16(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_16(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Allowing, Event::Replied(_)) => {
      let Ok(said) = into(&going.host);

      let Ok(pushing) = within(&going.tree, Program::Git, &["push", &said, "HEAD:master"]);

      Transition::new(
        Deploying::At(Step::Pushing, going.clone()),
        vec![Effect::Stream(pushing)],
      )
    }
    (Step::Pushing, Event::Replied(answer)) => match answer.status {
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        stopped_at(step, going, "the push was refused")
      }
      ExitStatus::Success => {
        let Ok(runs) = on(
          going,
          &format!("cd {TREE} && cargo build --release --locked --bin console"),
        );

        Transition::new(
          Deploying::At(Step::Building, going.clone()),
          vec![
            Effect::Print("\n== the engine".to_string()),
            Effect::Stream(runs),
          ],
        )
      }
    },
    split_rest => at_continued_17(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_17(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Building, Event::Replied(answer)) => match answer.status {
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        stopped_at(step, going, "the device could not build the engine")
      }
      ExitStatus::Success => {
        let Ok(runs) = on(
          going,
          &format!("install -m 755 {TREE}/target/release/console /usr/local/bin/console"),
        );

        Transition::new(
          Deploying::At(Step::Installing, going.clone()),
          vec![Effect::Stream(runs)],
        )
      }
    },
    split_rest => at_continued_18(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_18(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Installing, Event::Replied(answer)) => match answer.status {
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        stopped_at(step, going, "the new engine could not be put in place")
      }
      ExitStatus::Success => {
        let Ok(runs) = on(going, "console apply");

        Transition::new(
          Deploying::At(Step::Applying, going.clone()),
          vec![Effect::Stream(runs)],
        )
      }
    },
    split_rest => at_continued_19(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_19(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (Step::Applying, Event::Replied(answer)) => match answer.status {
      ExitStatus::Failure(_) | ExitStatus::Interrupt => {
        stopped_at(step, going, "the apply did not finish")
      }
      ExitStatus::Success => pressing(going),
    },
    (Step::Pressing, Event::Replied(_)) => Transition::new(
      Deploying::At(step, going.clone()),
      vec![Effect::Stop(Exit::Success)],
    ),
    split_rest => at_continued_20(split_rest.0, going, split_rest.1),
  }
}

fn at_continued_20(
  step: Step,
  going: &Going,
  event: &Event<DeployingEvent>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (step, event) {
    (_, _) => Transition::without_effects(Deploying::At(step, going.clone())),
  }
}

fn fetched(
  going: &Going,
  first: Vec<Effect<DeployingEffect>>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  let Ok(runs) = fetching(&going.tree, &going.host);
  let mut effects = first;

  effects.push(Effect::Print(
    "\n== what the device has that this does not".to_string(),
  ));
  effects.push(Effect::Run(runs));

  Transition::new(Deploying::At(Step::Fetching, going.clone()), effects)
}

fn room(
  going: &Going,
  first: Vec<Effect<DeployingEffect>>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  let Ok(runs) = on(going, "console room");
  let mut effects = first;

  effects.push(Effect::Print(
    "== whether the device has room for what this builds".to_string(),
  ));
  effects.push(Effect::Stream(runs));

  Transition::new(Deploying::At(Step::Room, going.clone()), effects)
}

pub fn release(said: &str) -> Result<Option<Release>, Never> {
  let number = said
    .split_whitespace()
    .nth(1)
    .and_then(|word| word.split('-').next());
  let parts: Vec<Option<u32>> = number
    .into_iter()
    .flat_map(|number_2| number_2.split('.'))
    .map(|part| match part.parse::<u32>() {
      Ok(number_3) => Some(number_3),
      Err(_not_a_number) => None,
    })
    .collect();

  Ok(match parts.as_slice() {
    [Some(major), Some(minor), Some(patch)] => Some(Release {
      major: *major,
      minor: *minor,
      patch: *patch,
    }),
    _not_three_numbers => None,
  })
}

pub fn toolchain(both: Toolchains<'_>) -> Result<Toolchain, Never> {
  let Ok(here) = release(both.here);
  let Ok(device) = release(both.device);

  Ok(match (here, device) {
    (Some(here_2), Some(device_2)) => match device_2.cmp(&here_2) {
      std::cmp::Ordering::Less => Toolchain::Behind,
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Toolchain::Enough,
    },
    (None, Some(_)) | (Some(_), None) | (None, None) => Toolchain::Unread,
  })
}

fn inviting(
  going: &Going,
  which: Whether,
  whom: Option<&str>,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  enum Recipient {
    Named,
    Unknown,
  }

  let (name, recipient) = match whom {
    Some(name) => (name, Recipient::Named),
    None => ("", Recipient::Unknown),
  };
  let going_2 = Going {
    whom: name.to_owned(),
    ..going.clone()
  };
  let effect = match recipient {
    Recipient::Named => {
      let Ok(runs) = carding(&going_2, which);
      Effect::Run(runs)
    }
    Recipient::Unknown => {
      let Ok(question) = putting(which, &going_2.host);
      Effect::Prompt(question)
    }
  };

  Transition::new(Deploying::At(Step::Wondering(which), going_2), vec![effect])
}

fn pressing(going: &Going) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (going.tests, going.how) {
    (Tests::Skipped, How::Yes | How::Confirm | How::Check) => Transition::new(
      Deploying::At(Step::Pressing, going.clone()),
      vec![Effect::Stop(Exit::Success)],
    ),
    (Tests::Run, How::Yes) => {
      let Ok(runs) = checking(&going.tree);

      Transition::new(
        Deploying::At(Step::Pressing, going.clone()),
        vec![
          Effect::Print("\n== the features, on the machine that has them".to_string()),
          Effect::Stream(runs),
        ],
      )
    }
    (Tests::Run, How::Confirm | How::Check) => {
      let Ok(runs) = carding(going, Whether::Check);

      Transition::new(
        Deploying::At(Step::Wondering(Whether::Check), going.clone()),
        vec![Effect::Run(runs)],
      )
    }
  }
}

fn on_choice(
  which: Whether,
  chose: Choice,
  going: &Going,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  match (which, chose) {
    (Whether::Send, Choice::No) => Transition::new(
      Deploying::At(Step::Wondering(which), going.clone()),
      vec![Effect::Stop(Exit::Failure("nothing sent".to_string()))],
    ),

    (Whether::Send, Choice::Yes) => {
      let Ok(runs) = standing(&going.tree);

      Transition::new(
        Deploying::At(Step::Settling, going.clone()),
        vec![Effect::Run(runs)],
      )
    }

    (Whether::Check, Choice::No) => Transition::new(
      Deploying::At(Step::Wondering(which), going.clone()),
      vec![
        Effect::Print("not checked; `just check` asks the device later".to_string()),
        Effect::Stop(Exit::Success),
      ],
    ),

    (Whether::Check, Choice::Yes) => {
      let Ok(runs) = checking(&going.tree);

      Transition::new(
        Deploying::At(Step::Pressing, going.clone()),
        vec![
          Effect::Print("\n== the features, on the machine that has them".to_string()),
          Effect::Stream(runs),
        ],
      )
    }
  }
}

fn whose(
  going: &Going,
  holder: &Holder,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  let ours = holder.on == holder.here;

  match (ours, holder.alive) {
    (true, Alive::No) => Transition::new(
      Deploying::At(Step::Retaking, going.clone()),
      vec![
        Effect::Print(format!(
          "a deploy started {} left its lock behind; taking it over",
          holder.since
        )),
        Effect::Custom(DeployingEffect::Free(going.lock.clone())),
        Effect::Custom(DeployingEffect::Take(going.lock.clone())),
      ],
    ),

    (false, _) | (true, Alive::Yes) => Transition::new(
      Deploying::At(Step::Reading, going.clone()),
      vec![Effect::Stop(Exit::Failure(format!(
        "someone is already deploying this repository.\n  \
                 started {} by pid {} on {}\n\
                 wait for it to finish: what it sends is decided while it runs, and a file \
                 written here meanwhile is a file it may or may not send.",
        holder.since, holder.pid, holder.on
      )))],
    ),
  }
}

pub fn how(check: Presence, yes: Presence) -> Result<How, Never> {
  Ok(match (check, yes) {
    (Presence::Present, Presence::Present | Presence::Absent) => How::Check,
    (Presence::Absent, Presence::Present) => How::Yes,
    (Presence::Absent, Presence::Absent) => How::Confirm,
  })
}

fn putting(which: Whether, host: &str) -> Result<Prompt, Never> {
  match which {
    Whether::Send => Prompt::unless(&format!("\napply this to {host}? [y/N]"), Choice::No),
    Whether::Check => Prompt::unless(
      &format!("\ntest the update on {host}? it takes its screen for a few minutes [Y/n]"),
      Choice::Yes,
    ),
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
  pub question: String,
  pub does: &'static str,
}

fn confirmation(which: Whether) -> Result<Confirmation, Never> {
  Ok(match which {
    Whether::Send => Confirmation {
      question: "Accept the update sent to this device?".to_string(),
      does: "Accept",
    },
    Whether::Check => Confirmation {
      question: "Test the update? This will take a few minutes.".to_string(),
      does: "Test",
    },
  })
}

pub fn carding(going: &Going, which: Whether) -> Result<Command, Never> {
  let Ok(asking) = confirmation(which);
  let Ok(in_session) = reaching::confirmation(
    reaching::Whom(&going.whom),
    reaching::Confirmation {
      label: asking.does,
      question: &asking.question,
    },
  );

  on(going, &in_session)
}

pub fn fetching(tree: &Path, host: &str) -> Result<Command, Never> {
  let Ok(said) = into(host);

  within(tree, Program::Git, &["fetch", "--quiet", &said, "master"])
}

pub fn within(tree: &Path, program: Program, arguments: &[&str]) -> Result<Command, Never> {
  let Ok(name) = program.name();
  let at = tree.display().to_string();
  let words: Vec<&str> = ["-C", at.as_str(), name]
    .into_iter()
    .chain(arguments.iter().copied())
    .collect();

  Command::external(Program::Env, &words)
}

pub fn placing(tree: &Path, commit: &str) -> Result<Command, Never> {
  within(
    tree,
    Program::Git,
    &["checkout", "--quiet", "--force", "--detach", commit],
  )
}

pub fn adding(tree: &Path, commit: &str) -> Result<Command, Never> {
  let at = tree.display().to_string();

  Command::external(
    Program::Git,
    &[
      "worktree", "add", "--quiet", "--force", "--detach", &at, commit,
    ],
  )
}

pub fn gate(tree: &Path) -> Result<Command, Never> {
  within(tree, Program::Just, &["ready"])
}

pub fn checking(tree: &Path) -> Result<Command, Never> {
  within(
    tree,
    Program::Cargo,
    &[
      "run",
      "--quiet",
      "--bin",
      "console-check",
      "--",
      "--stage",
      "device",
      "--yes",
    ],
  )
}

fn git_status() -> Result<Command, Never> {
  Command::external(Program::Git, &["status", "--porcelain"])
}

fn standing(tree: &Path) -> Result<Command, Never> {
  within(tree, Program::Git, &["status", "--porcelain"])
}

fn git_log(tree: &Path, range: &str) -> Result<Command, Never> {
  within(tree, Program::Git, &["log", "--oneline", range])
}

fn on(going: &Going, command: &str) -> Result<Command, Never> {
  Command::external(Program::Ssh, &["--", going.host.as_str(), command])
}

fn into(host: &str) -> Result<String, Never> {
  Ok(format!("ssh://{host}{TREE}"))
}

fn stopped(
  state: &Deploying,
  why: &str,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  Transition::new(
    state.clone(),
    vec![Effect::Stop(Exit::Failure(why.to_string()))],
  )
}

fn stopped_at(
  step: Step,
  going: &Going,
  why: &str,
) -> Result<Transition<Deploying, Effect<DeployingEffect>>, Never> {
  Transition::new(
    Deploying::At(step, going.clone()),
    vec![Effect::Stop(Exit::Failure(why.to_string()))],
  )
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_iteration::reject::*;
  use console_core_state_machine::{Trace, run};
  use console_program_contract::{Answer, Executable};

  use super::*;

  const TOOLCHAIN: &str = "cargo 1.98.0 (6b9f1e3a4 2026-08-11)";

  fn position<T>(list: &[T], wanted: impl Fn(&T) -> bool) -> Result<Option<u32>, Never> {
    Ok(
      (0..)
        .zip(list)
        .find(|(_, one)| wanted(one))
        .map(|(at, _)| at),
    )
  }

  enum Step {
    Opened,
    Success(&'static str),
    Failure(i32),
    Custom(DeployingEvent),
  }

  fn events(steps: Vec<Step>) -> Result<Vec<Event<DeployingEvent>>, Never> {
    let Ok(runs) = git_status();

    let events = steps
      .into_iter()
      .map(|step| match step {
        Step::Opened => Event::Opened,
        Step::Custom(custom) => Event::Custom(custom),
        Step::Success(said) => Event::Replied(Answer {
          job: None,
          command: runs.clone(),
          output: said.to_string(),
          error_output: String::new(),
          status: ExitStatus::Success,
        }),
        Step::Failure(code) => Event::Replied(Answer {
          job: None,
          command: runs.clone(),
          output: String::new(),
          error_output: String::new(),
          status: ExitStatus::Failure(Some(code)),
        }),
      })
      .collect();

    Ok(events)
  }

  struct Outcome {
    effects: Vec<Effect<DeployingEffect>>,
    asks: Vec<Command>,
    printed: Vec<String>,
    pushes: u32,
    failure: Option<String>,
  }

  fn deploy_tree() -> Result<PathBuf, Never> {
    Ok(PathBuf::from(".git").join(DEPLOY_TREE))
  }

  fn told(
    said: &Trace<Deploying, Event<DeployingEvent>, Effect<DeployingEffect>>,
  ) -> Result<Outcome, Never> {
    let Ok(effects) = said.effects();

    let Ok((asks, printed)) = told_asks(&effects);

    let pushes = asks
      .iter()
      .reject(|runs| !match runs.arguments.as_slice() {
        [_dash_c, _tree, _git, verb, ..] => verb == "push",
        _shorter => false,
      })
      .fold(0_u32, |pushes, _| pushes.within_limits_add(1));

    let failure = effects.iter().rev().find_map(|effect| match effect {
      Effect::Stop(Exit::Failure(why)) => Some(why.clone()),
      Effect::Stop(Exit::Success)
      | Effect::Run(_)
      | Effect::Stream(_)
      | Effect::Fork(_)
      | Effect::Interrupt(_)
      | Effect::Prompt(_)
      | Effect::Spawn(_)
      | Effect::Subscribe(_)
      | Effect::Unsubscribe(_)
      | Effect::Write(_)
      | Effect::Notify(_)
      | Effect::Print(_)
      | Effect::Custom(_) => None,
    });

    Ok(Outcome {
      effects,
      asks,
      printed,
      pushes,
      failure,
    })
  }

  fn told_asks(
    effects: &[Effect<DeployingEffect>],
  ) -> Result<(Vec<Command>, Vec<String>), Never> {
    let asks: Vec<Command> = effects
      .iter()
      .flat_map(|effect| match effect {
        Effect::Run(runs) | Effect::Stream(runs) => Some(runs.clone()),
        Effect::Spawn(_)
        | Effect::Fork(_)
        | Effect::Interrupt(_)
        | Effect::Prompt(_)
        | Effect::Subscribe(_)
        | Effect::Unsubscribe(_)
        | Effect::Write(_)
        | Effect::Notify(_)
        | Effect::Print(_)
        | Effect::Stop(_)
        | Effect::Custom(_) => None,
      })
      .collect();

    let printed: Vec<String> = effects
      .iter()
      .flat_map(|effect| match effect {
        Effect::Print(line) => Some(line.clone()),
        Effect::Run(_)
        | Effect::Stream(_)
        | Effect::Fork(_)
        | Effect::Interrupt(_)
        | Effect::Spawn(_)
        | Effect::Prompt(_)
        | Effect::Subscribe(_)
        | Effect::Unsubscribe(_)
        | Effect::Write(_)
        | Effect::Notify(_)
        | Effect::Stop(_)
        | Effect::Custom(_) => None,
      })
      .collect();
    Ok((asks, printed))
  }

  fn run_with(given: &[&str], steps: Vec<Step>) -> Result<Outcome, Never> {
    let (host, flags) = match given.split_first() {
      Some((host, flags)) => (*host, flags),
      None => ("", given),
    };

    let line = match console_core_arguments::read(&COMMAND, flags) {
      Ok(line) => line,
      Err(refusal) => {
        return Ok(Outcome {
          effects: Vec::new(),
          asks: Vec::new(),
          printed: Vec::new(),
          pushes: 0,
          failure: Some(refusal.to_string()),
        });
      }
    };
    let Ok(deployment) = Deployment::of(host, &line);
    let Ok(events) = events(steps);
    let Ok(said) = run::<Deploy>(&deployment, &events);

    told(&said)
  }

  fn as_far_as(how: &[&str], then: Vec<Step>) -> Result<Outcome, Never> {
    let mut given = vec!["root@handheld"];

    given.extend_from_slice(how);

    let mut steps = vec![
      Step::Opened,
      Step::Success(".git"),
      Step::Custom(DeployingEvent::Took),
      Step::Success(""),
      Step::Success("abc123"),
      Step::Success(""),
      Step::Success(""),
      Step::Success(TOOLCHAIN),
      Step::Success(TOOLCHAIN),
      Step::Success(""),
      Step::Success(""),
      Step::Success(""),
      Step::Success(""),
      Step::Success("f00d one thing, and a second thing"),
      Step::Success(" one | 2 +-"),
    ];

    steps.extend(then);

    run_with(&given, steps)
  }

  #[test]
  fn a_machine_that_names_no_device_reaches_for_nothing() {
    let nowhere = Deployment {
      host: String::new(),
      how: How::Confirm,
      tests: Tests::Run,
    };
    let Ok(said) = run::<Deploy>(&nowhere, &[Event::Opened]);
    let Ok(report) = told(&said);

    assert!(
      report.asks.is_empty(),
      "it reached for a device it had no name for"
    );
    assert!(report.failure.is_some());
  }

  #[test]
  fn a_lock_someone_else_holds_stops_before_the_tree_is_read() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Busy),
        Step::Custom(DeployingEvent::Holder(Holder {
          pid: "4242".to_string(),
          on: "laptop".to_string(),
          since: "Tue".to_string(),
          here: "laptop".to_string(),
          alive: Alive::Yes,
        })),
      ],
    );

    assert_eq!(
      said.asks.len(),
      1,
      "it looked at the tree while someone else held the lock"
    );
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("already deploying")),
      "it did not say who was deploying"
    );
  }

  #[test]
  fn a_lock_whose_process_is_gone_on_this_machine_is_taken_over() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Busy),
        Step::Custom(DeployingEvent::Holder(Holder {
          pid: "4242".to_string(),
          on: "laptop".to_string(),
          since: "Tue".to_string(),
          here: "laptop".to_string(),
          alive: Alive::No,
        })),
        Step::Custom(DeployingEvent::Took),
      ],
    );

    let Ok(standing) = git_status();

    assert!(
      said.failure.is_none(),
      "it refused a lock its own dead process left"
    );
    assert_eq!(said.asks.last(), Some(&standing));
  }

  #[test]
  fn a_lock_left_by_another_machine_is_not_taken_over_however_dead_it_looks() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Busy),
        Step::Custom(DeployingEvent::Holder(Holder {
          pid: "4242".to_string(),
          on: "somewhere-else".to_string(),
          since: "Tue".to_string(),
          here: "laptop".to_string(),
          alive: Alive::No,
        })),
      ],
    );

    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("already deploying"))
    );
  }

  #[test]
  fn work_left_uncommitted_here_is_named_and_is_not_what_is_sent() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(" M crates/console-panel-user-interface/src/panel.rs\n"),
        Step::Success("abc123"),
      ],
    );

    let Ok(tree) = deploy_tree();
    let Ok(placed) = placing(&tree, "abc123");

    assert_eq!(
      said.failure, None,
      "work nobody committed stopped a deploy it could never have reached"
    );
    assert!(
      said
        .printed
        .iter()
        .any(|line| line.contains("crates/console-panel-user-interface/src/panel.rs")),
      "the work left behind was not named: {:?}",
      said.printed
    );
    assert_eq!(
      said.asks.last(),
      Some(&placed),
      "what is sent is not the commit, placed in a tree of its own"
    );
  }

  #[test]
  fn nothing_after_the_tree_is_placed_runs_in_the_checkout_people_work_in() {
    let Ok(said) = as_far_as(
      &["--yes"],
      vec![
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
      ],
    );

    let Ok(tree) = deploy_tree();
    let Ok(placed) = placing(&tree, "abc123");
    let at = tree.display().to_string();
    let after: Vec<&Command> = said
      .asks
      .iter()
      .skip_while(|runs| **runs != placed)
      .collect();
    let elsewhere: Vec<&Command> = after
      .iter()
      .copied()
      .reject(|runs| runs.program == Executable::External(Program::Ssh))
      .reject(|runs| {
        matches!((&runs.program, runs.arguments.get(1)), (Executable::External(Program::Env), Some(argument)) if argument == &at)
      })
      .collect();

    assert!(
      after.len() > 1,
      "the tree was never placed, or nothing came after it"
    );
    assert_eq!(
      elsewhere,
      Vec::<&Command>::new(),
      "these ran in the checkout people are working in"
    );
    assert_eq!(said.pushes, 1);
  }

  #[test]
  fn a_deploy_tree_that_is_not_there_yet_is_added_and_the_deploy_goes_on() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Failure(125),
        Step::Success(""),
      ],
    );

    let Ok(tree) = deploy_tree();
    let Ok(added) = adding(&tree, "abc123");
    let Ok(asked) = within(&tree, Program::Cargo, &["--version"]);

    assert!(
      said.asks.contains(&added),
      "a tree that was not there was never made"
    );
    assert_eq!(
      said.asks.last(),
      Some(&asked),
      "the deploy did not go on once the tree was made"
    );
    assert_eq!(said.failure, None);
  }

  #[test]
  fn a_deploy_tree_that_cannot_be_made_stops_before_a_minute_is_spent() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Failure(125),
        Step::Failure(128),
      ],
    );

    let Ok(tree) = deploy_tree();
    let Ok(ready) = gate(&tree);

    assert_eq!(said.pushes, 0);
    assert!(
      !said.asks.contains(&ready),
      "a tree that could not be placed was handed to the gate anyway"
    );
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("git worktree remove --force")),
      "it did not say how to let the next deploy make the tree again: {:?}",
      said.failure
    );
  }

  #[test]
  fn the_only_thing_asked_of_the_device_before_what_must_hold_is_how_much_room_it_has() {
    let Ok(said) = as_far_as(&["--yes"], vec![]);
    let asked = said.asks;
    let Ok(tree) = deploy_tree();
    let Ok(must_hold) = gate(&tree);
    let Ok(ready) = position(&asked, |runs| *runs == must_hold);
    let Ok(told) = fetching(&tree, "root@handheld");
    let Ok(fetch) = position(&asked, |runs| *runs == told);
    assert!(ready.is_some(), "`just ready` was never run");

    let before: Vec<&Command> = asked
      .iter()
      .take_while(|runs| **runs != must_hold)
      .reject(|runs| runs.program != Executable::External(Program::Ssh))
      .collect();

    let asked_before: Vec<&str> = before
      .iter()
      .flat_map(|runs| runs.arguments.last().map(String::as_str))
      .collect();

    assert_eq!(
      asked_before,
      ["cargo --version", "console room"],
      "the device was reached for something other than its toolchain and its room before anything had to hold"
    );
    assert!(
      fetch
        .zip(ready)
        .is_some_and(|(first_step, second_step)| second_step < first_step)
    );
    assert_eq!(said.pushes, 0);
  }

  #[test]
  fn a_device_with_no_room_is_told_so_before_a_minute_is_spent_here() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Failure(NO_ROOM),
      ],
    );

    let Ok(tree) = deploy_tree();
    let Ok(must_hold) = gate(&tree);

    assert_eq!(said.pushes, 0);
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("room on the device"))
    );
    assert!(
      !said.asks.contains(&must_hold),
      "the device had no room and this machine went on to spend minutes proving itself"
    );
  }

  #[test]
  fn a_device_whose_engine_cannot_be_asked_yet_is_not_a_device_with_no_room() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Failure(NOT_ASKED),
      ],
    );

    let Ok(tree) = deploy_tree();
    let Ok(must_hold) = gate(&tree);

    assert!(
      said.failure.is_none(),
      "an old engine stopped a deploy that would have worked"
    );
    assert!(
      said.asks.contains(&must_hold),
      "`just ready` was never reached"
    );
  }

  #[test]
  fn a_device_that_will_not_say_how_much_room_it_has_stops_the_deploy() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Failure(255),
      ],
    );

    assert_eq!(said.pushes, 0);
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("would not say"))
    );
  }

  #[test]
  fn what_must_hold_failing_sends_nothing() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Failure(1),
      ],
    );

    assert_eq!(said.pushes, 0);
    assert!(said.failure.is_some());
  }

  #[test]
  fn commits_the_device_has_and_this_does_not_stop_the_deploy_and_name_the_way_out() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success("cfeddd3 panels: saved on the device\n"),
      ],
    );

    assert_eq!(said.pushes, 0);
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("just pull"))
    );
  }

  #[test]
  fn a_check_says_what_the_machine_would_say_and_pushes_nothing() {
    let Ok(said) = as_far_as(&["--check"], vec![Step::Success("")]);

    assert_eq!(said.pushes, 0, "a check sent something");
    assert!(
      said
        .asks
        .iter()
        .any(|runs| runs.arguments.last().map(String::as_str) == Some("console check")),
      "a check never asked the machine about itself"
    );
    assert!(said.failure.is_none());
  }

  #[test]
  fn a_yes_on_the_command_line_asks_no_one_anything() {
    let Ok(said) = as_far_as(
      &["--yes"],
      vec![
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
      ],
    );

    assert!(
      said
        .effects
        .iter()
        .all(|effect| !matches!(effect, Effect::Prompt(_))),
      "it asked at the terminal although a person had already said yes"
    );
    assert_eq!(said.pushes, 1);
  }

  #[test]
  fn without_a_yes_the_question_goes_to_the_device_and_no_sends_nothing() {
    let Ok(said) = as_far_as(&[], vec![Step::Success("someone/"), Step::Failure(SAID_NO)]);
    let named = "device-confirm";

    assert!(
      said
        .asks
        .iter()
        .flat_map(|runs| &runs.arguments)
        .any(|word| word.contains(named)),
      "nothing was raised on the device"
    );
    assert_eq!(said.pushes, 0);
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why == "nothing sent")
    );
  }

  #[test]
  fn a_word_console_deploy_does_not_know_sends_nothing_and_says_so() {
    let Ok(said) = run_with(&["root@handheld", "--dry"], vec![Step::Opened]);

    assert_eq!(said.pushes, 0, "an unknown word reached the machine");
    assert_eq!(
      said.effects,
      Vec::new(),
      "an unknown word reached the machine"
    );
    assert_eq!(
      said.failure.as_deref(),
      Some("console-deploy: --dry is not a flag console-deploy takes")
    );
  }

  #[test]
  fn every_card_is_raised_with_the_word_for_going_ahead() {
    for which in [Whether::Send, Whether::Check] {
      let Ok(asking) = confirmation(which);

      assert!(
        !["Yes", "No", "OK"].contains(&asking.does),
        "{which:?} asks with {:?}, which names the grammar and not the result",
        asking.does
      );
      assert!(
        asking
          .question
          .to_lowercase()
          .contains(&asking.does.to_lowercase()),
        "{which:?} offers {:?}, which is not a word of the question it answers: {:?}",
        asking.does,
        asking.question
      );
    }
  }

  #[test]
  fn the_question_and_label_are_separate_arguments_for_the_native_card() {
    let Ok(said) = as_far_as(&[], vec![Step::Success("someone/"), Step::Failure(SAID_NO)]);

    assert!(
      said
        .asks
        .iter()
        .flat_map(|runs| runs.arguments.iter())
        .any(|line| {
          matches!(
            (
              line.contains("device-confirm Accept 'Accept the update sent to this device?'"),
              line.starts_with("runuser -u someone -- ")
            ),
            (true, true)
          )
        })
    );
  }

  #[test]
  fn a_device_with_no_card_to_raise_asks_at_this_terminal_instead() {
    let Ok(said) = as_far_as(&[], vec![Step::Success("someone/"), Step::Failure(NO_CARD)]);

    assert!(
      said
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Prompt(_))),
      "a device that could not ask left no one to ask"
    );
    assert_eq!(
      said.pushes, 0,
      "it sent something before anyone had answered"
    );
  }

  #[test]
  fn a_card_that_could_not_read_its_call_is_asked_here_rather_than_taken_for_a_no() {
    let Ok(unasked) = unasked();
    let Ok(said) = as_far_as(&[], vec![Step::Success("someone/"), Step::Failure(unasked)]);

    assert!(
      said
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Prompt(_))),
      "a card that never reached anyone was read as someone saying no"
    );
    assert_eq!(
      said.pushes, 0,
      "it sent something before anyone had answered"
    );
  }

  #[test]
  fn a_yes_on_the_device_carries_on_into_the_second_look_at_the_tree() {
    let Ok(said) = as_far_as(&[], vec![Step::Success("someone/"), Step::Success("")]);
    let Ok(tree) = deploy_tree();
    let Ok(looked) = standing(&tree);

    assert_eq!(said.asks.last(), Some(&looked));
  }

  #[test]
  fn a_gate_that_wrote_into_the_tree_it_passed_sends_nothing() {
    let Ok(said) = as_far_as(&["--yes"], vec![Step::Success(" M desktop.conf\n")]);

    assert_eq!(said.pushes, 0);
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("not what is committed")),
      "{:?}",
      said.failure
    );
  }

  #[test]
  fn a_tree_that_moved_while_the_gate_ran_sends_nothing() {
    let Ok(said) = as_far_as(
      &["--yes"],
      vec![
        Step::Success(""),
        Step::Success("def456"),
        Step::Success("def456 something else entirely"),
      ],
    );

    assert_eq!(said.pushes, 0);
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("`just ready` passed"))
    );
  }

  #[test]
  fn the_engine_is_built_and_put_in_place_before_the_machine_is_asked_to_apply() {
    let Ok(said) = as_far_as(
      &["--yes"],
      vec![
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
      ],
    );

    let words: Vec<String> = said
      .asks
      .iter()
      .flat_map(|runs| runs.arguments.last().cloned())
      .collect();
    let Ok(built) = position(&words, |word| word.contains("cargo build"));
    let Ok(put) = position(&words, |word| word.contains("install -m 755"));
    let Ok(applied) = position(&words, |word| word == "console apply");

    assert!(
      built
        .zip(put)
        .is_some_and(|(first_step, second_step)| first_step < second_step)
    );
    assert!(
      put
        .zip(applied)
        .is_some_and(|(first_step, second_step)| first_step < second_step)
    );
  }

  #[test]
  fn the_engine_is_built_from_inside_the_tree_where_cargo_reads_its_configuration() {
    let Ok(said) = as_far_as(
      &["--yes"],
      vec![
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
      ],
    );

    let words: Vec<String> = said
      .asks
      .iter()
      .flat_map(|runs| runs.arguments.last().cloned())
      .collect();

    assert!(
      words
        .iter()
        .any(|word| word.starts_with(&format!("cd {TREE} && cargo build"))),
      "{words:?}"
    );
  }

  #[test]
  fn untested_sends_and_applies_without_asking_what_must_hold_or_pressing_a_feature() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes", "--untested"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success("f00d one thing, and a second thing"),
        Step::Success(" one | 2 +-"),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
      ],
    );

    let asked = said.asks;
    let Ok(tree) = deploy_tree();
    let Ok(must_hold) = gate(&tree);
    let Ok(ready) = position(&asked, |runs| *runs == must_hold);
    let Ok(applied) = position(&asked, |runs| {
      runs.arguments.last().map(String::as_str) == Some("console apply")
    });
    let Ok(told) = checking(&tree);
    let Ok(pressed) = position(&asked, |runs| *runs == told);

    assert_eq!((ready, pressed), (None, None));
    assert!(applied.is_some(), "the apply was never reached");
    assert_eq!(said.failure, None);
  }

  #[test]
  fn the_features_are_pressed_after_the_apply_and_never_before_it() {
    let Ok(said) = as_far_as(
      &["--yes"],
      vec![
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
      ],
    );

    let asked = said.asks;
    let Ok(tree) = deploy_tree();
    let Ok(applied) = position(&asked, |runs| {
      runs.arguments.last().map(String::as_str) == Some("console apply")
    });
    let Ok(told) = checking(&tree);
    let Ok(pressed) = position(&asked, |runs| *runs == told);

    assert!(
      applied
        .zip(pressed)
        .is_some_and(|(first_step, second_step)| first_step < second_step)
    );
  }

  #[test]
  fn the_second_question_is_asked_on_the_device_once_it_has_the_new_release() {
    let Ok(said) = as_far_as(
      &[],
      vec![
        Step::Success("someone/"),
        Step::Success(""),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(TOOLCHAIN),
        Step::Success(TOOLCHAIN),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
        Step::Success(""),
      ],
    );

    let named = "device-confirm";
    let asked = said.asks;
    let cards: Vec<u32> = (0..)
      .zip(&asked)
      .flat_map(|(at, runs)| runs.arguments.join(" ").contains(named).then_some(at))
      .collect();
    let Ok(applied) = position(&asked, |runs| {
      runs.arguments.last().map(String::as_str) == Some("console apply")
    });

    assert_eq!(cards.len(), 2, "the device was not asked twice");
    assert!(
      cards
        .last()
        .zip(applied)
        .is_some_and(|(last, apply_step)| apply_step < *last),
      "the device was asked about the checks before it had the release they run against"
    );
  }

  #[test]
  fn a_device_on_an_older_toolchain_is_told_to_update_before_a_minute_is_spent_here() {
    let Ok(said) = run_with(
      &["root@handheld", "--yes"],
      vec![
        Step::Opened,
        Step::Success(".git"),
        Step::Custom(DeployingEvent::Took),
        Step::Success(""),
        Step::Success("abc123"),
        Step::Success(""),
        Step::Success(""),
        Step::Success(TOOLCHAIN),
        Step::Success("cargo 1.97.2 (0a1b2c3d4 2026-07-02)"),
      ],
    );

    let Ok(tree) = deploy_tree();
    let Ok(must_hold) = gate(&tree);

    assert_eq!(said.pushes, 0);
    assert!(
      said
        .failure
        .as_deref()
        .is_some_and(|why| why.contains("pacman -Syu")),
      "{:?}",
      said.failure
    );
    assert!(
      !said.asks.contains(&must_hold),
      "the device could not have built it and this machine went on to spend minutes proving itself"
    );
  }

  #[test]
  fn a_toolchain_is_compared_by_its_numbers_and_newer_on_the_device_is_enough() {
    let Ok(same) = toolchain(Toolchains {
      here: TOOLCHAIN,
      device: TOOLCHAIN,
    });
    let Ok(newer) = toolchain(Toolchains {
      here: TOOLCHAIN,
      device: "cargo 1.100.0 (1 2026-12-01)",
    });
    let Ok(beta) = toolchain(Toolchains {
      here: TOOLCHAIN,
      device: "cargo 1.98.0-beta.3 (1 2026-07-30)",
    });
    let Ok(unread) = toolchain(Toolchains {
      here: TOOLCHAIN,
      device: "bash: cargo: command not found",
    });

    assert_eq!(
      (same, newer, unread),
      (Toolchain::Enough, Toolchain::Enough, Toolchain::Unread)
    );
    assert_eq!(
      beta,
      Toolchain::Enough,
      "a beta of the same release is read as that release"
    );
  }
}
