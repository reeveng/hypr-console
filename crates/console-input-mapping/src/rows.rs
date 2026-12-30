//! The setup screen, as rows: one thing the desktop does each, and what plays
//! it.
//!
//! Nothing here has a machine. What this device can send and what the table
//! says are both handed in, so the screen someone sees on a handheld that has
//! never existed can be asked for on a laptop.
//!
//! One page per input, and the same rows on each. A job is a job whichever
//! hand is reaching for it, so the page does not change what it lists when you
//! walk from the controller to the keyboard -- only what it says beside each
//! row. That is why `parts` takes an input rather than returning everything at
//! once: a row showing a button and a chord and a key all at the same time is a
//! row no one can read on a screen this size, and a person changing what a key
//! does is not thinking about the pad while they do it.

use console_core_schema::{Effect, Equivalence, Schema, first_by_key};
use std::collections::BTreeMap;

use console_compositor::DispatchResult;
use console_core_never::Never;
use console_input_bindings::bound::{Binding, Input, Played, Shortcut};
use console_input_controller::actions::{Action, ButtonPress, MappedAction, Table};
use console_input_controller::effect;
use console_input_gamepad::devices::Has;
use console_input_gamepad::front::Front;
use console_input_gamepad::vocabulary::spoken_for;
use console_panel_user_interface::page::{ActionOutcome, Aside, Handler, Row};

pub const NOWHERE: &str = "Not available";

pub const UNPLAYED_ON_THE_PAD: &str = "None";

pub const UNPLAYED_ON_A_KEYBOARD: &str = "None";

pub const PUT_BACK: &str = "Reset All Buttons";

pub const PUT_BACK_ASIDE: &str = "Restores the defaults";
pub const PUT_BACK_SURE: &str = "Reset all buttons to their defaults?";
pub const PUT_BACK_YES: &str = "Reset";

pub const ADD_ON_THE_PAD: &str = "Add Button";

pub const ADD_ON_A_KEYBOARD: &str = "Add Shortcut";

pub const REMOVE: &str = "Remove";

pub const WAITING_ON_THE_PAD: &str = "Hold a button to combine, or wait to cancel";

pub const WAITING_ON_A_KEYBOARD: &str = "Press a key or key combination, or wait to cancel";

pub fn tabs() -> Result<Vec<&'static str>, Never> {
  let mut tabs = Vec::new();

  for input in console_input_bindings::bound::EVERY {
    let Ok(says) = input.says();

    tabs.push(says);
  }

  Ok(tabs)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plays {
  pub binding: Binding,
  pub here: Has,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
  pub slug: String,
  pub action: MappedAction,
  pub does: String,
  pub on: Input,
  pub plays: Vec<Plays>,
  pub compared_to_defaults: Equivalence,
}

pub fn by_slug<'a>(parts: &'a [Part], slug: &str) -> Result<Option<&'a Part>, Never> {
  first_by_key(parts, slug, |part| part.slug.as_str()).run(&mut ())
}

impl Part {
  pub fn played(&self) -> Result<Played, Never> {
    let press = self.plays.iter().find_map(|one| {
      let Ok(played) = one.binding.played();

      match played {
        Played::ByAPress => Some(played),
        Played::ByNothing => None,
      }
    });

    Ok(match press {
      Some(played) => played,
      None => Played::ByNothing,
    })
  }

  pub fn here(&self) -> Result<Has, Never> {
    for one in &self.plays {
      match one.here {
        Has::Yes => return Ok(Has::Yes),
        Has::No => {}
      }
    }

    Ok(Has::No)
  }

  pub fn unplayed(&self) -> Result<&'static str, Never> {
    Ok(match self.on {
      Input::Pad => UNPLAYED_ON_THE_PAD,
      Input::Keyboard => UNPLAYED_ON_A_KEYBOARD,
    })
  }

  pub fn waiting(&self) -> Result<&'static str, Never> {
    Ok(match self.on {
      Input::Pad => WAITING_ON_THE_PAD,
      Input::Keyboard => WAITING_ON_A_KEYBOARD,
    })
  }

  pub fn aside(&self) -> Result<String, Never> {
    let Ok(played) = self.played();
    let Ok(here) = self.here();
    let Ok(unplayed) = self.unplayed();

    Ok(match (played, here) {
      (Played::ByNothing, _) => unplayed.to_string(),
      (_, Has::No) => NOWHERE.to_string(),
      _ => self
        .plays
        .iter()
        .flat_map(|one| match one.here {
          Has::Yes => {
            let Ok(said) = aloud(&one.binding);
            Some(said)
          }
          Has::No => None,
        })
        .collect::<Vec<String>>()
        .join(" or "),
    })
  }
}

