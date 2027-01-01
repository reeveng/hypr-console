//! The Language settings tab and its subpages.

use console_application_settings_controls::{Reading, rows::previewed};
use console_application_settings_navigation::choosing::{
  Deeper, Destination, KeyboardMenu, SettingsEvent, Under, under,
};
use console_application_settings_navigation::{
  Navigation, back_up, backed, looking_at, open, press,
};

use crate::languages;
use crate::rows::{
  Languages, dictation_rows_with, dictation_says, language_picker_rows, language_rows,
  place_rows_with,
};
use console_core_never::Never;
use console_panel_user_interface::page::Page;

fn language_top<P: crate::LanguageSettings>(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(current) = P::language();
  let language = match current {
    Some(language) => language,
    None => {
      let Ok(cached) = P::last_language();

      return language_preview::<P>(looking, &cached);
    }
  };
  let Ok(spoken) = P::supported();
  let Ok(standing) = languages::current_locale(spoken, Some(&language));
  let says = match standing.as_ref() {
    Some(locale) => {
      let Ok(names) = P::names();
      let Ok(says) = names.says(locale);

      says
    }
    None => language,
  };
  let Ok(()) = P::remember(&says);

  language_preview::<P>(looking, &says)
}

fn language_preview<P: crate::LanguageSettings>(
  looking: &Navigation,
  says: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(active) = P::active();

  let Ok(heard) = P::dictation();
  let Ok(listens) = dictation_says(&heard);

  let Ok(words) = open(looking, Destination::Languages);
  let Ok(keyboard) = open(looking, Destination::Alphabets(KeyboardMenu::Closed));
  let Ok(dictation) = open(looking, Destination::Dictation);

  language_rows(
    Languages {
      says,
      types: active.says,
      listens: &listens,
    },
    [words, keyboard, dictation],
  )
}

fn language_tab<P: crate::LanguageSettings>(
  looking: &Navigation,
  reading: Reading,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(onto) = looking_at(looking);
  let Ok(under) = under(&onto);

  match (reading, under) {
    (Reading::Cached, Under::Language) => return Ok(Vec::new()),
    (Reading::Cached, Under::Configuration | Under::Wallpaper) => {
      let Ok(cached) = P::last_language();
      return language_preview::<P>(looking, &cached);
    }
    (Reading::Fresh, Under::Language | Under::Configuration | Under::Wallpaper) => {}
  }

  language_destination::<P>(looking, onto)
}

fn language_destination<P: crate::LanguageSettings>(
  looking: &Navigation,
  onto: Destination,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  match onto {
    Destination::Languages => {
      let Ok(back) = back_up(looking);
      let Ok(spoken) = P::supported();
      let Ok(lang) = P::language();
      let Ok(standing) = languages::current_locale(spoken, lang.as_deref());

      language_picker_rows(spoken, standing.as_ref(), back, |at, language| {
        open(
          looking,
          Destination::Language(Deeper {
            name: language.to_string(),
            at,
          }),
        )
      })
    }
    Destination::Language(deeper) => language_places::<P>(looking, deeper),
    Destination::Alphabets(menu) => {
      let Ok(back) = back_up(looking);
      let Ok(chosen) = P::layouts();
      let Ok(active) = P::active();
      let panel = looking.clone();

      crate::keyboard_layouts::rows_with::<P>(
        menu,
        &chosen,
        active,
        back,
        move |menu_2, showing| {
          let Ok(()) = press(
            &panel,
            SettingsEvent::Opened(Destination::Alphabets(menu_2)),
            showing,
          );
        },
      )
    }
    Destination::Dictation => {
      let Ok(back) = back_up(looking);
      let Ok(chosen) = P::dictation();

      dictation_rows_with::<P>(&chosen, back)
    }
    Destination::Settings
    | Destination::Search
    | Destination::Kind(_)
    | Destination::Meeting(_)
    | Destination::Zones
    | Destination::Zone(_)
    | Destination::Clock
    | Destination::Wallpaper(_)
    | Destination::QuickWorkspace
    | Destination::QuickWorkspaceApps(_) => language_top::<P>(looking),
  }
}

fn language_places<P: crate::LanguageSettings>(
  looking: &Navigation,
  deeper: Deeper,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(back) = back_up(looking);
  let Ok(spoken) = P::supported();
  let Ok(names) = P::names();
  let Ok(lang) = P::language();
  let Ok(standing) = languages::current_locale(spoken, lang.as_deref());
  let Ok(generated) = P::generated();

  let language = match spoken
    .iter()
    .find(|language| language.language == deeper.name)
  {
    Some(found) => found,
    None => return language_top::<P>(looking),
  };

  place_rows_with::<P>(language, names, &generated, standing.as_ref(), back)
}

pub fn page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  page_with::<console_application_settings_controls::Linux>(title, looking)
}

pub fn page_with<P: crate::LanguageSettings>(
  title: &str,
  looking: &Navigation,
) -> Result<Page, Never> {
  let drawing = looking.clone();
  let Ok(page) = previewed(title, move |reading| language_tab::<P>(&drawing, reading));

  let automatic = console_device_default_applications::keyboard::AutomaticAction::EVERY
    .into_iter()
    .map(|action| {
      let Ok(schema) = action.schema();
      schema.key
    });
  let mut watching = page;

  for key in [crate::DICTATION.key, console_input_alphabets::SETTING]
    .into_iter()
    .chain(automatic)
  {
    let Ok(updated) = watching.with_subscription(
      console_program_contract::EventGroup::Default(key.to_owned()),
      console_device_events_client::again::always,
    );
    watching = updated;
  }

  backed(watching, looking)
}
