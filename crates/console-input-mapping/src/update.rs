//! What a press on the setup screen decides.
//!
//! Two of the three things this screen does write the file every button on the
//! front of the machine is read out of, and the rule that matters is that a
//! press is never one of them: putting every button back asks first, and only
//! the answer writes. The first-run write is the same rule from the other
//! side -- `--first` is the desktop saying no one has answered yet, and a
//! table already on disk is someone who has, so the flag alone is not enough
//! to overwrite one.
//!
//! Where the table is comes in as a word, because it is under `HOME` and this
//! is not allowed to look. A machine that will not say whose buttons these are
//! hands over no word at all, and that is a state of its own rather than an
//! empty path carried around as though it were somewhere: an empty path is a
//! write that goes nowhere and reports nothing. `Nowhere` writes nothing and
//! the first press says why.

use console_core_internal_programs::InternalProgram;

use crate::Unmapped;
use console_core_arguments::{Flag, Presence, Takes};
use console_core_never::Never;
use console_core_schema::Codec;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_input_bindings::{Shortcuts, Tasks};
use console_input_controller::actions::special_workspace_job;
use console_program_contract::{Command, Effect, Event, FilePath, Notification};

use crate::rows::{Part, question};

pub const INPUT_BINDING_PROMPT: InternalProgram = InternalProgram::InputBindingPrompt;

pub const NOWHERE: &str = "Can't identify this controller";
pub const REGISTER_SPECIAL_WORKSPACE: Flag = Flag {
  spelling: "--add-special-workspace",
  takes: Takes::Value("NAME"),
  about: "add a named special workspace to the shortcut table",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
  Write,
  Leave,
}

