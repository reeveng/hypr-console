use crate::languages::{Language, Locale, Made, Names, generation_state};
use console_application_settings_controls::rows::{Chosen, leading, running, the_language};
use console_application_settings_controls::words::Word;
use console_core_arithmetic::WithinLimitsAdd;

use console_core_computer_concepts::Equality;

use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_panel_user_interface::page::{Aside, Handler, NOW, Row};

pub fn dictation_rows(language: &str, back: impl Chosen) -> Result<Vec<Row>, Never> {
  dictation_rows_with::<console_application_settings_controls::Linux>(language, back)
}

pub fn dictation_rows_with<P: crate::LanguageSettings>(
  language: &str,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(tab) = the_language();
  let Ok(way_back) = Row::back(&tab, move |showing| leaving(showing));
  let Ok(listens) = LocalLocale::run(text(&Word::DictationLanguage));
  let Ok(naming) = Row::naming(&listens, Aside(""));
  let mut rows = vec![way_back, naming];

  for offered in &console_input_dictation::languages::EVERY {
    let mark = match Equality::from(offered.key == language) {
      Equality::Equal => NOW,
      Equality::Unequal => "",
    };
    let key = offered.key;
    let back_2 = back.clone();
    let Ok(chooses) = Handler::and_stay(move |showing| {
      let Ok(()) = P::set_dictation(key);

      back_2(showing);
    });
    let Ok(row) = Row::new(offered.says, Aside(mark), chooses);

    rows.push(row);
  }

  Ok(rows)
}

pub fn dictation_says(language: &str) -> Result<String, Never> {
  let known = console_input_dictation::languages::one(language)?;

  Ok(match known.map(|found| found.says.to_string()) {
    Some(says) => says,
    None => String::new(),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Languages<'a> {
  pub says: &'a str,
  pub types: &'a str,
  pub listens: &'a str,
}

pub fn language_rows(languages: Languages<'_>, into: [Handler; 3]) -> Result<Vec<Row>, Never> {
  let [words, keyboard, dictation] = into;

  let Ok(what_says) = LocalLocale::run(text(&Word::PreferredLanguage));
  let Ok(what_types) = LocalLocale::run(text(&Word::Keyboards));
  let Ok(what_listens) = LocalLocale::run(text(&Word::DictationLanguage));

  let Ok(row) = Row::new(&what_says, Aside(languages.says), words);
  let Ok(said) = row.opening();
  let Ok(row_2) = Row::new(&what_types, Aside(languages.types), keyboard);
  let Ok(typed) = row_2.opening();
  let Ok(row_3) = Row::new(&what_listens, Aside(languages.listens), dictation);
  let Ok(heard) = row_3.opening();

  let Ok(english) = LocalLocale::run(text(&Word::EnglishOnly));
  let Ok(standing) = Row::placeholder(&english);

  Ok(vec![said, typed, heard, standing])
}

pub fn language_picker_rows(
  languages: &[Language],
  standing: Option<&Locale>,
  back: impl Chosen,
  opening: impl Fn(u32, &str) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(what_says) = LocalLocale::run(text(&Word::PreferredLanguage));
  let Ok(mut rows) = leading(&what_says, back);

  let Ok(first) = console_core_number_conversion::fitted::<_, u32>(rows.len());
  let here = match standing.map(|locale| locale.language.clone()) {
    Some(here) => here,
    None => String::new(),
  };

  for (at, language) in languages.iter().enumerate() {
    let mark = match Equality::from(language.language == here) {
      Equality::Equal => NOW,
      Equality::Unequal => "",
    };
    let Ok(at_2) = console_core_number_conversion::fitted::<_, u32>(at);
    let Ok(opens) = opening(at_2.within_limits_add(first), &language.language);
    let Ok(row) = Row::new(&language.says, Aside(mark), opens);
    let Ok(row_2) = row.opening();

    rows.push(row_2);
  }

  Ok(rows)
}

pub fn place_rows(
  language: &Language,
  names: &Names,
  generated: &[String],
  standing: Option<&Locale>,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  place_rows_with::<console_application_settings_controls::Linux>(
    language, names, generated, standing, back,
  )
}

pub fn place_rows_with<P: crate::LanguageSettings>(
  language: &Language,
  names: &Names,
  generated: &[String],
  standing: Option<&Locale>,
  back: impl Chosen,
) -> Result<Vec<Row>, Never> {
  let leaving = back.clone();
  let Ok(where_) = LocalLocale::run(text(&Word::Region));
  let Ok(mut rows) = leading(&where_, leaving);

  let Ok(here) = place_rows_with_standing(standing);

  for locale in &language.locales {
    let mark = match Equality::from(locale.name == here) {
      Equality::Equal => NOW.to_string(),
      Equality::Unequal => String::new(),
    };
    let Ok(region) = names.where_(locale);
    let says = match region.as_str() {
      "" => language.says.clone(),
      _ => region,
    };

    let Ok(made) = generation_state(generated, locale);

    let Ok(note) = place_rows_with_for_locale(made);

    let Ok(choosing) = P::set_locale(locale);
    let Ok(chooses) = running(choosing, note, back.clone());
    let Ok(row) = Row::new(&says, Aside(&mark), chooses);

    rows.push(row);
  }

  Ok(rows)
}

fn place_rows_with_standing(standing: Option<&Locale>) -> Result<String, Never> {
  Ok(match standing.map(|locale| locale.name.clone()) {
    Some(here) => here,
    None => String::new(),
  })
}

fn place_rows_with_for_locale(made: Made) -> Result<Option<String>, Never> {
  Ok(match made {
    Made::Yes => None,
    Made::No => {
      let Ok(making) = LocalLocale::run(text(&Word::PreparingLanguage));

      Some(making)
    }
  })
}