pub fn aloud(binding: &Binding) -> Result<String, Never> {
  let mut words: Vec<String> = Vec::new();

  for word in &binding.held {
    let Ok(said) = button_label(word);

    words.push(said);
  }

  let Ok(pressed) = button_label(&binding.pressed);

  words.push(pressed);

  Ok(words.join(" + "))
}

pub fn parts(table: &Table, front: &Front, on: Input) -> Result<Vec<Part>, Never> {
  let Ok(every) = table.every();

  let mut parts: Vec<Part> = every
    .map(|(job, bound)| {
      let Ok(defaults) = job.defaults();
      let Ok(mine) = Shortcut.for_input(bound, on);
      let Ok(usual) = Shortcut.for_input(&defaults, on);
      let Ok(compared_to_defaults) = Shortcut.equivalence_of_valid_sequence(mine.clone(), usual);
      let Ok(says) = job.action.says();
      let Ok(does) = capitalised(&says);

      Part {
        slug: job.slug.to_string(),
        action: job.action.clone(),
        does,
        on,
        plays: mine
          .map(|one| {
            let Ok(here) = Shortcut.available_on(one, front);

            Plays {
              here,
              binding: one.clone(),
            }
          })
          .collect(),
        compared_to_defaults,
      }
    })
    .collect();

  parts.sort_by_key(|part| {
    let Ok(played) = part.played();
    let Ok(here) = part.here();

    match (played, here) {
      (Played::ByAPress, Has::Yes) => 0,
      (Played::ByAPress, Has::No) => 1,
      (Played::ByNothing, _) => 2,
    }
  });

  Ok(parts)
}

pub fn every(table: &Table) -> Result<BTreeMap<String, Vec<Binding>>, Never> {
  let Ok(every) = table.every();

  Ok(
    every
      .map(|(job, bound)| (job.slug.to_string(), bound.to_vec()))
      .collect(),
  )
}

pub fn button_label(button: &str) -> Result<String, Never> {
  let Ok(spoken) = spoken_for(button);

  spoken
    .find(char::is_uppercase)
    .map_or_else(|| Ok(spoken.replace('-', " ")), |_| split(spoken))
}

fn split(named: &str) -> Result<String, Never> {
  let mut said = String::new();

  for letter in named.chars() {
    match (said.len(), letter.is_uppercase(), letter.is_ascii_digit()) {
      (1.., true, _) | (1.., _, true) => said.push(' '),
      _ => {}
    }

    said.extend(letter.to_lowercase());
  }

  Ok(said)
}

pub fn rows(
  parts: &[Part],
  made: impl Fn(&Part) -> Row,
  putting_back: Handler,
) -> Result<Vec<Row>, Never> {
  let changed = parts
    .iter()
    .find_map(|part| match part.compared_to_defaults {
      Equivalence::Equal => None,
      Equivalence::Different => Some(()),
    });
  let Ok(back) = changed
    .map(|()| Row::new(PUT_BACK, Aside(PUT_BACK_ASIDE), putting_back))
    .transpose();

  Ok(back.into_iter().chain(parts.iter().map(made)).collect())
}

pub fn row(part: &Part) -> Result<Row, Never> {
  let Ok(aside) = part.aside();
  let Ok(doing) = row_effect(&part.action);

  match doing {
    Some(effect::Effect::Run(arguments)) => {
      Row::new(&part.does, Aside(&aside), Handler::Run(arguments))
    }
    Some(effect::Effect::Dispatch(action)) => {
      let Ok(handler) = Handler::call(move |_| {
        let Ok(result) = console_compositor::LocalCompositor::run(action.dispatch());

        match result {
          DispatchResult::Success => {}
          DispatchResult::Failure(fault) => {
            console_core_logging::warn!(
              "mapping-panel: compositor action {action:?} failed: {fault}"
            );
          }
        }

        ActionOutcome::Close
      });

      Row::new(&part.does, Aside(&aside), handler)
    }
    Some(effect::Effect::Frame(_) | effect::Effect::Tell(_) | effect::Effect::Input(_))
    | None => Row::text(&part.does, Aside(&aside)),
  }
}

