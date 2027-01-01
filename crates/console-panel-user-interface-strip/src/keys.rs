//! What a key means here, and what a finger dragged across a row means.
//!
//! The panel is driven by the pad, and the pad arrives as keys: the profile a
//! picker loads turns the d-pad into arrows, A into Enter, B into Escape and
//! the shoulders into the page keys. So this is the whole of what the front of
//! the machine does to a panel.
//!
//! A swipe is here for the same reason and is the same answer said with a
//! hand. Left and right on a row that carries a level is the one thing this
//! desktop offers that a finger could reach only by aiming at a mark the width
//! of a thumbnail, and every gallery anyone has used steps to the next picture
//! by pushing the one in front of them out of the way. So a swipe across a row
//! *is* that row's level, and nothing else has to be taught to it.
//!
//! The input configuration service resolves shortcuts. This state machine
//! owns pending counts, tab sequences and the current focus policy.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_draw_surface::{Keysym, PhysicalKeyPress};
use console_input_configuration::bindings::{Chord, Focus};
pub use console_input_configuration::{application, bindings, panel};
use panel::Command;

#[cfg(test)]
use console_input_event_devices::KeyCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meaning {
  Abandon,
  Choose,
  More,
  None,
  Nudge(i32),
  Close,
  Step(i32),
  Tab(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabMotion {
  Next,
  Previous(u32),
  Number(u32),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
  #[default]
  Ready,
  Count(u32),
  AfterG(Option<u32>),
}

#[cfg(test)]
const SHIFT: u32 = 1;

pub fn tab_shortcut(press: PhysicalKeyPress) -> Result<Option<TabMotion>, Never> {
  let Ok(command) = panel::DEFAULTS.command(
    Chord {
      code: press.code,
      depressed: press.depressed_modifiers,
    },
    press.translated.key,
    Focus::Navigation,
  );
  tab_motion(command)
}

pub fn tab_motion(command: Command) -> Result<Option<TabMotion>, Never> {
  Ok(match command {
    Command::PreviousTab => Some(TabMotion::Previous(1)),
    Command::NextTab => Some(TabMotion::Next),
    Command::Cancel
    | Command::Back
    | Command::Activate
    | Command::More
    | Command::Up
    | Command::Down
    | Command::Left
    | Command::Right
    | Command::PageUp
    | Command::PageDown
    | Command::Prefix
    | Command::Forward
    | Command::Backward
    | Command::Shift
    | Command::Count(_)
    | Command::Other => None,
  })
}

pub struct NavigationKeys;

pub enum NavigationInput {
  Press {
    key: PhysicalKeyPress,
    driving: Driving,
  },
  Resolved {
    command: Command,
    key: Keysym,
    driving: Driving,
  },
  Cancel,
}

impl NavigationInput {
  pub fn for_surface(
    keys: Option<&panel::Keys>,
    press: PhysicalKeyPress,
    driving: Driving,
  ) -> Result<Self, Never> {
    match keys {
      Some(configured) => Self::configured(configured, press, driving),
      None => Self::configured(&panel::DEFAULTS, press, driving),
    }
  }

  pub fn configured(
    keys: &panel::Keys,
    press: PhysicalKeyPress,
    driving: Driving,
  ) -> Result<Self, Never> {
    let Ok(command) = Self::resolve(keys, press, driving);
    Ok(Self::Resolved {
      command,
      key: press.translated.key,
      driving,
    })
  }

  fn resolve(
    keys: &panel::Keys,
    press: PhysicalKeyPress,
    driving: Driving,
  ) -> Result<Command, Never> {
    let focus = match driving {
      Driving::Panel => Focus::Navigation,
      Driving::Question | Driving::Search | Driving::Sure => Focus::Text,
    };
    keys.command(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      press.translated.key,
      focus,
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationEffect {
  Apply(Meaning),
  Tab(TabMotion),
}

impl EffectDependencies for NavigationEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
  }
}

#[doc = "Owner = Panel navigation"]
#[doc = "Lifetime = 1 focused panel"]
#[doc = "Cost = 1 navigation effect per input"]
#[doc = "Failure = Unrecognized sequences discard the prefix and apply the ordinary key."]
#[doc = "Recovery = Cancellation and text focus reset any pending count."]
#[doc = "Late events = Only the current panel consumes a pending count or tab prefix."]
#[doc = "Authorize Initialize by panel host -> none"]
#[doc = "Authorize Press by keyboard dispatcher -> Apply, Tab"]
#[doc = "Authorize Resolved by keyboard dispatcher -> Apply, Tab"]
#[doc = "Authorize Cancel by focus owner -> none"]
impl SingleEffectMachine for NavigationKeys {
  type Input = ();
  type State = Navigation;
  type Request = NavigationInput;
  type Effect = NavigationEffect;

  fn initialize(
    _input: &(),
    _previous: Option<Navigation>,
  ) -> Result<SingleTransition<Navigation, NavigationEffect>, Never> {
    Ok(SingleTransition {
      state: Navigation::Ready,
      effect: None,
    })
  }

  fn handle(
    mut state: Navigation,
    request: NavigationInput,
  ) -> Result<SingleTransition<Navigation, NavigationEffect>, Never> {
    let effect = match request {
      NavigationInput::Press { key, driving } => {
        let Ok(command) = NavigationInput::resolve(&panel::DEFAULTS, key, driving);
        let Ok(meaning) = state.press(command, key.translated.key, driving);
        meaning
      }
      NavigationInput::Resolved {
        command,
        key,
        driving,
      } => {
        let Ok(meaning) = state.press(command, key, driving);
        meaning
      }
      NavigationInput::Cancel => {
        state = Navigation::Ready;
        None
      }
    };

    Ok(SingleTransition { state, effect })
  }
}

impl Navigation {
  fn press(
    &mut self,
    command: Command,
    key: Keysym,
    driving: Driving,
  ) -> Result<Option<NavigationEffect>, Never> {
    let pending = std::mem::take(self);
    let Ok(fallback) = for_command(command, key, driving);
    let ordinary = NavigationEffect::Apply(fallback);

    match (driving, pending) {
      (Driving::Question | Driving::Sure | Driving::Search, _) => Ok(Some(ordinary)),
      (Driving::Panel, Self::AfterG(count)) => self.after_prefix(count, command, ordinary),
      (Driving::Panel, Self::Ready) => self.panel(None, command, ordinary),
      (Driving::Panel, Self::Count(count)) => self.panel(Some(count), command, ordinary),
    }
  }

  fn after_prefix(
    &mut self,
    count: Option<u32>,
    command: Command,
    ordinary: NavigationEffect,
  ) -> Result<Option<NavigationEffect>, Never> {
    Ok(match command {
      Command::Forward => Some(NavigationEffect::Tab(
        count.map_or(TabMotion::Next, TabMotion::Number),
      )),
      Command::Backward => Some(NavigationEffect::Tab(TabMotion::Previous(
        count.map_or(1, |value| value),
      ))),
      Command::Shift => {
        *self = Self::AfterG(count);
        None
      }
      Command::Cancel
      | Command::Back
      | Command::Activate
      | Command::More
      | Command::Up
      | Command::Down
      | Command::Left
      | Command::Right
      | Command::PageUp
      | Command::PageDown
      | Command::Prefix
      | Command::PreviousTab
      | Command::NextTab
      | Command::Count(_)
      | Command::Other => Some(ordinary),
    })
  }

  fn panel(
    &mut self,
    count: Option<u32>,
    command: Command,
    ordinary: NavigationEffect,
  ) -> Result<Option<NavigationEffect>, Never> {
    Ok(match (count, command, ordinary) {
      (_, Command::Prefix, _) => {
        *self = Self::AfterG(count);
        None
      }
      (None, Command::Count(0), _) => Some(ordinary),
      (_, Command::Count(digit), _) => {
        let tens = count.map_or(0, |previous| previous.within_limits_multiply(10));
        *self = Self::Count(tens.within_limits_add(digit));
        None
      }
      (Some(repeat), _, NavigationEffect::Apply(Meaning::Step(delta))) => {
        let Ok(step) = fitted::<u32, i32>(repeat);
        Some(NavigationEffect::Apply(Meaning::Step(
          delta.within_limits_multiply(step),
        )))
      }
      _ => {
        let Ok(motion) = tab_motion(command);
        Some(motion.map_or(ordinary, NavigationEffect::Tab))
      }
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driving {
  Panel,
  Question,
  Sure,
  Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sweep {
  Back,
  On,
  None,
}

const MEANT_IT: f64 = 120.0;

pub fn swept(by: Point<f64>) -> Result<Sweep, Never> {
  let sideways = matches!(
    (by.x.abs() > by.y.abs(), by.x.abs() >= MEANT_IT),
    (true, true)
  );

  Ok(match (sideways, by.x < 0.0) {
    (false, _) => Sweep::None,
    (true, true) => Sweep::On,
    (true, false) => Sweep::Back,
  })
}

impl Sweep {
  pub fn step(self) -> Result<Option<i32>, Never> {
    Ok(match self {
      Sweep::Back => Some(-1),
      Sweep::On => Some(1),
      Sweep::None => None,
    })
  }
}

pub fn meaning(key: Keysym, driving: Driving) -> Result<Meaning, Never> {
  let Ok(command) = panel::symbol(key);
  for_command(command, key, driving)
}

fn for_command(command: Command, key: Keysym, driving: Driving) -> Result<Meaning, Never> {
  use Driving::*;

  Ok(match (command, driving) {
    (Command::Cancel, _) | (Command::Back, Sure) => Meaning::Abandon,
    (Command::More, Panel | Search | Question) => Meaning::More,
    (Command::Back, Panel) => Meaning::Close,
    (Command::Activate, _) => return activate(key, driving),
    _ => return movement(command, driving),
  })
}

fn activate(key: Keysym, driving: Driving) -> Result<Meaning, Never> {
  Ok(match (driving, key) {
    (Driving::Question | Driving::Search, Keysym::space) => Meaning::None,
    (Driving::Panel | Driving::Sure | Driving::Search | Driving::Question, _) => Meaning::Choose,
  })
}

fn movement(command: Command, driving: Driving) -> Result<Meaning, Never> {
  use Driving::*;

  Ok(match (command, driving) {
    (Command::Down, Panel | Search) => Meaning::Step(1),
    (Command::Up, Panel | Search) => Meaning::Step(-1),
    (Command::Left, Panel | Sure) => Meaning::Nudge(-1),
    (Command::Right, Panel | Sure) => Meaning::Nudge(1),
    _ => return page_step(command, driving),
  })
}

fn page_step(command: Command, driving: Driving) -> Result<Meaning, Never> {
  Ok(match (command, driving) {
    (Command::PageDown, Driving::Panel | Driving::Search) => Meaning::Tab(1),
    (Command::PageUp, Driving::Panel | Driving::Search) => Meaning::Tab(-1),
    _ => Meaning::None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn key(
    code: KeyCode,
    symbol: Keysym,
    depressed_modifiers: u32,
  ) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) =
      console_draw_surface::KeyPress::with_modifiers(symbol, depressed_modifiers);

    Ok(PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers,
      translated,
    })
  }

  #[test]
  fn a_count_moves_from_the_same_position_in_qwerty_and_mod_dh() {
    let Ok(three) = key(KeyCode::KEY_3, Keysym::_3, 0);
    let Ok(prefix) = NavigationKeys::handle(
      Navigation::Ready,
      NavigationInput::Press {
        key: three,
        driving: Driving::Panel,
      },
    );
    assert_eq!(prefix.effect, None);

    for (position, symbol, step) in [
      (KeyCode::KEY_J, Keysym::j, 3),
      (KeyCode::KEY_J, Keysym::n, 3),
      (KeyCode::KEY_K, Keysym::k, -3),
      (KeyCode::KEY_K, Keysym::e, -3),
    ] {
      let Ok(press) = key(position, symbol, 0);
      let Ok(result) = NavigationKeys::handle(
        prefix.state,
        NavigationInput::Press {
          key: press,
          driving: Driving::Panel,
        },
      );
      assert_eq!(
        result.effect,
        Some(NavigationEffect::Apply(Meaning::Step(step)))
      );
      assert_eq!(result.state, Navigation::Ready);
    }
  }

  #[test]
  fn the_tab_sequence_uses_positions_and_recognizes_a_shift_pressed_after_g() {
    let events = [
      (KeyCode::KEY_G, Keysym::g, 0),
      (KeyCode::KEY_LEFTSHIFT, Keysym::Shift_L, SHIFT),
      (KeyCode::KEY_T, Keysym::B, SHIFT),
    ];
    let mut state = Navigation::Count(3);
    let mut effect = None;

    for (position, symbol, modifiers) in events {
      let Ok(press) = key(position, symbol, modifiers);
      let Ok(result) = NavigationKeys::handle(
        state,
        NavigationInput::Press {
          key: press,
          driving: Driving::Panel,
        },
      );
      state = result.state;
      effect = result.effect;
    }

    assert_eq!(effect, Some(NavigationEffect::Tab(TabMotion::Previous(3))));
    assert_eq!(state, Navigation::Ready);
  }

  #[test]
  fn shifted_tab_shortcuts_follow_the_physical_keys() {
    for (code, symbol, modifiers, expected) in [
      (KeyCode::KEY_L, Keysym::L, SHIFT, Some(TabMotion::Next)),
      (KeyCode::KEY_L, Keysym::I, SHIFT, Some(TabMotion::Next)),
      (
        KeyCode::KEY_H,
        Keysym::M,
        SHIFT,
        Some(TabMotion::Previous(1)),
      ),
      (KeyCode::KEY_L, Keysym::L, 0, None),
      (
        KeyCode::KEY_L,
        Keysym::L,
        SHIFT | console_draw_surface::KeyPress::CONTROL,
        None,
      ),
      (KeyCode::KEY_J, Keysym::L, SHIFT, None),
    ] {
      let Ok(press) = key(code, symbol, modifiers);

      assert_eq!(tab_shortcut(press), Ok(expected));

      let Ok(result) = NavigationKeys::handle(
        Navigation::Ready,
        NavigationInput::Press {
          key: press,
          driving: Driving::Panel,
        },
      );

      match expected {
        Some(motion) => assert_eq!(result.effect, Some(NavigationEffect::Tab(motion))),
        None => assert!(!matches!(result.effect, Some(NavigationEffect::Tab(_)))),
      }
    }
  }

  #[test]
  fn search_and_questions_receive_the_symbol_and_cancel_a_navigation_prefix() {
    let Ok(press) = key(KeyCode::KEY_J, Keysym::n, 0);

    for driving in [Driving::Search, Driving::Question] {
      let Ok(result) = NavigationKeys::handle(
        Navigation::Count(3),
        NavigationInput::Press {
          key: press,
          driving,
        },
      );
      assert_eq!(result.effect, Some(NavigationEffect::Apply(Meaning::None)));
      assert_eq!(result.state, Navigation::Ready);
    }
  }

  #[test]
  fn escape_cancels_and_backspace_keeps_its_panel_action() {
    assert_eq!(
      meaning(Keysym::Escape, Driving::Panel),
      Ok(Meaning::Abandon)
    );
    assert_eq!(
      meaning(Keysym::BackSpace, Driving::Panel),
      Ok(Meaning::Close)
    );
  }

  #[test]
  fn the_dpad_moves_the_highlight_up_and_down() {
    assert_eq!(meaning(Keysym::Down, Driving::Panel), Ok(Meaning::Step(1)));
    assert_eq!(meaning(Keysym::Up, Driving::Panel), Ok(Meaning::Step(-1)));
  }

  #[test]
  fn the_shoulders_move_between_tabs_and_the_dpad_moves_within_a_row() {
    assert_eq!(
      meaning(Keysym::Page_Up, Driving::Panel),
      Ok(Meaning::Tab(-1))
    );
    assert_eq!(
      meaning(Keysym::Page_Down, Driving::Panel),
      Ok(Meaning::Tab(1))
    );
    assert_eq!(
      meaning(Keysym::Left, Driving::Panel),
      Ok(Meaning::Nudge(-1))
    );
    assert_eq!(
      meaning(Keysym::Right, Driving::Panel),
      Ok(Meaning::Nudge(1))
    );
  }

  #[test]
  fn a_prompt_uses_the_configured_activation_instead_of_checking_return_again()
  -> Result<(), Box<dyn std::error::Error>> {
    use console_core_state_machine::portable::Effect;
    let tasks = bindings::Tasks::read(
      r#"[jobs]
      "app.test.panel-activate" = "keyboard: ctrl + q"
    "#,
    )?;
    let Ok(mut registry) = application::Registry::new("test", tasks);
    let Ok(keys) = panel::configured().run(&mut registry);

    for (code, symbol, modifiers, expected) in [
      (KeyCode::KEY_ENTER, Keysym::Return, 0, Meaning::None),
      (
        KeyCode::KEY_Q,
        Keysym::a,
        console_draw_surface::KeyPress::CONTROL,
        Meaning::Choose,
      ),
    ] {
      let Ok(press) = key(code, symbol, modifiers);
      let Ok(input) = NavigationInput::configured(&keys, press, Driving::Question);
      let Ok(turn) = NavigationKeys::handle(Navigation::Ready, input);
      assert_eq!(turn.effect, Some(NavigationEffect::Apply(expected)));
    }

    Ok(())
  }

  #[test]
  fn text_prompts_reserve_space_for_typing_and_submit_on_enter() {
    assert_eq!(
      meaning(Keysym::Return, Driving::Question),
      Ok(Meaning::Choose)
    );
    assert_eq!(
      meaning(Keysym::KP_Enter, Driving::Question),
      Ok(Meaning::Choose)
    );
    assert_eq!(
      meaning(Keysym::Escape, Driving::Question),
      Ok(Meaning::Abandon)
    );

    for key in [
      Keysym::BackSpace,
      Keysym::Down,
      Keysym::Left,
      Keysym::Page_Up,
      Keysym::space,
    ] {
      assert_eq!(meaning(key, Driving::Question), Ok(Meaning::None));
    }
  }

  #[test]
  fn y_asks_a_row_what_else_can_be_done_with_it() {
    assert_eq!(meaning(Keysym::F18, Driving::Panel), Ok(Meaning::More));
  }

  #[test]
  fn y_over_a_password_shows_or_hides_it() {
    assert_eq!(meaning(Keysym::F18, Driving::Question), Ok(Meaning::More));
  }

  #[test]
  fn y_is_heard_under_the_name_the_keymap_gives_it() {
    assert_eq!(
      meaning(Keysym::XF86Launch9, Driving::Panel),
      Ok(Meaning::More)
    );
    assert_eq!(
      meaning(Keysym::XF86Launch9, Driving::Search),
      Ok(Meaning::More)
    );
    assert_eq!(
      meaning(Keysym::XF86Launch9, Driving::Question),
      Ok(Meaning::More)
    );
  }

  #[test]
  fn a_search_line_keeps_the_list_and_lends_out_the_letters() {
    assert_eq!(meaning(Keysym::Down, Driving::Search), Ok(Meaning::Step(1)));
    assert_eq!(meaning(Keysym::Up, Driving::Search), Ok(Meaning::Step(-1)));
    assert_eq!(
      meaning(Keysym::Page_Down, Driving::Search),
      Ok(Meaning::Tab(1))
    );
    assert_eq!(
      meaning(Keysym::Page_Up, Driving::Search),
      Ok(Meaning::Tab(-1))
    );
    assert_eq!(
      meaning(Keysym::Return, Driving::Search),
      Ok(Meaning::Choose)
    );
    assert_eq!(
      meaning(Keysym::Escape, Driving::Search),
      Ok(Meaning::Abandon)
    );

    for key in [
      Keysym::BackSpace,
      Keysym::Left,
      Keysym::Right,
      Keysym::space,
      Keysym::a,
    ] {
      assert_eq!(meaning(key, Driving::Search), Ok(Meaning::None));
    }
  }

  #[test]
  fn a_yes_or_no_question_is_answered_left_and_right() {
    assert_eq!(meaning(Keysym::Left, Driving::Sure), Ok(Meaning::Nudge(-1)));
    assert_eq!(meaning(Keysym::Right, Driving::Sure), Ok(Meaning::Nudge(1)));
    assert_eq!(meaning(Keysym::Return, Driving::Sure), Ok(Meaning::Choose));
    assert_eq!(meaning(Keysym::Escape, Driving::Sure), Ok(Meaning::Abandon));
    assert_eq!(
      meaning(Keysym::BackSpace, Driving::Sure),
      Ok(Meaning::Abandon)
    );
  }

  #[test]
  fn nothing_else_reaches_a_question_of_two_answers() {
    for key in [
      Keysym::Down,
      Keysym::Up,
      Keysym::Page_Down,
      Keysym::Page_Up,
      Keysym::F18,
      Keysym::XF86Launch9,
    ] {
      assert_eq!(meaning(key, Driving::Sure), Ok(Meaning::None));
    }
  }

  #[test]
  fn a_hand_pushing_the_picture_aside_brings_the_next_one_in() {
    assert_eq!(swept(Point { x: -400.0, y: 0.0 }), Ok(Sweep::On));
    assert_eq!(swept(Point { x: 400.0, y: 0.0 }), Ok(Sweep::Back));
    assert_eq!(Sweep::On.step(), Ok(Some(1)));
    assert_eq!(Sweep::Back.step(), Ok(Some(-1)));
  }

  #[test]
  fn a_finger_scrolling_the_list_is_not_stepping_a_row() {
    assert_eq!(swept(Point { x: 30.0, y: -800.0 }), Ok(Sweep::None));
    assert_eq!(
      swept(Point {
        x: -200.0,
        y: 900.0
      }),
      Ok(Sweep::None)
    );
    assert_eq!(Sweep::None.step(), Ok(None));
  }

  #[test]
  fn a_thumb_resting_on_a_row_has_not_asked_for_anything() {
    assert_eq!(swept(Point { x: 0.0, y: 0.0 }), Ok(Sweep::None));
    assert_eq!(
      swept(Point {
        x: MEANT_IT - 1.0,
        y: 0.0
      }),
      Ok(Sweep::None)
    );
    assert_eq!(
      swept(Point {
        x: MEANT_IT,
        y: 0.0
      }),
      Ok(Sweep::Back)
    );
  }

  #[test]
  fn a_key_the_panel_has_no_use_for_belongs_to_whatever_else_is_listening() {
    assert_eq!(meaning(Keysym::a, Driving::Panel), Ok(Meaning::None));
    assert_eq!(meaning(Keysym::F1, Driving::Panel), Ok(Meaning::None));
  }
}

pub fn for_application(name: &str) -> Result<panel::Keys, Never> {
  with_registry(name, panel::configured())
}

pub fn with_registry<Value>(
  name: &str,
  configure: impl console_operating_system_atomic_writes::Effect<Value, Never, application::Registry>,
) -> Result<Value, Never> {
  use console_operating_system_atomic_writes::{Effect, LocalFiles};
  use console_device_locations::LocalPlaces;
  let mut services = (LocalPlaces, LocalFiles);
  let Ok(mut registry) = application::Registry::open(name).run(&mut services);
  let Ok(keys) = configure.run(&mut registry);
  let Ok(()) = registry.publish().run(&mut services);
  Ok(keys)
}
