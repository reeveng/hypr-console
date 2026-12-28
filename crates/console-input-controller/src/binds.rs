//! The keyboard half of the table, handed to the compositor.
//!
//! A press on the pad is this daemon's to act on. A press on a keyboard is not,
//! and the reason is the one the lua binds were written under: a chord has to
//! be swallowed, or the key lands in whatever window has focus as well as doing
//! what it was bound to. The compositor is what can swallow one -- it owns
//! modifier state and it decides what reaches a window -- so what is here turns
//! rows of the table into `hl.bind` and hands them over.
//!
//! NoOne writes a bind. The table is the whole of the answer, and this is a
//! rendering of it, pushed at startup and again whenever `buttons.toml`
//! changes. That is what keeps a move immediate: a job moved onto Super and J
//! is on Super and J before the thumb is off the row, with no apply and no
//! reload.
//!
//! ## Through eval, because the config is lua
//!
//! This was `hyprctl keyword bind` and it never once worked. A lua config
//! swaps the parser, and the swapped parser answers *keyword can't work with
//! non-legacy parsers* and exits zero, so every bind this desktop rendered was
//! refused by a compositor that then said it had taken them. The daemon was
//! up, the table was right, the rendering was right, and the keys did nothing
//! -- which is the shape of fault this whole crate is arranged against, and it
//! survived because the one thing no one asked was the compositor itself.
//! `console-compositor` knows that sentence for a refusal now, and the checks
//! ask what is held rather than what was sent.
//!
//! A bind uses `hl.bind`, with the dispatcher from the same typed action
//! a pad sends to the compositor. Programs use `hl.dsp.exec_cmd`. The
//! options are `locked` and `repeating`.
//!
//! `locked` where the job answers with the screen locked and `repeating` where
//! holding it goes on stepping -- both read off `Action` rather than written
//! here, so the volume keys repeat because volume repeats and not because
//! someone remembered to say so.
//!
//! ## And what it carries for us
//!
//! A `description`, which is the row and the keys it is on. It is the only
//! part of a bind that survives the round trip: asked what it is holding, a
//! compositor with a lua config answers `__lua` for every dispatcher and a
//! handle for every argument, and a bind named by keycode comes back with no
//! key on it at all. The modifiers and the description are what is left, so
//! the description carries what the modifiers cannot -- which key -- and
//! [`kept`] is how the daemon learns that a reload threw the binds away,
//! rather than being told by someone whose screen would not come back on.
//!
//! ## When it is asked again
//!
//! A reload keeps only what a file holds, and none of these are in one, so
//! `hyprctl reload` -- or a compositor restarted under a daemon that was not
//! -- leaves the table saying one thing and the machine holding nothing.
//! [`worth_asking_after`] is the line that says so: the compositor announces
//! `configreloaded` on its own socket, and getting onto that socket counts as
//! one too, because a connection that has just been made is a stretch this
//! daemon was not watching. What follows is not a blind push. The compositor
//! is asked what it is holding and only what is missing is sent, so an event
//! that meant nothing costs one question and changes nothing, and an event
//! that never arrives is the only way to stay broken.
//!
//! It was going to be a poll, and the argument against a cadence is the usual
//! one: a number of seconds is an assumption about a fault no one has timed.
//! The power key is the row with the most riding on this -- a screen that will
//! not come back is the state a person cannot see their way out of -- and the
//! honest answer for it is not a shorter interval, it is asking at the moment
//! the compositor says the thing that causes it.
//!
//! The slug alone would not do it. A job can be on two keys at once -- the
//! on-screen keyboard is on Super and K and on the key a board marks
//! calculator -- and two binds a compositor cannot tell apart are two binds
//! this cannot put back one at a time.
//!
//! ## What the machine holds is the only baseline
//!
//! This asked what it had handed over rather than what the machine has, and at
//! startup it had handed over nothing -- so a daemon coming up beside a
//! compositor that was already holding every one of these pushed the whole
//! table on top of itself. A bind does not replace a bind: Hyprland keeps a
//! vector of them and fires every entry a press matches, so the second copy is
//! the volume rocker stepping twice and raising two cards, and the hundred and
//! twenty-fourth is a press no one can use.
//!
//! Nothing said this either. The daemon was up, the table was right, the
//! rendering was right, and every key did the right thing more times than it
//! was asked -- the same shape of fault as the refusal above, arrived at from
//! the other end: the one thing no one asked was how many.
//!
//! What restarts the daemon is the ordinary business of the device. An apply
//! stops and starts it, and so does every device run of the checks, while the
//! compositor stays up across all of them -- so this is not a rare state, it is
//! the state the device is in by the end of an afternoon.
//!
//! So the count is what is read. A key held once is left alone, a key held not
//! at all is bound, and a key held more than once is unbound and bound again.
//! `hl.unbind` erases every entry on the key rather than the first of them,
//! which is what makes that last one converge on a machine already holding a
//! hundred copies rather than merely stopping the next one arriving.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use std::collections::HashSet;