fn row_effect(action: &MappedAction) -> Result<Option<effect::Effect>, Never> {
  match action {
    MappedAction::Builtin(Action::PutAway) => Action::CloseWindow.does(ButtonPress::Down),
    MappedAction::Builtin(_) | MappedAction::SpecialWorkspace(_) => {
      action.does(ButtonPress::Down)
    }
  }
}

pub fn runs(action: Action) -> Result<Option<Vec<String>>, Never> {
  let Ok(doing) = row_effect(&MappedAction::Builtin(action));

  Ok(match doing {
    Some(effect::Effect::Run(arguments)) => Some(arguments),
    Some(
      effect::Effect::Dispatch(_)
      | effect::Effect::Frame(_)
      | effect::Effect::Tell(_)
      | effect::Effect::Input(_),
    )
    | None => None,
  })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
  Add,
  Remove(Binding),
}

pub fn choices(part: &Part) -> Result<Vec<(String, Choice)>, Never> {
  let adding = match part.on {
    Input::Pad => ADD_ON_THE_PAD,
    Input::Keyboard => ADD_ON_A_KEYBOARD,
  };
  let mut choices = vec![(adding.to_string(), Choice::Add)];

  for one in &part.plays {
    let Ok(played) = one.binding.played();

    match played {
      Played::ByAPress => {
        let Ok(said) = aloud(&one.binding);

        choices.push((
          format!("{REMOVE} {said}"),
          Choice::Remove(one.binding.clone()),
        ));
      }
      Played::ByNothing => {}
    }
  }

  Ok(choices)
}

pub fn question(part: &Part) -> Result<String, Never> {
  let does = &part.does;

  Ok(match part.on {
    Input::Pad => format!("Press a button for \u{201c}{does}\u{201d}"),
    Input::Keyboard => format!("Press keys for \u{201c}{does}\u{201d}"),
  })
}

pub fn lowered(does: &str) -> Result<String, Never> {
  let mut letters = does.chars();

  Ok(match letters.next() {
    Some(first) => first.to_lowercase().collect::<String>() + letters.as_str(),
    None => does.to_string(),
  })
}