impl Empty {
  pub fn of(first: Presence) -> Result<Self, Never> {
    Ok(match first {
      Presence::Present => Empty::Write,
      Presence::Absent => Empty::Leave,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setting {
  Stopped,
  Nowhere,
  Initial { at: FilePath, empty: Empty },
  Set { at: FilePath },
  ConfirmingRestore { at: FilePath },
  NamingSpecialWorkspace { at: FilePath },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingEvent {
  Requested(Part),
  Restore,
  Sure,
  Cancel,
  AddSpecialWorkspace,
  SpecialWorkspaceNamed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingEffect {
  Notify(String),
  Defaults(Defaults),
  Sure,
  AskForWorkspaceName,
  RegisterSpecialWorkspace(Command),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Defaults {
  Initialize(FilePath),
  Restore(FilePath),
}

#[doc = "First run may create a missing table. A confirmed reset may replace it."]
#[doc = "Both operations must publish atomically and leave existing data intact on refusal."]
pub trait ShortcutStorage {
  fn initialize(&mut self, at: &FilePath, contents: &str) -> Result<(), Unmapped>;

  fn restore(&mut self, at: &FilePath, contents: &str) -> Result<(), Unmapped>;
}

impl Defaults {
  #[must_use = "run with the shortcut storage authorized for this editor"]
  pub fn save<S: ShortcutStorage>(&self) -> impl console_core_schema::Effect<(), Unmapped, S> {
    move |storage: &mut S| {
      let contents = Shortcuts
        .encode(&Tasks::default())
        .map_err(Unmapped::Defaults)?;

      match self {
        Self::Initialize(at) => storage.initialize(at, &contents),
        Self::Restore(at) => storage.restore(at, &contents),
      }
    }
  }
}

impl EffectDependencies for MappingEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Defaults(_) => &[Service::FileSystem],
      Self::Notify(_) => &[Service::Notifications],
      Self::Sure | Self::AskForWorkspaceName => &[Service::Panels],
      Self::RegisterSpecialWorkspace(_) => &[Service::Process],
    })
  }
}

pub struct Setup;

#[doc = "Owner = the mapping editor owns its selected file and pending dialog"]
#[doc = "Lifetime = 1 turn per editor event"]
#[doc = "Cost = 1 file write per confirmed change"]
#[doc = "Failure = notify the user when storage is unavailable"]
#[doc = "Recovery = ask for confirmation before replacing mappings"]
#[doc = "Late events = consume a reply only in the matching dialog state"]
#[doc = "Authorize Initialize by runtime -> none"]
#[doc = "Authorize Chosen by runtime -> none"]
#[doc = "Authorize Custom by editor controls -> Custom, Run, Notify"]
#[doc = "Authorize Modified by runtime -> none"]
#[doc = "Authorize Opened by editor driver -> Custom"]
#[doc = "Authorize Replied by runtime -> none"]
#[doc = "Authorize Stopping by runtime -> none"]
#[doc = "Authorize Tick by runtime -> none"]
#[doc = "Authorize Written by runtime -> none"]
#[doc = "Forbid Fork, Interrupt, Print, Prompt, Spawn, Stop, Stream, Subscribe, Unsubscribe, Write"]
impl MultiEffectMachine for Setup {
  type Input = Setting;
  type State = Setting;
  type Request = Event<MappingEvent>;
  type Effect = Effect<MappingEffect>;

  fn initialize(
    setting: &Setting,
    _previous: Option<Setting>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Setting, Never> {
    let Ok(opening) = Transition::without_effects(setting.clone());

    opening.offered(effects)
  }

  fn handle(
    state: Setting,
    event: Event<MappingEvent>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Setting, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

type Decision = Transition<Setting, Effect<MappingEffect>>;

fn decide(state: &Setting, event: &Event<MappingEvent>) -> Result<Decision, Never> {
  match event {
    Event::Stopping => Transition::without_effects(Setting::Stopped),
    Event::Opened => match state {
      Setting::Initial { at, empty } => opened_initial(at, empty),
      Setting::Set { .. }
      | Setting::ConfirmingRestore { .. }
      | Setting::NamingSpecialWorkspace { .. }
      | Setting::Nowhere
      | Setting::Stopped => unchanged(state),
    },
    Event::Custom(heard) => editor_event(state, heard),
    Event::Modified(_)
    | Event::Tick(_, _)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_) => unchanged(state),
  }
}

fn editor_event(state: &Setting, heard: &MappingEvent) -> Result<Decision, Never> {
  match state {
    Setting::Initial { .. } | Setting::Stopped => unchanged(state),
    Setting::Set { at } => decide_set_custom(at, state, heard),
    Setting::ConfirmingRestore { at } => confirming(at, state, heard),
    Setting::NamingSpecialWorkspace { at } => named_event(at, state, heard),
    Setting::Nowhere => {
      let Ok(notice) = Notification::of(NOWHERE);
      Transition::new(Setting::Nowhere, vec![Effect::Notify(notice)])
    }
  }
}

fn unchanged(state: &Setting) -> Result<Decision, Never> {
  Transition::without_effects(state.clone())
}

fn opened_initial(at: &FilePath, empty: &Empty) -> Result<Decision, Never> {
  let effects = match empty {
    Empty::Write => vec![Effect::Custom(MappingEffect::Defaults(
      Defaults::Initialize(at.clone()),
    ))],
    Empty::Leave => Vec::new(),
  };

  Transition::new(Setting::Set { at: at.clone() }, effects)
}

fn decide_set_custom(
  at: &FilePath,
  state: &Setting,
  heard: &MappingEvent,
) -> Result<Decision, Never> {
  match heard {
    MappingEvent::Requested(part) => requested(state, part),
    MappingEvent::Restore => Transition::new(
      Setting::ConfirmingRestore { at: at.clone() },
      vec![Effect::Custom(MappingEffect::Sure)],
    ),
    MappingEvent::Sure | MappingEvent::Cancel => unchanged(state),
    MappingEvent::AddSpecialWorkspace => Transition::new(
      Setting::NamingSpecialWorkspace { at: at.clone() },
      vec![Effect::Custom(MappingEffect::AskForWorkspaceName)],
    ),
    MappingEvent::SpecialWorkspaceNamed(_) => unchanged(state),
  }
}

fn requested(state: &Setting, part: &Part) -> Result<Decision, Never> {
  let Ok(asked) = question(part);
  let Ok(word) = part.on.word();
  let Ok(prompt) = Command::internal(INPUT_BINDING_PROMPT, &[&part.slug, word]);

  Transition::new(
    state.clone(),
    vec![
      Effect::Custom(MappingEffect::Notify(asked)),
      Effect::Run(prompt),
    ],
  )
}

fn confirming(at: &FilePath, state: &Setting, heard: &MappingEvent) -> Result<Decision, Never> {
  match heard {
    MappingEvent::Sure => Transition::new(
      Setting::Set { at: at.clone() },
      vec![Effect::Custom(MappingEffect::Defaults(Defaults::Restore(
        at.clone(),
      )))],
    ),
    MappingEvent::Cancel => Transition::without_effects(Setting::Set { at: at.clone() }),
    MappingEvent::Requested(_)
    | MappingEvent::Restore
    | MappingEvent::AddSpecialWorkspace
    | MappingEvent::SpecialWorkspaceNamed(_) => unchanged(state),
  }
}

fn named_event(at: &FilePath, state: &Setting, heard: &MappingEvent) -> Result<Decision, Never> {
  match heard {
    MappingEvent::SpecialWorkspaceNamed(name) => named_workspace(at, name),
    MappingEvent::Cancel => Transition::without_effects(Setting::Set { at: at.clone() }),
    MappingEvent::Requested(_)
    | MappingEvent::Restore
    | MappingEvent::Sure
    | MappingEvent::AddSpecialWorkspace => unchanged(state),
  }
}

fn named_workspace(at: &FilePath, name: &str) -> Result<Decision, Never> {
  let Ok(workspace) = special_workspace_job(name);

  let effect = match workspace {
    Some(_job) => {
      let Ok(register) = Command::internal(
        INPUT_BINDING_PROMPT,
        &[REGISTER_SPECIAL_WORKSPACE.spelling, name],
      );

      MappingEffect::RegisterSpecialWorkspace(register)
    }
    None => MappingEffect::Notify(
      "Enter a separate special workspace name. Quick Workspace has its own shortcut row."
        .to_owned(),
    ),
  };

  Transition::new(
    Setting::Set { at: at.clone() },
    vec![Effect::Custom(effect)],
  )
}

#[cfg(test)]
mod tests {
  use console_core_state_machine::run;

  use super::*;

  #[derive(Default)]
  struct FirstRunOnly {
    saved: Option<(FilePath, Tasks)>,
  }

  impl ShortcutStorage for FirstRunOnly {
    fn initialize(&mut self, at: &FilePath, contents: &str) -> Result<(), Unmapped> {
      let tasks = Shortcuts.decode(contents).map_err(Unmapped::Defaults)?;
      self.saved.get_or_insert_with(|| (at.clone(), tasks));
      Ok(())
    }

    fn restore(&mut self, _at: &FilePath, _contents: &str) -> Result<(), Unmapped> {
      Err(Unmapped::NoOnes)
    }
  }

  #[test]
  fn an_alternate_store_can_refuse_replacement_without_losing_the_existing_table()
  -> Result<(), Box<dyn std::error::Error>> {
    use console_core_schema::Effect;

    let at = FilePath::from("/settings");
    let mut store = FirstRunOnly::default();
    let first = Defaults::Initialize(at.clone());
    let pending = first.save();
    assert_eq!(store.saved, None);
    pending.run(&mut store)?;
    assert_eq!(store.saved, Some((at.clone(), Tasks::default())));
    let original = Shortcuts.decode("[jobs]\nmenu = 'a'")?;
    store.saved = Some((at.clone(), original.clone()));
    first.save().run(&mut store)?;
    let reset = Defaults::Restore(at.clone());
    assert!(matches!(
      reset.save().run(&mut store),
      Err(Unmapped::NoOnes)
    ));
    assert_eq!(store.saved, Some((at, original)));
    Ok(())
  }

  fn table(at: &str, empty: Empty) -> Result<Setting, Never> {
    Ok(Setting::Initial {
      at: FilePath::from(at),
      empty,
    })
  }

  fn opened(setting: &Setting) -> Result<Vec<Effect<MappingEffect>>, Never> {
    let Ok(said) = run::<Setup>(setting, &[Event::Opened]);

    said.effects()
  }

  fn pressing(
    setting: &Setting,
    heard: &[MappingEvent],
  ) -> Result<Vec<Effect<MappingEffect>>, Never> {
    let mut words_said = vec![Event::Opened];

    words_said.extend(heard.iter().cloned().map(Event::Custom));

    let Ok(said) = run::<Setup>(setting, &words_said);

    said.effects()
  }

  fn part() -> Result<Part, Never> {
    Ok(Part {
      slug: "open-the-menu".to_string(),
      action: console_input_controller::actions::MappedAction::Builtin(
        console_input_controller::actions::Action::Menu,
      ),
      does: "Open the menu".to_string(),
      on: console_input_bindings::bound::Input::Pad,
      plays: Vec::new(),
      compared_to_defaults: console_core_schema::Equivalence::Equal,
    })
  }

  #[test]
  fn adding_a_workspace_requests_a_name_before_starting_the_save_task() {
    let Ok(initial) = table("/somewhere", Empty::Leave);
    let Ok(asked) = pressing(
      &initial,
      &[
        MappingEvent::SpecialWorkspaceNamed("stale".to_owned()),
        MappingEvent::AddSpecialWorkspace,
        MappingEvent::SpecialWorkspaceNamed("special:research notes".to_owned()),
      ],
    );
    let Ok(command) = Command::internal(
      INPUT_BINDING_PROMPT,
      &[
        REGISTER_SPECIAL_WORKSPACE.spelling,
        "special:research notes",
      ],
    );

    assert_eq!(
      asked,
      [
        Effect::Custom(MappingEffect::AskForWorkspaceName),
        Effect::Custom(MappingEffect::RegisterSpecialWorkspace(command)),
      ]
    );
  }

  #[test]
  fn a_first_run_with_nothing_written_writes_the_empty_table() {
    let Ok(first) = table("/home/someone/.config/console/buttons.toml", Empty::Write);
    let Ok(said) = opened(&first);
    assert_eq!(
      said,
      vec![Effect::Custom(MappingEffect::Defaults(
        Defaults::Initialize(FilePath::from("/home/someone/.config/console/buttons.toml"),)
      ))]
    );
  }

  #[test]
  fn opening_it_the_ordinary_way_writes_nothing() {
    let Ok(ordinary) = table("/somewhere", Empty::Leave);

    assert_eq!(opened(&ordinary), Ok(Vec::new()));
  }

  #[test]
  fn putting_them_back_asks_before_it_writes() {
    let Ok(somewhere) = table("/somewhere", Empty::Leave);
    let Ok(asked) = pressing(&somewhere, &[MappingEvent::Restore]);

    assert_eq!(asked, vec![Effect::Custom(MappingEffect::Sure)]);

    let Ok(answered) = pressing(&somewhere, &[MappingEvent::Restore, MappingEvent::Sure]);
    assert_eq!(
      answered.last(),
      Some(&Effect::Custom(MappingEffect::Defaults(Defaults::Restore(
        FilePath::from("/somewhere")
      ))))
    );
  }

  #[test]
  fn confirmation_is_bound_to_one_pending_restore() {
    let Ok(setting) = table("/original", Empty::Leave);
    let Ok(heard) = pressing(
      &setting,
      &[
        MappingEvent::Sure,
        MappingEvent::Restore,
        MappingEvent::Cancel,
        MappingEvent::Sure,
        MappingEvent::Restore,
        MappingEvent::Sure,
        MappingEvent::Sure,
      ],
    );
    assert_eq!(
      heard,
      [
        Effect::Custom(MappingEffect::Sure),
        Effect::Custom(MappingEffect::Sure),
        Effect::Custom(MappingEffect::Defaults(Defaults::Restore(FilePath::from(
          "/original"
        )))),
      ]
    );
  }

  #[test]
  fn stopping_revokes_pending_confirmation() {
    let Ok(setting) = table("/original", Empty::Leave);
    let Ok(result) = run::<Setup>(
      &setting,
      &[
        Event::Opened,
        Event::Custom(MappingEvent::Restore),
        Event::Stopping,
        Event::Custom(MappingEvent::Sure),
        Event::Opened,
        Event::Custom(MappingEvent::Restore),
        Event::Custom(MappingEvent::Sure),
      ],
    );
    assert_eq!(
      result.effects(),
      Ok(vec![Effect::Custom(MappingEffect::Sure)])
    );
  }

  #[test]
  fn a_machine_that_will_not_say_whose_buttons_these_are_writes_nothing() {
    assert_eq!(opened(&Setting::Nowhere), Ok(Vec::new()));
  }

  #[test]
  fn a_press_with_nowhere_to_write_says_so_rather_than_writing() {
    let Ok(asked) = pressing(
      &Setting::Nowhere,
      &[MappingEvent::Restore, MappingEvent::Sure],
    );
    let Ok(notice) = Notification::of(NOWHERE);

    assert_eq!(
      asked,
      vec![Effect::Notify(notice.clone()), Effect::Notify(notice)]
    );
  }

  #[test]
  fn asking_for_a_button_puts_the_card_up_before_the_card_is_started() {
    let Ok(part) = part();
    let Ok(somewhere) = table("/somewhere", Empty::Leave);
    let Ok(said) = pressing(&somewhere, &[MappingEvent::Requested(part)]);
    let Ok(runs) = Command::internal(INPUT_BINDING_PROMPT, &["open-the-menu", "pad"]);

    assert_eq!(
      said,
      vec![
        Effect::Custom(MappingEffect::Notify(
          "Press a button for \u{201c}Open the menu\u{201d}".to_string()
        )),
        Effect::Run(runs),
      ]
    );
  }
}