use console_compositor::{BindingFlag, Script, TileChange, TileEdge};
use console_compositor::{events::CompositorEvent, socket::Connection};
use console_core_computer_concepts::Equality;
use console_core_external_programs::shell;
use console_core_never::Never;
use console_input_bindings::bound::{Binding, Input, Played};
use console_input_bindings::keys;
use console_operating_system::Effect;

use crate::actions::{ButtonPress, LockBehavior, MappedTask, RepeatMode, Table};
use crate::effect::{self, CompositorAction};

const COLUMN: &str = " [column]";
const NATIVE: &str = " [dispatcher]";
const WORKSPACE_POSITION: &str = " [workspace position]";

const ON: &str = "on";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BindingAction {
  Run(String),
  Dispatch(CompositorAction),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyBinding {
  pub shortcut: console_compositor::native::Shortcut,
  pub pressed: effect::Effect,
  pub keys: String,
  pub held: u64,
  pub action: BindingAction,
  pub about: String,
  pub locked: LockBehavior,
  pub repeats: RepeatMode,
}

impl KeyBinding {
  fn description(&self) -> Result<String, Never> {
    Ok(match self.action {
      BindingAction::Run(_) => self.about.clone(),
      BindingAction::Dispatch(CompositorAction::Tile(TileChange::Place {
        edge: TileEdge::Beside,
        ..
      })) => {
        format!("{}{COLUMN}", self.about)
      }
      BindingAction::Dispatch(_) => format!("{}{NATIVE}", self.about),
    })
  }

  pub fn bind_command(&self) -> Result<Script, Never> {
    let Ok(description) = self.description();
    let action = match &self.action {
      BindingAction::Run(command) => console_compositor::BindingAction::Run(command),
      BindingAction::Dispatch(action) => console_compositor::BindingAction::Dispatch(*action),
    };
    let Ok(flags) = bind_flags(self.locked, self.repeats);

    console_compositor::Binding {
      keys: &self.keys,
      description: &description,
      action,
      flags: &flags,
    }
    .script()
  }

  pub fn unbind_command(&self) -> Result<Script, Never> {
    console_compositor::unbind(&self.keys)
  }
}

fn bind_flags(locked: LockBehavior, repeats: RepeatMode) -> Result<Vec<BindingFlag>, Never> {
  let mut flags = Vec::new();

  match locked {
    LockBehavior::EvenThen => flags.push(BindingFlag::Locked),
    LockBehavior::Unlocked => {}
  }

  match repeats {
    RepeatMode::WhileHeld => flags.push(BindingFlag::Repeating),
    RepeatMode::Once => {}
  }

  Ok(flags)
}

pub fn desired_binds(table: &Table) -> Result<Vec<KeyBinding>, Never> {
  let Ok(every) = table.every();
  let mut wanted: Vec<KeyBinding> = Vec::new();

  for (job, bound) in every {
    for one in bound.iter().reject(|one| one.on != Input::Keyboard) {
      let Ok(step) = one_bind(job, one);

      match step {
        BindStep::Skip => {}
        BindStep::Keep(binding) => wanted.push(binding),
      }
    }
  }

  Ok(wanted)
}

enum BindStep {
  Skip,
  Keep(KeyBinding),
}

fn one_bind(job: &MappedTask, one: &Binding) -> Result<BindStep, Never> {
  let Ok(played) = one.played();

  match played {
    Played::ByNothing => Ok(BindStep::Skip),
    Played::ByAPress => keyed_bind(job, one),
  }
}

fn keyed_bind(job: &MappedTask, one: &Binding) -> Result<BindStep, Never> {
  let Ok(keys) = key_combo(one);

  match keys {
    Some(keys_2) => held_bind(job, one, keys_2),
    None => Ok(BindStep::Skip),
  }
}

fn held_bind(job: &MappedTask, one: &Binding, keys: String) -> Result<BindStep, Never> {
  let Ok(held) = keys::mask(&one.held);

  match held {
    Some(held_2) => action_bind(job, one, keys, held_2),
    None => Ok(BindStep::Skip),
  }
}

fn action_bind(
  job: &MappedTask,
  one: &Binding,
  keys: String,
  held: u64,
) -> Result<BindStep, Never> {
  let Ok(does) = job.action.does(ButtonPress::Down);
  let Ok(key) = keys::code(&one.pressed);

  match (key, does) {
    (Some(key_code), Some(action)) => pressed_action(job, keys, held, key_code.0, action),
    _ => Ok(BindStep::Skip),
  }
}

fn pressed_action(
  job: &MappedTask,
  keys: String,
  held: u64,
  code: u16,
  pressed: effect::Effect,
) -> Result<BindStep, Never> {
  let action = match &pressed {
    effect::Effect::Run(arguments) => {
      let Ok(words) = shell::join(arguments);

      BindingAction::Run(words)
    }
    effect::Effect::Dispatch(action) => BindingAction::Dispatch(*action),
    effect::Effect::Frame(_) | effect::Effect::Tell(_) | effect::Effect::Input(_) => {
      return Ok(BindStep::Skip);
    }
  };
  let Ok(locked) = job.action.locked();
  let Ok(repeats) = job.action.repeats();
  let Ok(about) = bind_name(job, &keys);

  Ok(BindStep::Keep(KeyBinding {
    shortcut: console_compositor::native::Shortcut {
      code,
      held,
      about: Box::from(about.as_str()),
      locked,
      repeating: repeats,
    },
    pressed,
    keys,
    held,
    action,
    about,
    locked,
    repeats,
  }))
}

fn bind_name(job: &MappedTask, keys: &str) -> Result<String, Never> {
  Ok(format!("{} {ON} {keys}", job.slug))
}

fn key_combo(binding: &Binding) -> Result<Option<String>, Never> {
  keys::bind(&binding.held, &binding.pressed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worth {
  Querying,
  Ignoring,
}

pub fn worth_asking_after(line: &str) -> Result<Worth, Never> {
  let Ok(stirred) = console_compositor::events::read(line);

  Ok(match stirred {
    CompositorEvent::ConfigurationReloaded => Worth::Querying,
    CompositorEvent::WindowOpened(_)
    | CompositorEvent::WindowClosed(_)
    | CompositorEvent::WindowRenamed(_)
    | CompositorEvent::WindowMoved
    | CompositorEvent::WindowFloated
    | CompositorEvent::WindowPinned
    | CompositorEvent::WindowFilled
    | CompositorEvent::LayerOpened
    | CompositorEvent::LayerClosed
    | CompositorEvent::WorkspaceChanged
    | CompositorEvent::ScreenFocused
    | CompositorEvent::WindowFocused
    | CompositorEvent::Ignored => Worth::Ignoring,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Went {
  Through,
  Nowhere,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holding {
  These(Vec<console_compositor::BoundKey>),
  HyprctlError(String),
}

pub fn current_binds() -> Result<Holding, Never> {
  console_compositor::LocalCompositor::run(current_binds_with())
}

#[must_use = "this effect does nothing until it is run"]
pub fn current_binds_with<Dependency: Connection>() -> impl Effect<Holding, Never, Dependency> {
  |compositor: &mut Dependency| {
    Ok(
      match console_compositor::ask(console_compositor::Binds).run(compositor) {
        Ok(these) => Holding::These(these),
        Err(fault) => Holding::HyprctlError(fault.to_string()),
      },
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
  NotAtAll,
  Outdated,
  Once,
  Over,
}

pub fn holds(one: &KeyBinding, held: &[console_compositor::BoundKey]) -> Result<Holds, Never> {
  let Ok(description) = one.description();
  let Ok(former) = former_description(&description);
  let Ok(replaced) = replaced_shortcut(&one.about);
  let mut tally = HoldTally {
    current: 0,
    outdated: Stale::No,
  };

  for there in held.iter().reject(|there| there.held != one.held) {
    let Ok(()) = note_hold(
      there,
      one,
      &description,
      &Former {
        former: &former,
        replaced: &replaced,
      },
      &mut tally,
    );
  }

  Ok(match (tally.current, tally.outdated) {
    (0, Stale::No) => Holds::NotAtAll,
    (1, Stale::No) => Holds::Once,
    (0, Stale::Yes) => Holds::Outdated,
    _ => Holds::Over,
  })
}

#[derive(Clone, Copy)]
enum Stale {
  Yes,
  No,
}

struct HoldTally {
  current: u32,
  outdated: Stale,
}

struct Former<'a> {
  former: &'a Option<String>,
  replaced: &'a Option<String>,
}

fn note_hold(
  there: &console_compositor::BoundKey,
  one: &KeyBinding,
  description: &str,
  former: &Former<'_>,
  tally: &mut HoldTally,
) -> Result<(), Never> {
  match Equality::from(there.about == description) {
    Equality::Equal => {
      tally.current = tally.current.within_limits_add(1);

      Ok(())
    }
    Equality::Unequal => {
      let Ok(stale) = stale_about(there, one, former);

      match stale {
        Stale::Yes => tally.outdated = Stale::Yes,
        Stale::No => {}
      }

      Ok(())
    }
  }
}

impl From<bool> for Stale {
  fn from(stale: bool) -> Self {
    match stale {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn stale_about(
  there: &console_compositor::BoundKey,
  one: &KeyBinding,
  former: &Former<'_>,
) -> Result<Stale, Never> {
  let same_about = there.about == one.about;
  let former_about = former.former.as_deref() == Some(there.about.as_str());
  let replaced_about = former.replaced.as_ref().is_some_and(|previous| {
    there.about.as_str() == previous
      || there.about.strip_suffix(NATIVE) == Some(previous.as_str())
      || there.about.strip_suffix(WORKSPACE_POSITION) == Some(previous.as_str())
  });

  Ok(match Stale::from(same_about) {
    Stale::Yes => Stale::Yes,
    Stale::No => match Stale::from(former_about) {
      Stale::Yes => Stale::Yes,
      Stale::No => Stale::from(replaced_about),
    },
  })
}

fn replaced_shortcut(about: &str) -> Result<Option<String>, Never> {
  let (job, keys) = match about.split_once(" on ") {
    Some(binding) => binding,
    None => return Ok(None),
  };

  let Ok(previous) = previous_job(job);

  Ok(previous.map(|name| format!("{name} {ON} {keys}")))
}

fn previous_job(job: &str) -> Result<Option<&'static str>, Never> {
  Ok(Some(match job {
    "swap-window-up" => "swap-window-down",
    "swap-window-down" => "swap-window-up",
    "swap-window-left" => "carry-previous",
    "swap-window-right" => "carry-next",
    _ => return previous_stack_job(job),
  }))
}

fn previous_stack_job(job: &str) -> Result<Option<&'static str>, Never> {
  Ok(Some(match job {
    "tile-above-left" => "tile-above-right",
    "tile-below-left" => "tile-below-right",
    "tile-below-right" => "quick-workspace",
    _ => return Ok(None),
  }))
}

fn former_description(description: &str) -> Result<Option<String>, Never> {
  match description.strip_suffix(COLUMN) {
    Some(about) => return Ok(Some(format!("{about}{NATIVE}"))),
    None => {}
  }

  match description.strip_suffix(NATIVE) {
    Some(about) => Ok(Some(format!("{about}{WORKSPACE_POSITION}"))),
    None => former_screenshot(description),
  }
}

fn former_screenshot(description: &str) -> Result<Option<String>, Never> {
  let key = match description.strip_prefix("screenshot-area on ") {
    Some(key) => key,
    None => return Ok(None),
  };
  let Ok(print) = keys::bind(&[], "print");

  Ok(match Equality::from(Some(key) == print.as_deref()) {
    Equality::Equal => Some(format!("screenshot {ON} {key}")),
    Equality::Unequal => None,
  })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindCommand {
  Bound(KeyBinding),
  Unbind(KeyBinding),
}

impl BindCommand {
  pub fn command(&self) -> Result<Script, Never> {
    match self {
      BindCommand::Bound(one) => one.bind_command(),
      BindCommand::Unbind(one) => one.unbind_command(),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
  pub missing: u32,
  pub over: u32,
}

pub fn compare(wanted: &[KeyBinding], holding: &Holding) -> Result<Standing, Never> {
  let held = match holding {
    Holding::These(held) => held,
    Holding::HyprctlError(_) => {
      return Ok(Standing {
        missing: 0,
        over: 0,
      });
    }
  };

  let mut standing = Standing {
    missing: 0,
    over: 0,
  };

  for one in wanted {
    let Ok(()) = count_hold(one, held, &mut standing);
  }

  Ok(standing)
}

fn count_hold(
  one: &KeyBinding,
  held: &[console_compositor::BoundKey],
  standing: &mut Standing,
) -> Result<(), Never> {
  let Ok(holds) = holds(one, held);

  match holds {
    Holds::Once => Ok(()),
    Holds::NotAtAll | Holds::Outdated => {
      standing.missing = standing.missing.within_limits_add(1);

      Ok(())
    }
    Holds::Over => {
      standing.over = standing.over.within_limits_add(1);

      Ok(())
    }
  }
}

pub fn commands_to_send(
  wanted: &[KeyBinding],
  handed: &[KeyBinding],
  holding: &Holding,
) -> Result<Vec<BindCommand>, Never> {
  let held = match holding {
    Holding::These(held) => held,
    Holding::HyprctlError(_) => return unasked(wanted, handed),
  };

  let Ok(mut sent) = dropped(wanted, handed);

  for one in wanted {
    let Ok(()) = send_hold(one, held, &mut sent);
  }

  Ok(sent)
}

fn send_hold(
  one: &KeyBinding,
  held: &[console_compositor::BoundKey],
  sent: &mut Vec<BindCommand>,
) -> Result<(), Never> {
  let Ok(holds) = holds(one, held);

  match holds {
    Holds::Once => Ok(()),
    Holds::NotAtAll => {
      sent.push(BindCommand::Bound(one.clone()));

      Ok(())
    }
    Holds::Over | Holds::Outdated => {
      sent.push(BindCommand::Unbind(one.clone()));
      sent.push(BindCommand::Bound(one.clone()));

      Ok(())
    }
  }
}

fn unasked(wanted: &[KeyBinding], handed: &[KeyBinding]) -> Result<Vec<BindCommand>, Never> {
  let Ok(mut sent) = dropped(wanted, handed);
  let held: HashSet<&KeyBinding> = handed.iter().collect();

  for one in wanted.iter().reject(|one| held.contains(one)) {
    sent.push(BindCommand::Bound(one.clone()));
  }

  Ok(sent)
}

fn dropped(wanted: &[KeyBinding], handed: &[KeyBinding]) -> Result<Vec<BindCommand>, Never> {
  let asked: HashSet<&KeyBinding> = wanted.iter().collect();

  Ok(
    handed
      .iter()
      .reject(|one| asked.contains(one))
      .map(|one| BindCommand::Unbind(one.clone()))
      .collect(),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn send<Dependency: Connection>(
  sent: &[BindCommand],
) -> impl Effect<Went, Never, Dependency> {
  move |compositor: &mut Dependency| {
    let mut went = Went::Through;

    for one in sent {
      let Ok(said) = one.command();
      let Ok(done) = said.run().run(compositor);

      let Ok(through) = complained(done, &said);

      went = match (went, through) {
        (Went::Through, Went::Through) => Went::Through,
        (_, _) => Went::Nowhere,
      };
    }

    Ok(went)
  }
}

fn complained(said: console_compositor::DispatchResult, about: &Script) -> Result<Went, Never> {
  Ok(match said {
    console_compositor::DispatchResult::Success => Went::Through,
    console_compositor::DispatchResult::Failure(why) => {
      console_core_logging::warn!(
        "controller-desktop: the compositor would not take {about}: {why}"
      );

      Went::Nowhere
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  use console_core_number_conversion::fitted;
  use console_input_bindings::moved::Tasks;

  type Failure = Box<dyn std::error::Error>;

  const MOVED: &str = "[jobs]\nsettings = \"keyboard: super + j\"\n";

  fn defaults() -> Result<Vec<KeyBinding>, Never> {
    let Ok(table) = Table::ours();

    desired_binds(&table)
  }

  fn moved() -> Result<Vec<KeyBinding>, Failure> {
    let said = Tasks::read(MOVED)?;
    let Ok(table) = Table::of(&said);
    let Ok(now) = desired_binds(&table);

    Ok(now)
  }

  fn one<'a>(every: &'a [KeyBinding], keys: &str) -> Result<&'a KeyBinding, Failure> {
    let found = every
      .iter()
      .find(|bind| bind.keys == keys)
      .ok_or_else(|| format!("a bind on {keys}"))?;

    Ok(found)
  }

  fn keys_of((word, pressed): (&str, &str)) -> Result<String, Failure> {
    let held = vec![word.to_string()];
    let Ok(said) = keys::bind(&held, pressed);
    let said_2 = said.ok_or_else(|| format!("a key called {pressed}"))?;

    Ok(said_2)
  }

  fn tail(pressed: &str) -> Result<String, Failure> {
    let Ok(said) = keys::bind(&[], pressed);
    let said_2 = said.ok_or_else(|| format!("a key called {pressed}"))?;

    Ok(said_2)
  }

  fn holding(every: &[KeyBinding]) -> Result<Vec<console_compositor::BoundKey>, Never> {
    Ok(
      every
        .iter()
        .map(|bind| {
          let Ok(about) = bind.description();

          console_compositor::BoundKey {
            held: bind.held,
            named: String::new(),
            about,
          }
        })
        .collect(),
    )
  }

  fn these(every: &[KeyBinding]) -> Result<Holding, Never> {
    let Ok(held) = holding(every);

    Ok(Holding::These(held))
  }

  fn bound(sent: &[BindCommand]) -> Result<Vec<String>, Never> {
    Ok(
      sent
        .iter()
        .flat_map(|says| match says {
          BindCommand::Bound(one) => Some(one.about.clone()),
          BindCommand::Unbind(_) => None,
        })
        .collect(),
    )
  }

  fn unbound(sent: &[BindCommand]) -> Result<Vec<String>, Never> {
    Ok(
      sent
        .iter()
        .flat_map(|says| match says {
          BindCommand::Unbind(one) => Some(one.about.clone()),
          BindCommand::Bound(_) => None,
        })
        .collect(),
    )
  }

  #[test]
  fn a_job_on_a_key_is_a_bind_that_runs_what_the_job_runs() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let keys = keys_of(("super", "i"))?;
    let settings = one(&every, &keys)?;

    assert_eq!(
      settings.action,
      BindingAction::Run("settings-panel".to_string())
    );
    assert_eq!(settings.about, "settings on SUPER+code:31");

    Ok(())
  }

  #[test]
  fn super_w_dispatches_one_window_close_directly_to_the_compositor() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let keys = keys_of(("super", "w"))?;
    let close = one(&every, &keys)?;

    assert_eq!(
      close.action,
      BindingAction::Dispatch(CompositorAction::CloseWindow)
    );
    assert_eq!(
      close.pressed,
      effect::Effect::Dispatch(CompositorAction::CloseWindow)
    );
    assert_eq!(close.repeats, RepeatMode::Once);
    Ok(())
  }

  #[test]
  fn a_job_on_no_key_is_no_bind() {
    let Ok(every) = defaults();

    assert!(
      !every.iter().any(
        |bind| matches!(&bind.action, BindingAction::Run(runs) if runs == "console-put-away")
      ),
      "console-put-away is on the pad alone and has nothing to bind"
    );
  }

  #[test]
  fn a_word_with_room_in_it_is_handed_over_whole() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let a = tail("a")?;
    let sound = one(&every, &format!("SUPER+CTRL+{a}"))?;

    assert_eq!(
      sound.action,
      BindingAction::Run("settings-panel Sound".to_string())
    );

    Ok(())
  }

  #[test]
  fn an_existing_dispatch_key_is_rebound_without_leaving_the_old_bind() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let keys = keys_of(("super", "left"))?;
    let left = one(&every, &keys)?;
    let legacy = Holding::These(vec![console_compositor::BoundKey {
      held: left.held,
      named: String::new(),
      about: left.about.clone(),
    }]);
    let wanted = std::slice::from_ref(left);
    let Ok(sent) = commands_to_send(wanted, &[], &legacy);

    assert_eq!(
      sent,
      [
        BindCommand::Unbind(left.clone()),
        BindCommand::Bound(left.clone())
      ]
    );
    let Ok(command) = left.bind_command();
    let lua = command.to_string();

    assert!(
      lua.contains(r#"hl.dsp.focus({direction = "left"})"#),
      "{lua}"
    );
    assert!(!lua.contains("hl.dsp.exec_cmd"), "{lua}");

    let Ok(description) = left.description();
    let holding = Holding::These(vec![console_compositor::BoundKey {
      held: left.held,
      named: String::new(),
      about: description,
    }]);

    assert_eq!(commands_to_send(wanted, &[], &holding), Ok(Vec::new()));

    Ok(())
  }

  #[test]
  fn old_window_shortcuts_are_replaced_once_on_restart() -> Result<(), Failure> {
    let Ok(every) = defaults();

    for (letter, old) in [("h", "left"), ("l", "right"), ("j", "down"), ("k", "up")] {
      let key = tail(letter)?;
      let binding = one(&every, &format!("SUPER+SHIFT+{key}"))?;
      let mut held = console_compositor::BoundKey {
        held: binding.held,
        named: String::new(),
        about: format!("swap-window-{old} on {}{NATIVE}", binding.keys),
      };
      assert_eq!(
        holds(binding, std::slice::from_ref(&held)),
        Ok(Holds::Outdated)
      );
      let Ok(description) = binding.description();
      held.about = description;
      assert_eq!(holds(binding, &[held]), Ok(Holds::Once));
    }

    Ok(())
  }

  #[test]
  fn moving_the_top_row_replaces_the_action_using_u() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let u = tail("u")?;
    let left = one(&every, &format!("SUPER+SHIFT+{u}"))?;
    let legacy = Holding::These(vec![console_compositor::BoundKey {
      held: left.held,
      named: String::new(),
      about: format!("tile-above-right on {}{NATIVE}", left.keys),
    }]);

    assert_eq!(
      commands_to_send(std::slice::from_ref(left), &[], &legacy),
      Ok(vec![
        BindCommand::Unbind(left.clone()),
        BindCommand::Bound(left.clone())
      ])
    );

    Ok(())
  }

  #[test]
  fn what_answers_in_the_dark_says_so_and_what_repeats_says_that() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let (louder, mute_key) = prepare_louder()?;
    let browse = keys_of(("super", "b"))?;
    let volume = one(&every, &louder)?;
    let mute = one(&every, &mute_key)?;
    let browser = one(&every, &browse)?;
    let Ok(volume_command) = volume.bind_command();
    let Ok(mute_command) = mute.bind_command();
    let Ok(browser_command) = browser.bind_command();
    let volume_lua = volume_command.to_string();
    let mute_lua = mute_command.to_string();
    let browser_lua = browser_command.to_string();
    let locked = "locked = true";
    let repeating = "repeating = true";

    assert!(
      [locked, repeating]
        .into_iter()
        .all(|needle| volume_lua.contains(needle)),
      "{volume_lua}"
    );
    assert!(
      mute_lua.contains(locked) && !mute_lua.contains(repeating),
      "{mute_lua}"
    );
    assert!(
      [locked, repeating]
        .into_iter()
        .all(|needle| !browser_lua.contains(needle)),
      "{browser_lua}"
    );
    Ok(())
  }

  #[cfg(test)]
  fn prepare_louder() -> Result<(String, String), Failure> {
    let louder = tail("volume-up")?;
    let mute_key = tail("mute")?;
    Ok((louder, mute_key))
  }

  #[test]
  fn a_bind_is_lua_the_compositor_will_take() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let keys = keys_of(("super", "i"))?;
    let settings = one(&every, &keys)?;
    let Ok(said) = settings.bind_command();

    assert_eq!(
      said.to_string(),
      "hl.bind(\"SUPER+code:31\", hl.dsp.exec_cmd(\"settings-panel\"), \
             { description = \"settings on SUPER+code:31\" })"
    );

    let Ok(unsaid) = settings.unbind_command();

    assert_eq!(unsaid.to_string(), "hl.unbind(\"SUPER+code:31\")");

    Ok(())
  }

  #[test]
  fn numbered_shortcuts_replace_positional_binds_with_absolute_workspace_numbers()
  -> Result<(), Failure> {
    let Ok(every) = defaults();
    let key = keys_of(("super", "9"))?;
    let bind = one(&every, &key)?;
    let old = Holding::These(vec![console_compositor::BoundKey {
      held: bind.held,
      named: String::new(),
      about: format!("{}{WORKSPACE_POSITION}", bind.about),
    }]);

    assert_eq!(
      commands_to_send(std::slice::from_ref(bind), &[], &old),
      Ok(vec![
        BindCommand::Unbind(bind.clone()),
        BindCommand::Bound(bind.clone())
      ])
    );
    let Ok(script) = bind.bind_command();
    assert!(
      script
        .to_string()
        .contains("hl.dsp.focus({workspace = \"9\"})")
    );

    Ok(())
  }

  #[test]
  fn print_screen_drops_the_old_full_screenshot_binding() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let key = tail("print")?;
    let bind = one(&every, &key)?;
    let old = Holding::These(vec![console_compositor::BoundKey {
      held: bind.held,
      named: String::new(),
      about: format!("screenshot {ON} {key}"),
    }]);

    assert_eq!(
      commands_to_send(std::slice::from_ref(bind), &[], &old),
      Ok(vec![
        BindCommand::Unbind(bind.clone()),
        BindCommand::Bound(bind.clone())
      ])
    );

    Ok(())
  }

  #[test]
  fn moving_a_job_moves_the_bind_and_leaves_the_rest_alone() -> Result<(), Failure> {
    let now = moved()?;
    let onto = keys_of(("super", "j"))?;
    let off = keys_of(("super", "i"))?;
    let browser = keys_of(("super", "b"))?;
    let keys: Vec<&str> = now.iter().map(|bind| bind.keys.as_str()).collect();

    assert!(keys.contains(&onto.as_str()));
    assert!(!keys.contains(&off.as_str()));
    assert!(
      keys.contains(&browser.as_str()),
      "the browser is where it was"
    );

    Ok(())
  }

  #[test]
  fn nothing_that_only_sends_a_key_is_handed_over() {
    let Ok(every) = defaults();

    assert!(
      !every
        .iter()
        .any(|bind| matches!(&bind.action, BindingAction::Run(runs) if runs.is_empty())),
      "a bind that runs nothing is a key that does nothing"
    );
  }

  #[test]
  fn no_two_binds_look_the_same_to_the_compositor() {
    let Ok(every) = defaults();
    let mut seen = std::collections::BTreeSet::new();

    let mut chords = std::collections::BTreeSet::new();

    for bind in &every {
      assert!(
        chords.insert((bind.shortcut.code, bind.shortcut.held)),
        "duplicate native shortcut for {}",
        bind.about
      );
      assert!(
        seen.insert(&bind.about),
        "{:?} names two binds, and neither can be put back alone",
        bind.about
      );
    }

    let keyboard: Vec<&KeyBinding> = every
      .iter()
      .reject(|bind| !bind.about.starts_with("keyboard "))
      .collect();

    assert_eq!(
      keyboard.len(),
      2,
      "the keyboard is the job that is on two keys at once"
    );
  }

  #[test]
  fn a_compositor_that_threw_them_away_is_handed_every_one_of_them() {
    let Ok(every) = defaults();
    let Ok(sent) = commands_to_send(&every, &[], &Holding::These(Vec::new()));
    let Ok(bound) = bound(&sent);
    let Ok(unbound) = unbound(&sent);

    assert_eq!(bound.len(), every.len(), "nothing held is everything sent");
    assert!(unbound.is_empty(), "there is nothing there to take off");
  }

  #[test]
  fn a_compositor_already_holding_them_is_handed_nothing_at_startup() {
    let Ok(every) = defaults();
    let Ok(holding) = these(&every);
    let Ok(sent) = commands_to_send(&every, &[], &holding);

    assert!(
      sent.is_empty(),
      "a daemon starting beside a compositor that holds these pushed them again: {sent:?}"
    );
  }

  #[test]
  fn a_key_held_more_than_once_is_taken_off_and_put_back_once() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let louder = tail("volume-up")?;
    let twice = one(&every, &louder)?;
    let Ok(mut held) = holding(&every);
    let Ok(again) = holding(std::slice::from_ref(twice));

    held.extend(again);

    let Ok(sent) = commands_to_send(&every, &every, &Holding::These(held));
    let Ok(unbound) = unbound(&sent);
    let Ok(bound) = bound(&sent);

    assert_eq!(unbound, std::slice::from_ref(&twice.about));
    assert_eq!(bound, std::slice::from_ref(&twice.about));

    let before_given: Vec<&BindCommand> = sent
      .iter()
      .take_while(|says| **says != BindCommand::Bound(twice.clone()))
      .collect();

    assert!(
      before_given.contains(&&BindCommand::Unbind(twice.clone())),
      "it goes back on after it comes off, not before"
    );

    Ok(())
  }

  #[test]
  fn how_many_are_missing_and_how_many_are_doubled_is_said_apart() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let louder = tail("volume-up")?;
    let twice = one(&every, &louder)?;
    let others: Vec<KeyBinding> = every
      .iter()
      .reject(|bind| bind.about == twice.about)
      .cloned()
      .collect();
    let Ok(mut held) = holding(&others);
    let Ok(again) = holding(&[twice.clone(), twice.clone()]);

    held.extend(again);

    let Ok(doubled) = compare(&every, &Holding::These(held));

    assert_eq!(doubled.over, 1);
    assert_eq!(doubled.missing, 0);

    let Ok(nothing_held) = compare(&every, &Holding::These(Vec::new()));
    let Ok(all) = fitted::<_, u32>(every.len());

    assert_eq!(nothing_held.missing, all);
    assert_eq!(nothing_held.over, 0);

    Ok(())
  }

  #[test]
  fn a_bind_moved_onto_another_key_is_taken_off_the_key_it_was_on() -> Result<(), Failure> {
    let Ok(every) = defaults();
    let off = keys_of(("super", "i"))?;
    let onto = keys_of(("super", "j"))?;
    let was = one(&every, &off)?;
    let now = moved()?;
    let is = one(&now, &onto)?;
    let Ok(holding) = these(&every);
    let Ok(sent) = commands_to_send(&now, &every, &holding);
    let Ok(unbound) = unbound(&sent);
    let Ok(bound) = bound(&sent);

    assert!(
      unbound.contains(&was.about),
      "the key it left is not put back"
    );
    assert!(
      bound.contains(&is.about),
      "the key it moved onto is not handed over"
    );

    Ok(())
  }

  #[test]
  fn a_compositor_that_will_not_say_is_taken_at_its_last_word() {
    let Ok(every) = defaults();
    let would_not = Holding::HyprctlError("no socket".to_string());
    let Ok(again) = commands_to_send(&every, &every, &would_not);

    assert!(
      again.is_empty(),
      "what cannot be counted is left where it was: {again:?}"
    );

    let Ok(first) = commands_to_send(&every, &[], &would_not);
    let Ok(bound) = bound(&first);

    assert_eq!(bound.len(), every.len(), "a first push still goes out");
  }
}
