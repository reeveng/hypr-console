//! The Language settings tab and its subpages.

use console_core_atomic_writes::LocalFiles;
use std::path::Path;
use std::sync::OnceLock;

use console_core_external_programs::Program;
use console_core_never::Never;
use console_input_language::LocalLanguage;
use console_panel_user_interface::before::{LocalObservations, keep, last};
use console_panel_user_interface::page::Page;
use console_panel_user_interface::running::run_output;

use console_application_settings_controls::rows::computed;
use console_application_settings_navigation::choosing::{
  Deeper, Destination, KeyboardMenu, SettingsEvent, Under, under,
};
use console_application_settings_navigation::{
  Navigation, back_up, backed, looking_at, open, press,
};

use crate::languages::{self, Language, Names};
use crate::rows::{
  Languages, dictation_rows, dictation_says, language_picker_rows, language_rows, place_rows,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Description<'a>(&'a str);

fn run(at: &str, what: Description<'_>) -> Result<String, Never> {
  let Ok(held) = LocalFiles::run(console_core_atomic_writes::read(Path::new(at)));

  Ok(match held {
    console_core_atomic_writes::Stored::Text(said) => said,
    console_core_atomic_writes::Stored::Absent => String::new(),
    console_core_atomic_writes::Stored::Failed(fault) => {
      console_core_logging::warn!(
        "settings-panel: {at} is {}, and it will not be read: {fault}. The list is \
                 drawn empty, which is a machine that says it can do nothing rather than one \
                 that quietly offers half.",
        what.0
      );

      String::new()
    }
  })
}

fn names() -> Result<&'static Names, Never> {
  #[cfg_attr(
    dylint_lib = "explicit044_no_ambient_value",
    allow(
      explicit044_no_ambient_value,
      reason = "the names glibc gives the languages it ships, which are part of the installed system and do not change while a panel is up; the panel is an actor whose state is the row someone is looking at, and a table of language names is not that"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit068_no_global_mutable_state",
    expect(
      explicit068_no_global_mutable_state,
      reason = "the process parses the installed ISO name tables once and shares an immutable lookup table"
    )
  )]
  static ASKED: OnceLock<Names> = OnceLock::new();

  Ok(ASKED.get_or_init(|| {
    let Ok(names) = Names::here();

    names
  }))
}

fn supported_languages() -> Result<&'static Vec<Language>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit044_no_ambient_value",
    allow(
      explicit044_no_ambient_value,
      reason = "what glibc can be asked to make, read off the installed system and unchanged while a panel is up; which of them has been made is the half that changes, and `generated` reads that again at every draw"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit068_no_global_mutable_state",
    expect(
      explicit068_no_global_mutable_state,
      reason = "the process discovers installed locales once and only borrows the resulting snapshot"
    )
  )]
  static ASKED: OnceLock<Vec<Language>> = OnceLock::new();

  Ok(ASKED.get_or_init(|| {
    let Ok(said) = run(
      languages::SUPPORTED,
      Description("every language glibc can make"),
    );
    let Ok(supported) = languages::supported(&said);
    let Ok(names) = names();
    let Ok(spoken) = languages::languages(&supported, names);

    spoken
  }))
}

fn generated() -> Result<Vec<String>, Never> {
  let Ok(said) =
    console_panel_user_interface::running::background(run_output(Program::Locale, &["-a"]));

  languages::generated(&said)
}

fn lang() -> Result<Option<String>, Never> {
  let Ok(said) = console_panel_user_interface::running::background(run_output(
    Program::Localectl,
    &["status"],
  ));

  languages::parse_lang(&said)
}

const LANGUAGE_NAME: &str = "current language name";

fn language_top(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(current) = lang();
  let language = match current {
    Some(language) => language,
    None => {
      let Ok(cached) = LocalObservations::run(last(LANGUAGE_NAME));

      return language_preview(looking, &cached);
    }
  };
  let Ok(spoken) = supported_languages();
  let Ok(standing) = languages::current_locale(spoken, Some(&language));
  let says = match standing.as_ref() {
    Some(locale) => {
      let Ok(names) = names();
      let Ok(says) = names.says(locale);

      says
    }
    None => language,
  };
  let Ok(()) = LocalObservations::run(keep(LANGUAGE_NAME, says.as_bytes()));

  language_preview(looking, &says)
}

fn language_preview(
  looking: &Navigation,
  says: &str,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(active) = LocalLanguage::run(console_input_language::active());

  let Ok(heard) = console_input_dictation::languages::current();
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

fn language_tab(
  looking: &Navigation,
) -> Result<Vec<console_panel_user_interface::page::Row>, Never> {
  let Ok(onto) = looking_at(looking);
  let Ok(under) = under(&onto);

  match under {
    Under::Language => {}
    Under::Configuration | Under::Wallpaper => return language_top(looking),
  }

  match onto {
    Destination::Languages => {
      let Ok(back) = back_up(looking);
      let Ok(spoken) = supported_languages();
      let Ok(lang) = lang();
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
    Destination::Language(deeper) => {
      let Ok(back) = back_up(looking);
      let Ok(spoken) = supported_languages();
      let Ok(names) = names();
      let Ok(lang) = lang();
      let Ok(standing) = languages::current_locale(spoken, lang.as_deref());
      let Ok(generated) = generated();

      let language = match spoken
        .iter()
        .find(|language| language.language == deeper.name)
      {
        Some(language) => language,
        None => return language_top(looking),
      };

      place_rows(language, names, &generated, standing.as_ref(), back)
    }
    Destination::Alphabets(menu) => {
      let Ok(back) = back_up(looking);
      let Ok(chosen) = console_default_applications::keyboard::LocalDefaults::run(
        console_input_alphabets::current(),
      );
      let Ok(active) = LocalLanguage::run(console_input_language::active());
      let panel = looking.clone();

      crate::keyboard_layouts::rows(menu, &chosen, active, back, move |menu_2, showing| {
        let Ok(()) = press(
          &panel,
          SettingsEvent::Opened(Destination::Alphabets(menu_2)),
          showing,
        );
      })
    }
    Destination::Dictation => {
      let Ok(back) = back_up(looking);
      let Ok(chosen) = console_input_dictation::languages::current();

      dictation_rows(&chosen, back)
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
    | Destination::QuickWorkspaceApps(_) => language_top(looking),
  }
}

pub fn page(title: &str, looking: &Navigation) -> Result<Page, Never> {
  let drawing_language = looking.clone();
  let waiting = looking.clone();

  let Ok(asked) = computed(move || language_tab(&drawing_language));
  let Ok(page) = Page::new(title, asked);
  let Ok(with_preview) = page.meanwhile(move || {
    let Ok(destination) = looking_at(&waiting);
    let Ok(section) = under(&destination);

    match section {
      Under::Language => Vec::new(),
      Under::Configuration | Under::Wallpaper => {
        let Ok(cached) = LocalObservations::run(last(LANGUAGE_NAME));
        let Ok(rows) = language_preview(&waiting, &cached);

        rows
      }
    }
  });
  backed(with_preview, looking)
}
