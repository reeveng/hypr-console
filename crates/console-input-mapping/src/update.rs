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

use console_core_arguments::{Flag, Presence, Takes};
use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service, Transition};
use console_input_bindings::moved::Tasks;
use console_input_controller::actions::special_workspace_job;
use console_program_contract::{Command, Effect, Event, FilePath, FileWrite, Notification};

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
  Nowhere,
  Initial { at: FilePath, empty: Empty },
  Set { at: FilePath },
  NamingSpecialWorkspace { at: FilePath },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingEvent {
  Requested(Part),
  Restore,
  Sure,
  AddSpecialWorkspace,
  SpecialWorkspaceNamed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappingEffect {
  Notify(String),
  Sure,
  AskForWorkspaceName,
  RegisterSpecialWorkspace(Command),
}

impl EffectDependencies for MappingEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Notify(_) => &[Service::Notifications],
      Self::Sure | Self::AskForWorkspaceName => &[Service::Panels],
      Self::RegisterSpecialWorkspace(_) => &[Service::Process],
    })
  }
}

pub struct Setup;

impl Machine for Setup {
  type Input = Setting;
  type State = Setting;
  type Request = Event<MappingEvent>;
  type Effect = Effect<MappingEffect>;

  fn initialize(
    setting: &Setting,
    _previous: Option<Setting>,
    effects: &mut Effects,
  ) -> Result<Setting, Never> {
    let Ok(opening) = Transition::without_effects(setting.clone());

    opening.offered(effects)
  }

  fn handle(
    state: Setting,
    event: Event<MappingEvent>,
    effects: &mut Effects,
  ) -> Result<Setting, Never> {
    let Ok(decided) = decide(&state, &event);

    decided.offered(effects)
  }
}

type Effects = Queue<Effect<MappingEffect>>;

type Decision = Transition<Setting, Effect<MappingEffect>>;

fn decide(state: &Setting, event: &Event<MappingEvent>) -> Result<Decision, Never> {
  match state {
    Setting::Initial { at, empty } => decide_initial(at, empty, state, event),
    Setting::Set { at } => decide_set(at, state, event),
    Setting::NamingSpecialWorkspace { at } => decide_naming(at, state, event),
    Setting::Nowhere => decide_nowhere(state, event),
  }
}

fn unchanged(state: &Setting) -> Result<Decision, Never> {
  Transition::without_effects(state.clone())
}

fn decide_initial(
  at: &FilePath,
  empty: &Empty,
  state: &Setting,
  event: &Event<MappingEvent>,
) -> Result<Decision, Never> {
  match event {
    Event::Opened => opened_initial(at, empty),
    Event::Modified(_)
    | Event::Tick(_, _)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping
    | Event::Custom(_) => unchanged(state),
  }
}

fn opened_initial(at: &FilePath, empty: &Empty) -> Result<Decision, Never> {
  let Ok(nothing) = emptied(at);

  let effects = match empty {
    Empty::Write => vec![Effect::Write(nothing)],
    Empty::Leave => Vec::new(),
  };

  Transition::new(Setting::Set { at: at.clone() }, effects)
}

fn decide_set(
  at: &FilePath,
  state: &Setting,
  event: &Event<MappingEvent>,
) -> Result<Decision, Never> {
  match event {
    Event::Custom(heard) => decide_set_custom(at, state, heard),
    Event::Opened
    | Event::Modified(_)
    | Event::Tick(_, _)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping => unchanged(state),
  }
}

fn decide_set_custom(
  at: &FilePath,
  state: &Setting,
  heard: &MappingEvent,
) -> Result<Decision, Never> {
  match heard {
    MappingEvent::Requested(part) => requested(state, part),
    MappingEvent::Restore => Transition::new(
      state.clone(),
      vec![Effect::Custom(MappingEffect::Sure)],
    ),
    MappingEvent::Sure => sure_write(at, state),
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

fn sure_write(at: &FilePath, state: &Setting) -> Result<Decision, Never> {
  let Ok(nothing) = emptied(at);

  Transition::new(state.clone(), vec![Effect::Write(nothing)])
}

fn decide_naming(
  at: &FilePath,
  state: &Setting,
  event: &Event<MappingEvent>,
) -> Result<Decision, Never> {
  match event {
    Event::Custom(heard) => named_event(at, state, heard),
    Event::Opened
    | Event::Modified(_)
    | Event::Tick(_, _)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping => unchanged(state),
  }
}

fn named_event(
  at: &FilePath,
  state: &Setting,
  heard: &MappingEvent,
) -> Result<Decision, Never> {
  match heard {
    MappingEvent::SpecialWorkspaceNamed(name) => named_workspace(at, name),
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

fn decide_nowhere(state: &Setting, event: &Event<MappingEvent>) -> Result<Decision, Never> {
  match event {
    Event::Custom(_) => {
      let Ok(notice) = Notification::of(NOWHERE);

      Transition::new(state.clone(), vec![Effect::Notify(notice)])
    }
    Event::Opened
    | Event::Modified(_)
    | Event::Tick(_, _)
    | Event::Replied(_)
    | Event::Written(_)
    | Event::Chosen(_)
    | Event::Stopping => unchanged(state),
  }
}

fn emptied(at: &FilePath) -> Result<FileWrite, Never> {
  let Ok(none) = Tasks::none();
  let Ok(contents) = none.serialize();

  Ok(FileWrite {
    path: at.clone(),
    contents: Bytes::from(contents),
  })
}

#[cfg(test)]
mod tests {
  use console_core_state_machine::run;

  use super::*;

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
      moved: false,
    })
  }

  fn nothing_written() -> Result<String, Never> {
    let Ok(none) = Tasks::none();

    none.serialize()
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
    let Ok(contents) = nothing_written();

    assert_eq!(
      said,
      vec![Effect::Write(FileWrite {
        path: console_program_contract::FilePath::from(
          "/home/someone/.config/console/buttons.toml"
        ),
        contents: Bytes::from(contents),
      })]
    );
  }

  #[test]
  fn a_first_run_over_a_table_someone_answered_writes_nothing() {
    let Ok(answered) = table("/somewhere", Empty::Leave);

    assert_eq!(opened(&answered), Ok(Vec::new()));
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
    let Ok(contents) = nothing_written();

    assert_eq!(
      answered.last(),
      Some(&Effect::Write(FileWrite {
        path: console_program_contract::FilePath::from("/somewhere"),
        contents: Bytes::from(contents)
      }))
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