fn capitalised(does: &str) -> Result<String, Never> {
  let mut letters = does.chars();

  Ok(match letters.next() {
    Some(first) => first.to_uppercase().collect::<String>() + letters.as_str(),
    None => String::new(),
  })
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_external_programs::Program;

  use super::*;
  use std::collections::BTreeSet;

  use console_input_bindings::moved::Tasks;
  use console_input_gamepad::vocabulary::capability_of;

  type Failure = Box<dyn std::error::Error>;

  fn ordinary() -> Result<Front, Never> {
    let has: BTreeSet<String> = [
      "South",
      "East",
      "North",
      "West",
      "Start",
      "Select",
      "LeftBumper",
      "RightBumper",
      "DPadUp",
      "DPadDown",
      "DPadLeft",
      "DPadRight",
    ]
    .into_iter()
    .map(|button| {
      let Ok(capability) = capability_of(button);

      capability
    })
    .collect();

    Ok(Front {
      capabilities: Some(has),
      touchscreen: Some(Has::No),
    })
  }

  fn moved(said: &str) -> Result<Table, Failure> {
    let tasks = Tasks::read(said)?;
    let Ok(table) = Table::of(&tasks);

    Ok(table)
  }

  fn on_the_pad(table: &Table, front: &Front) -> Result<Vec<Part>, Never> {
    super::parts(table, front, Input::Pad)
  }

  fn on_a_keyboard(table: &Table, front: &Front) -> Result<Vec<Part>, Never> {
    super::parts(table, front, Input::Keyboard)
  }

  fn laid_out(parts: &[Part]) -> Result<Vec<Row>, Never> {
    let Ok(name) = Program::True.name();
    let Ok(runs) = Handler::run(&[name]);

    super::rows(
      parts,
      |part| {
        let Ok(row) = super::row(part);

        row
      },
      runs,
    )
  }

  fn find_part<'a>(parts: &'a [Part], slug: &str) -> Result<&'a Part, Failure> {
    let Ok(found) = by_slug(parts, slug);
    let part = found.ok_or_else(|| format!("no job named {slug}"))?;
    Ok(part)
  }

  #[test]
  fn a_job_says_what_it_does_and_what_plays_it() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(parts) = on_the_pad(&table, &Front::default());
    let menu = find_part(&parts, "menu")?;

    assert_eq!(menu.does, "Open the menu");
    assert_eq!(menu.aside(), Ok("left paddle top".to_string()));
    assert_eq!(menu.compared_to_defaults, Equivalence::Equal);

    Ok(())
  }

  #[test]
  fn a_job_on_a_chord_says_what_is_held_with_it() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(parts) = on_the_pad(&table, &Front::default());
    let screenshot = find_part(&parts, "screenshot")?;

    assert_eq!(
      screenshot.aside(),
      Ok("l2 + right paddle bottom".to_string())
    );

    Ok(())
  }

  #[test]
  fn the_same_job_says_a_different_thing_on_the_keyboards_page() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let front = Front::default();
    let Ok(pad) = on_the_pad(&table, &front);
    let Ok(keyboard) = on_a_keyboard(&table, &front);
    let pad_settings = find_part(&pad, "settings")?;
    let keyboard_settings = find_part(&keyboard, "settings")?;

    assert_eq!(pad_settings.aside(), Ok("legion right".to_string()));
    assert_eq!(keyboard_settings.aside(), Ok("super + i".to_string()));

    Ok(())
  }

  #[test]
  fn a_job_with_nothing_on_this_input_says_which_input_it_has_nothing_on() -> Result<(), Failure>
  {
    let Ok(table) = Table::ours();
    let front = Front::default();
    let Ok(pad) = on_the_pad(&table, &front);
    let Ok(keyboard) = on_a_keyboard(&table, &front);
    let pad_terminal = find_part(&pad, "terminal")?;
    let keyboard_put_away = find_part(&keyboard, "put-away")?;

    assert_eq!(pad_terminal.aside(), Ok(UNPLAYED_ON_THE_PAD.to_string()));
    assert_eq!(
      keyboard_put_away.aside(),
      Ok(UNPLAYED_ON_A_KEYBOARD.to_string())
    );

    Ok(())
  }

  #[test]
  fn every_job_is_on_every_page_so_that_any_of_them_can_be_given_a_place() {
    let Ok(table) = Table::ours();
    let front = Front::default();
    let Ok(pad) = on_the_pad(&table, &front);
    let Ok(keyboard) = on_a_keyboard(&table, &front);

    assert_eq!(pad.len(), keyboard.len());
  }

  #[test]
  fn a_job_bound_to_a_button_this_device_has_not_got_says_so() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let menu = find_part(&parts, "menu")?;

    assert_eq!(menu.here(), Ok(Has::No));
    assert_eq!(menu.aside(), Ok(NOWHERE.to_string()));

    Ok(())
  }

  #[test]
  fn a_chord_over_a_button_this_device_has_not_got_is_not_here_either() -> Result<(), Failure> {
    let table = moved("[jobs]\nmenu = \"left-paddle-top + a\"\n")?;
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let menu = find_part(&parts, "menu")?;

    assert_eq!(menu.here(), Ok(Has::No));

    Ok(())
  }

  #[test]
  fn a_key_is_here_whatever_the_front_of_the_machine_has_not_got() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(front) = ordinary();
    let Ok(typed) = on_a_keyboard(&table, &front);
    let settings = find_part(&typed, "settings")?;

    assert_eq!(settings.here(), Ok(Has::Yes));

    Ok(())
  }

  #[test]
  fn a_job_moved_onto_a_button_this_device_has_is_no_longer_missing() -> Result<(), Failure> {
    let table = moved("[jobs]\nmenu = \"r2 + a\"\n")?;
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let menu = find_part(&parts, "menu")?;

    assert_eq!(menu.here(), Ok(Has::Yes));
    assert_eq!(menu.compared_to_defaults, Equivalence::Different);
    assert_eq!(menu.aside(), Ok("r2 + a".to_string()));

    Ok(())
  }

  #[test]
  fn a_job_on_two_buttons_names_the_one_this_device_has() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let keyboard = find_part(&parts, "keyboard")?;

    assert_eq!(keyboard.plays.len(), 2);
    assert_eq!(keyboard.here(), Ok(Has::Yes));
    assert_eq!(keyboard.aside(), Ok("x".to_string()));

    Ok(())
  }

  #[test]
  fn what_plays_something_comes_first_and_a_job_with_nothing_on_it_last() {
    let Ok(table) = Table::ours();
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let order: Vec<(Played, Has)> = parts
      .iter()
      .map(|part| {
        let Ok(played) = part.played();
        let Ok(here) = part.here();

        (played, here)
      })
      .collect();

    assert_eq!(
      order.first(),
      Some(&(Played::ByAPress, Has::Yes)),
      "{order:?}"
    );
    let available = (Played::ByAPress, Has::Yes);
    let missing = (Played::ByAPress, Has::No);

    for pair in order.windows(2) {
      match pair {
        [(Played::ByNothing, _), next] => assert_eq!(next.0, Played::ByNothing, "{order:?}"),
        [first, next] if *first == missing => assert_ne!(*next, available, "{order:?}"),
        _ => {}
      }
    }

    assert_eq!(order.last().map(|one| one.0), Some(Played::ByNothing));
  }

  #[test]
  fn a_page_opens_on_what_is_bound_rather_than_on_a_screen_of_nothing() {
    let Ok(table) = Table::ours();
    let front = Front::default();
    let Ok(pad) = on_the_pad(&table, &front);
    let Ok(keyboard) = on_a_keyboard(&table, &front);

    for on in [pad, keyboard] {
      assert_eq!(on.first().map(Part::played), Some(Ok(Played::ByAPress)));
    }
  }

  #[test]
  fn a_row_does_what_it_names_and_the_paddle_closes_the_window_behind_the_panel()
  -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(parts) = on_the_pad(&table, &Front::default());
    let Ok(files) = super::runs(Action::Files);
    let Ok(put_away) = row_effect(&MappedAction::Builtin(Action::PutAway));
    let paddle = find_part(&parts, "put-away")?;
    let Ok(paddle_row) = super::row(paddle);
    let files_part = find_part(&parts, "files")?;
    let Ok(files_row) = super::row(files_part);
    let back_part = find_part(&parts, "back")?;
    let Ok(back_row) = super::row(back_part);

    assert_eq!(
      files,
      Some(vec!["/usr/local/bin/console-application-files".to_string()])
    );
    assert_eq!(
      put_away,
      Some(effect::Effect::Dispatch(
        console_compositor::Action::CloseWindow
      ))
    );
    assert!(matches!(paddle_row.does, Some(Handler::Call(_))));
    assert!(files_row.does.is_some());
    assert!(back_row.does.is_none(), "going back is only a press");

    Ok(())
  }

  #[test]
  fn y_offers_to_add_and_to_remove_each_place_a_job_is_played() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(parts) = on_the_pad(&table, &Front::default());
    let keyboard_part = find_part(&parts, "keyboard")?;
    let Ok(keyboard) = choices(keyboard_part);
    let terminal_part = find_part(&parts, "terminal")?;
    let Ok(terminal) = choices(terminal_part);
    let said: Vec<&str> = keyboard.iter().map(|(said, _)| said.as_str()).collect();

    assert_eq!(said, [ADD_ON_THE_PAD, "Remove x", "Remove keyboard"]);
    assert_eq!(
      terminal,
      [(ADD_ON_THE_PAD.to_string(), Choice::Add)],
      "nothing to remove"
    );

    let Ok(typed_parts) = on_a_keyboard(&table, &Front::default());
    let typed_terminal = find_part(&typed_parts, "terminal")?;
    let Ok(typed) = choices(typed_terminal);

    assert_eq!(
      typed.first().map(|(label, _)| label.as_str()),
      Some(ADD_ON_A_KEYBOARD)
    );

    Ok(())
  }

  #[test]
  fn a_device_that_said_nothing_leaves_every_job_where_it_is() {
    let Ok(table) = Table::ours();
    let Ok(parts) = on_the_pad(&table, &Front::default());

    for part in parts {
      assert!(
        matches!(
          (part.here(), part.played()),
          (Ok(Has::Yes), _) | (_, Ok(Played::ByNothing))
        ),
        "{}",
        part.slug
      );
    }
  }

  #[test]
  fn a_button_is_said_the_way_it_would_be_spoken() {
    assert_eq!(
      button_label("left-paddle-top"),
      Ok("left paddle top".to_string())
    );
    assert_eq!(
      button_label("LeftPaddle1"),
      Ok("left paddle top".to_string())
    );
    assert_eq!(button_label("QuickAccess"), Ok("legion right".to_string()));
    assert_eq!(
      button_label("RightPaddle3"),
      Ok("right paddle 3".to_string())
    );
    assert_eq!(button_label("LeftPaddle9"), Ok("left paddle 9".to_string()));
    assert_eq!(button_label("l1"), Ok("l1".to_string()));
  }

  #[test]
  fn the_card_asks_for_one_job_by_what_it_does_and_says_which_hand() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let front = Front::default();
    let Ok(pad) = on_the_pad(&table, &front);
    let Ok(keyboard) = on_a_keyboard(&table, &front);
    let pad_menu = find_part(&pad, "menu")?;
    let keyboard_menu = find_part(&keyboard, "menu")?;

    assert_eq!(
      question(pad_menu),
      Ok("Press a button for \u{201c}Open the menu\u{201d}".to_string())
    );
    assert_eq!(
      question(keyboard_menu),
      Ok("Press keys for \u{201c}Open the menu\u{201d}".to_string())
    );

    Ok(())
  }

  #[test]
  fn the_card_says_what_can_be_held() {
    assert!(WAITING_ON_A_KEYBOARD.contains("key combination"));
    assert!(WAITING_ON_THE_PAD.contains("Hold"));
  }

  #[test]
  fn putting_it_all_back_is_the_first_row_once_something_has_moved() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let Ok(plain) = laid_out(&parts);

    assert_ne!(
      plain.first().map(|row| row.says.clone()),
      Some(PUT_BACK.to_string())
    );

    let table_2 = moved("[jobs]\nmenu = \"a\"\n")?;
    let Ok(parts_2) = on_the_pad(&table_2, &front);
    let Ok(after) = laid_out(&parts_2);

    assert_eq!(after.len(), plain.len().within_limits_add(1));
    assert_eq!(
      after.first().map(|row| row.says.clone()),
      Some(PUT_BACK.to_string())
    );

    Ok(())
  }

  #[test]
  fn a_job_left_with_no_button_says_that_rather_than_that_the_device_lacks_one()
  -> Result<(), Failure> {
    let table = moved("[jobs]\nmenu = \"\"\n")?;
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let menu = find_part(&parts, "menu")?;

    assert_eq!(menu.played(), Ok(Played::ByNothing));
    assert_eq!(menu.compared_to_defaults, Equivalence::Different);
    assert_eq!(menu.aside(), Ok(UNPLAYED_ON_THE_PAD.to_string()));

    Ok(())
  }

  #[test]
  fn reordering_modifiers_does_not_offer_a_reset() -> Result<(), Failure> {
    let table = moved("[jobs]\nfullscreen = 'keyboard: shift + super + f'")?;
    let Ok(front) = ordinary();
    let Ok(parts) = on_a_keyboard(&table, &front);
    let fullscreen = find_part(&parts, "fullscreen")?;
    assert_eq!(fullscreen.compared_to_defaults, Equivalence::Equal);
    let Ok(rows) = laid_out(&parts);
    assert_ne!(rows.first().map(|row| row.says.as_str()), Some(PUT_BACK));
    Ok(())
  }

  #[test]
  fn a_job_left_with_no_button_is_something_to_put_back() -> Result<(), Failure> {
    let table = moved("[jobs]\nmenu = \"\"\n")?;
    let Ok(front) = ordinary();
    let Ok(parts) = on_the_pad(&table, &front);
    let Ok(rows) = laid_out(&parts);

    assert_eq!(
      rows.first().map(|row| row.says.clone()),
      Some(PUT_BACK.to_string())
    );

    Ok(())
  }

  #[test]
  fn a_move_is_worked_out_against_every_job_on_every_input() -> Result<(), Failure> {
    let Ok(table) = Table::ours();
    let Ok(every) = every(&table);
    let Ok(on) = Binding::pad("left-paddle-top");
    let Ok(key) = Binding::chord(Input::Keyboard, &["super"], "i");

    for (job, wanted) in [("menu", on), ("settings", key)] {
      let bindings = every.get(job).ok_or_else(|| format!("missing {job}"))?;
      let found = Shortcut
        .first_by_key(bindings, &wanted, |binding| binding)
        .run(&mut ())?;
      assert_eq!(found, Some(&wanted), "{job}");
    }

    Ok(())
  }

  #[test]
  fn the_word_for_going_ahead_is_short_and_stands_for_nothing() {
    let words: Vec<&str> = PUT_BACK_YES.split_whitespace().collect();

    assert!(
      words.len() <= 2,
      "{PUT_BACK_YES:?} is a sentence where a verb was wanted"
    );

    let pronouns = ["it", "them", "this", "that", "these", "those"];

    for word in words {
      assert!(
        !pronouns.contains(&word.to_lowercase().as_str()),
        "{PUT_BACK_YES:?}"
      );
    }
  }
}
