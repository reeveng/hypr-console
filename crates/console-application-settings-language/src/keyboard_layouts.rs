use console_core_computer_concepts::Equality;
use std::fmt;

use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_device_default_applications::keyboard::AutomaticAction;
use console_input_alphabets::Alphabet;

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
  rows_with::<console_application_settings_controls::Linux>(menu, installed, active, back, open)
}

pub fn rows_with<P: crate::LanguageSettings>(
  menu: KeyboardMenu,
  installed: &[&'static Alphabet],
  active: &Alphabet,
  back: impl Chosen,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Vec<Row>, Never> {
  let Ok(mut rows) = menu_header(menu, back);

  match menu {
    KeyboardMenu::Closed | KeyboardMenu::Open => {
      let Ok(choices) = keyboard_choices::<P>(menu, installed, active, open);
      rows.extend(choices);
    }
    KeyboardMenu::Install => {
      let Ok(choices) = layout_actions::<P>(installed, LayoutAction::Install, open);
      rows.extend(choices);
    }
    KeyboardMenu::Remove => {
      let Ok(choices) = layout_actions::<P>(installed, LayoutAction::Remove, open);
      rows.extend(choices);
    }
  }

  Ok(rows)
}

fn menu_header(menu: KeyboardMenu, back: impl Chosen) -> Result<Vec<Row>, Never> {
  let Ok(keyboards) = LocalLocale::run(text(&Word::Keyboards));
  let (parent, title) = match menu {
    KeyboardMenu::Closed => {
      let Ok(language) = console_application_settings_controls::rows::the_language();
      (language, keyboards)
    }
    KeyboardMenu::Open => (keyboards.clone(), keyboards),
    KeyboardMenu::Install => {
      let Ok(install) = LocalLocale::run(text(&Word::InstallKeyboardLayout));
      (keyboards, install)
    }
    KeyboardMenu::Remove => {
      let Ok(remove) = LocalLocale::run(text(&Word::RemoveKeyboardLayout));
      (keyboards, remove)
    }
  };
  let Ok(way_back) = Row::back(&parent, back);
  let Ok(heading) = Row::naming(title.trim_end_matches('…'), Aside(""));
  Ok(vec![way_back, heading])
}

fn keyboard_choices<P: crate::LanguageSettings>(
  menu: KeyboardMenu,
  installed: &[&'static Alphabet],
  active: &Alphabet,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Vec<Row>, Never> {
  let (next, arrow, choices) = match menu {
    KeyboardMenu::Closed => (KeyboardMenu::Open, "▾", Vec::new()),
    KeyboardMenu::Open => {
      let Ok(available) = installed_rows::<P>(installed, active, open.clone());
      (KeyboardMenu::Closed, "▴", available)
    }
    KeyboardMenu::Install | KeyboardMenu::Remove => return Ok(Vec::new()),
  };
  let Ok(chooses) = opening(next, open.clone());
  let Ok(layout) = LocalLocale::run(text(&Word::KeyboardLayout));
  let Ok(dropdown) = Row::new(&layout, Aside(&format!("{} {arrow}", active.says)), chooses);
  let mut rows = vec![dropdown];
  rows.extend(choices);

  for action in AutomaticAction::EVERY {
    let Ok(automatic) = automatic_keyboard::<P>(action, menu, open.clone());
    rows.push(automatic);
  }

  Ok(rows)
}

#[derive(Clone, Copy)]
enum LayoutAction {
  Install,
  Remove,
}

fn layout_actions<P: crate::LanguageSettings>(
  installed: &[&'static Alphabet],
  change: LayoutAction,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();

  for alphabet in &console_input_alphabets::EVERY {
    let present = installed.iter().any(|other| other.key == alphabet.key);
    let action: fn(&Alphabet) -> Result<(), LayoutFault> = match (
      change,
      present,
      alphabet.key == console_input_alphabets::LATIN,
    ) {
      (LayoutAction::Install, false, _) => P::install,
      (LayoutAction::Remove, true, false) => P::remove,
      _unavailable => continue,
    };
    let close = open.clone();
    let Ok(handler) = Handler::and_stay(move |showing| {
      let Ok(()) = finish(action(alphabet), showing, &close);
    });
    let Ok(row) = Row::new(alphabet.says, Aside(""), handler);
    rows.push(row);
  }

  Ok(rows)
}

fn automatic_keyboard<P: crate::LanguageSettings>(
  action: AutomaticAction,
  menu: KeyboardMenu,
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Row, Never> {
  let Ok(automatic) = P::automatic(action);
  let Ok(schema) = action.schema();
  console_application_settings_general::preferences::toggle(
    schema,
    automatic,
    move |showing, next| {
      let Ok(()) = P::set_automatic(action, next);
      open(menu, showing);
    },
  )
}

fn installed_rows<P: crate::LanguageSettings>(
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
      let selected = P::select(alphabet);
      let Ok(()) = finish(selected, showing, &close);
    });
    let Ok(row) = Row::new(alphabet.says, Aside(mark), choose);
    rows.push(row);
  }

  let Ok(actions) = management_links(installed, open);
  rows.extend(actions);
  Ok(rows)
}

fn management_links(
  installed: &[&'static Alphabet],
  open: impl Fn(KeyboardMenu, &dyn Showing) + Clone + Send + Sync + 'static,
) -> Result<Vec<Row>, Never> {
  let mut rows = Vec::new();

  match installed.len().cmp(&console_input_alphabets::EVERY.len()) {
    std::cmp::Ordering::Less => {
      let Ok(row) = link(
        Word::InstallKeyboardLayout,
        KeyboardMenu::Install,
        open.clone(),
      );
      rows.push(row);
    }
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
  }

  let removable = installed
    .iter()
    .any(|alphabet| alphabet.key != console_input_alphabets::LATIN);
  let Ok(removal) = removable
    .then(|| link(Word::RemoveKeyboardLayout, KeyboardMenu::Remove, open))
    .transpose();
  rows.extend(removal);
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

pub enum LayoutFault {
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
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          "Could not change the keyboard layout",
          Some(&fault.to_string()),
        ),
      );
      showing.refresh();
    }
  }

  Ok(())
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
