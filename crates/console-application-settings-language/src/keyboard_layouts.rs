use console_core_computer_concepts::Equality;
use std::fmt;

use console_core_controls::Switch;
use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_default_applications::keyboard::{Automatic, AutomaticAction, LocalDefaults};
use console_input_alphabets::Alphabet;
use console_input_language::LocalLanguage;
use console_panel_user_interface::page::{Aside, Handler, NOW, Row, Showing};

use console_application_settings_controls::rows::Chosen;
use console_application_settings_controls::words::Word;
use console_application_settings_navigation::choosing::KeyboardMenu;

pub fn rows(
  menu: KeyboardMenu,
  installed: &[&'static Alphabet],
  active: &Alphabet,
  back: impl Chosen,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Vec<Row>, Never> {
  let (parent, title) = match menu {
    KeyboardMenu::Closed => (Word::Language, Word::Keyboards),
    KeyboardMenu::Open => (Word::Keyboards, Word::Keyboards),
    KeyboardMenu::Install => (Word::Keyboards, Word::InstallKeyboardLayout),
    KeyboardMenu::Remove => (Word::Keyboards, Word::RemoveKeyboardLayout),
  };
  let Ok(parent_2) = LocalLocale::run(text(&parent));
  let Ok(title_2) = LocalLocale::run(text(&title));
  let Ok(way_back) = Row::back(&parent_2, back);
  let Ok(heading) = Row::naming(title_2.trim_end_matches('…'), Aside(""));
  let mut rows = vec![way_back, heading];

  match menu {
    KeyboardMenu::Closed | KeyboardMenu::Open => {
      let (next, arrow) = match menu {
        KeyboardMenu::Closed => (KeyboardMenu::Open, "▾"),
        KeyboardMenu::Open | KeyboardMenu::Install | KeyboardMenu::Remove => {
          (KeyboardMenu::Closed, "▴")
        }
      };
      let Ok(chooses) = opening(next, open.clone());
      let Ok(layout) = LocalLocale::run(text(&Word::KeyboardLayout));
      let Ok(dropdown) = Row::new(&layout, Aside(&format!("{} {arrow}", active.says)), chooses);
      rows.push(dropdown);

      match menu {
        KeyboardMenu::Open => {
          let Ok(available) = installed_rows(installed, active, open.clone());
          rows.extend(available);
        }
        KeyboardMenu::Closed | KeyboardMenu::Install | KeyboardMenu::Remove => {}
      }

      for action in [AutomaticAction::Open, AutomaticAction::Close] {
        let Ok(automatic) = automatic_keyboard(action, menu, open.clone());
        rows.push(automatic);
      }
    }
    KeyboardMenu::Install | KeyboardMenu::Remove => {
      for alphabet in &console_input_alphabets::EVERY {
        let present = installed.iter().any(|other| other.key == alphabet.key);
        let action = match (
          menu,
          present,
          alphabet.key == console_input_alphabets::LATIN,
        ) {
          (KeyboardMenu::Install, false, _) => install,
          (KeyboardMenu::Remove, true, false) => remove,
          _unavailable => continue,
        };
        let close = open.clone();
        let Ok(handler) = Handler::and_stay(move |showing| {
          let Ok(()) = finish(action(alphabet), showing, &close);
        });
        let Ok(row) = Row::new(alphabet.says, Aside(""), handler);
        rows.push(row);
      }
    }
  }

  Ok(rows)
}

fn automatic_keyboard(
  action: AutomaticAction,
  menu: KeyboardMenu,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Row, Never> {
  let Ok(automatic) = LocalDefaults::run(action.setting());
  let (state, next) = match automatic {
    Automatic::On => (Switch::On, Automatic::Off),
    Automatic::Off => (Switch::Off, Automatic::On),
  };
  let Ok(change) = Handler::and_stay(move |showing| {
    let Ok(()) = LocalDefaults::run(action.choose(next));
    open(menu, showing);
  });
  let label = match action {
    AutomaticAction::Open => "Open the on-screen keyboard automatically",
    AutomaticAction::Close => "Close the on-screen keyboard automatically",
  };
  let Ok(row) = Row::new(label, Aside(""), change);
  row.switched(state)
}

fn installed_rows(
  installed: &[&'static Alphabet],
  active: &Alphabet,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();

  for alphabet in installed.iter().copied() {
    let close = open.clone();
    let mark = match Equality::from(alphabet.key == active.key) {
      Equality::Equal => NOW,
      Equality::Unequal => "",
    };
    let Ok(choose) = Handler::and_stay(move |showing| {
      let selected =
        LocalLanguage::run(console_input_language::select(alphabet)).map_err(LayoutFault::Select);
      let Ok(()) = finish(selected, showing, &close);
    });
    let Ok(row) = Row::new(alphabet.says, Aside(mark), choose);
    rows.push(row);
  }

  match ::core::cmp::PartialOrd::partial_cmp(
    &(installed.len()),
    &(console_input_alphabets::EVERY.len()),
  ) {
    Some(::core::cmp::Ordering::Less) => {
      let Ok(row) = link(
        Word::InstallKeyboardLayout,
        KeyboardMenu::Install,
        open.clone(),
      );
      rows.push(row);
    }
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  let Ok(removal) = installed
    .iter()
    .find(|alphabet| alphabet.key != console_input_alphabets::LATIN)
    .map(|_removable| link(Word::RemoveKeyboardLayout, KeyboardMenu::Remove, open))
    .transpose();

  match removal {
    Some(row) => rows.push(row),
    None => {}
  }

  Ok(rows)
}

fn link(
  label: Word,
  menu: KeyboardMenu,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Send + Sync + 'static,
) -> Result<Row, Never> {
  let Ok(label_2) = LocalLocale::run(text(&label));
  let Ok(handler) = opening(menu, open);
  let Ok(row) = Row::new(&label_2, Aside(""), handler);

  row.opening()
}

fn opening(
  menu: KeyboardMenu,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Send + Sync + 'static,
) -> Result<Handler, Never> {
  Handler::and_stay(move |showing| open(menu, showing))
}

enum LayoutFault {
  Select(console_input_language::SelectError),
  Save,
}

impl fmt::Display for LayoutFault {
  fn fmt(&self, destination: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Select(fault) => fmt::Display::fmt(fault, destination),
      Self::Save => destination.write_str("Could not save installed keyboard layouts"),
    }
  }
}

fn finish(
  result: Result<(), LayoutFault>,
  showing: &dyn Showing,
  open: &impl Fn(KeyboardMenu, &dyn Showing),
) -> Result<(), Never> {
  match result {
    Ok(()) => open(KeyboardMenu::Closed, showing),
    Err(fault) => {
      console_core_logging::warn!("could not change the keyboard layout: {fault}");
      let Ok(()) = console_notifications::LocalNotifications::run(console_notifications::notify(
        console_notifications::Application("Settings"),
        "Could not change the keyboard layout",
        Some(&fault.to_string()),
      ));
      showing.refresh();
    }
  }

  Ok(())
}

fn install(alphabet: &Alphabet) -> Result<(), LayoutFault> {
  save_installation(alphabet, Installation::Present)?;

  LocalLanguage::run(console_input_language::select(alphabet)).map_err(LayoutFault::Select)
}

fn remove(alphabet: &Alphabet) -> Result<(), LayoutFault> {
  let Ok(active) = LocalLanguage::run(console_input_language::active());
  let selected = match Equality::from(active.key == alphabet.key) {
    Equality::Equal => {
      let Ok(latin) = console_input_alphabets::latin();

      latin
    }
    Equality::Unequal => active,
  };

  LocalLanguage::run(console_input_language::select(selected)).map_err(LayoutFault::Select)?;
  save_installation(alphabet, Installation::Absent)?;
  let Ok(()) = LocalLanguage::run(console_input_language::reload_screen());

  Ok(())
}

enum Installation {
  Present,
  Absent,
}

fn save_installation(alphabet: &Alphabet, installation: Installation) -> Result<(), LayoutFault> {
  let install = matches!(installation, Installation::Present);
  let Ok(installed) = LocalDefaults::run(console_input_alphabets::current());
  let present = installed.iter().any(|other| other.key == alphabet.key);

  match Equality::from(present == install) {
    Equality::Equal => {
      return Ok(());
    }
    Equality::Unequal => {}
  }

  let Ok(keys) = console_input_alphabets::toggle(&installed, alphabet.key);
  let Ok(()) = LocalDefaults::run(console_input_alphabets::choose(&keys));
  let Ok(updated) = LocalDefaults::run(console_input_alphabets::current());

  match Equality::from(updated.iter().any(|other| other.key == alphabet.key) == install) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(LayoutFault::Save),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_dropdown_separates_installed_choices_from_installable_layouts() {
    let Ok(installed) = console_input_alphabets::read("latin,thai");
    let Ok(latin) = console_input_alphabets::latin();
    let rendered = |menu| {
      let Ok(rows) = rows(menu, &installed, latin, |_| {}, |_, _| {});

      rows
        .into_iter()
        .skip(2)
        .map(|row| (row.says, row.aside))
        .collect::<Vec<_>>()
    };

    assert_eq!(
      rendered(KeyboardMenu::Closed),
      [
        (String::from("Keyboard Layout"), String::from("Latin ▾")),
        (
          String::from("Open the on-screen keyboard automatically"),
          String::new()
        ),
        (
          String::from("Close the on-screen keyboard automatically"),
          String::new()
        ),
      ]
    );
    let open = rendered(KeyboardMenu::Open);
    assert!(open.contains(&(String::from("Latin"), String::from(NOW))));
    assert!(open.contains(&(String::from("Thai"), String::from(""))));
    assert!(open.iter().any(|(label, _)| label == "Install Layout…"));
    assert!(!open.iter().any(|(label, _)| label == "Greek"));
    assert!(
      rendered(KeyboardMenu::Install)
        .iter()
        .any(|(label, _)| label == "Greek")
    );
    assert_eq!(
      rendered(KeyboardMenu::Remove),
      [(String::from("Thai"), String::from(""))]
    );
  }
}
