//! Settings rows available through the settings panel.

pub use console_application_settings_battery::rows::{
  battery_rows, dwindling, power_rows, threshold,
};
pub use console_application_settings_books::rows::books_rows;
pub use console_application_settings_controls::rows::{
  Chosen, OFF, ON, Offered, configuration, one_of, switch, tabs, the_clock, the_language,
  turned_by, where_you_are,
};
pub use console_application_settings_display::rows::{
  ScreenScale, following, home_rows, screen_rows, warmth,
};
pub use console_application_settings_general::rows::{
  called_row, clock_rows, engine_says, game_row, region_rows, search_rows, set_engine_command,
  zone_rows,
};
pub use console_application_settings_language::rows::{
  Languages, dictation_rows, dictation_says, language_picker_rows, language_rows, place_rows,
};
pub use console_application_settings_network::rows::{
  LOOK, LOOKING, Opens, SHOW_CODE, bluetooth_rows, meeting_rows, strength, wifi_rows,
};
pub use console_application_settings_notifications::rows::notifications_rows;
pub use console_application_settings_security::rows::{lock_screen, measurements, security_rows};
pub use console_application_settings_sound::rows::sound_effects;

#[cfg(test)]
mod tests {
  use std::collections::BTreeSet;

  use console_application_books::appearance::{self, Appearance, Paint, TYPEFACES, Typeface};
  use console_application_settings_battery::rows::inactivity_rows;
  use console_application_settings_controls::rows::adjustment;
  use console_application_settings_controls::words::Word;
  use console_core_controls::Switch;
  use console_core_external_programs::Program;
  use console_core_localization::{Localized, text};
  use console_core_never::Never;
  use console_core_number_conversion::index;
  use console_default_applications::clock::Clock;
  use console_home_screen::shape::Shape;
  use console_night_light::NightShift;
  use console_panel_user_interface::page::{
    Action, Active, Control, Handler, Heading, Level, NOW, Row, Showing,
  };
  use console_response_times::measuring::Measuring;

  use crate::hours;
  use crate::languages::{Language, Names};
  use crate::size::{EVERY, Size};
  use crate::turning::{self, Turn};

  use super::*;

  type Failure = Box<dyn std::error::Error>;

  type Recorded = std::sync::mpsc::Receiver<(u32, String)>;

  trait Opening: Fn(u32, &str) -> Result<Handler, Never> {}

  impl<F: Fn(u32, &str) -> Result<Handler, Never>> Opening for F {}

  fn nothing() -> Result<Level, Never> {
    adjustment(|_| ())
  }

  fn nowhere() -> Result<impl Chosen, Never> {
    Ok(|_: &dyn Showing| ())
  }

  fn grid() -> Result<Vec<Row>, Never> {
    let Ok(rows) = nothing();
    let Ok(columns) = nothing();
    let Ok(size) = nothing();

    home_rows(Shape::USUAL, rows, columns, size)
  }

  fn opening(_: u32, _: &str) -> Result<Handler, Never> {
    Handler::and_stay(|_| ())
  }

  fn says(rows: &[Row]) -> Result<Vec<&str>, Never> {
    Ok(rows.iter().map(|row| row.says.as_str()).collect())
  }

  fn marked(rows: &[Row]) -> Result<Vec<&str>, Never> {
    Ok(
      rows
        .iter()
        .filter(|row| row.now() == Ok(Active::Yes))
        .map(|row| row.says.as_str())
        .collect(),
    )
  }

  fn offered<'a>(
    rows: &'a [Row],
    said: &str,
  ) -> Result<(Vec<&'a str>, Option<&'a str>), Failure> {
    let found = row(rows, said)?;
    let choices = found
      .choices
      .as_ref()
      .ok_or(format!("{said:?} carries no choices"))?;
    let Ok(at) = index(choices.chosen);
    let every: Vec<&str> = choices.said.iter().map(String::as_str).collect();
    let chosen = every.get(at).copied();

    Ok((every, chosen))
  }

  fn row<'a>(rows: &'a [Row], said: &str) -> Result<&'a Row, Failure> {
    let found = rows
      .iter()
      .find(|row| row.says == said)
      .ok_or(format!("no row says {said:?}"))?;

    Ok(found)
  }

  fn at(rows: &[Row], place: u32) -> Result<&Row, Failure> {
    let Ok(place_at) = index(place);
    let found = rows
      .get(place_at)
      .ok_or(format!("no row {place} among {}", rows.len()))?;

    Ok(found)
  }

  fn part(rows: &[Row], (from, to): (u32, u32)) -> Result<&[Row], Failure> {
    let Ok(start) = index(from);
    let Ok(end) = index(to);
    let part = rows
      .get(start..end)
      .ok_or(format!("no rows {from} to {to} among {}", rows.len()))?;

    Ok(part)
  }

  fn after(rows: &[Row], skipped: u32) -> Result<&[Row], Failure> {
    let Ok(start) = index(skipped);
    let part = rows
      .get(start..)
      .ok_or(format!("no rows after {skipped} among {}", rows.len()))?;

    Ok(part)
  }

  fn from<'a>(rows: &'a [Row], said: &str) -> Result<&'a [Row], Never> {
    Ok(match rows.iter().position(|row| row.says == said) {
      Some(start) => match rows.get(start..) {
        Some(rest) => rest,
        None => &[],
      },
      None => &[],
    })
  }

  fn searching(engine: &str) -> Result<Vec<Row>, Never> {
    let Ok(nowhere) = nowhere();

    search_rows(engine, nowhere)
  }

  fn listening_for(language: &str) -> Result<Vec<Row>, Never> {
    let Ok(nowhere) = nowhere();

    dictation_rows(language, nowhere)
  }

  fn sized(standing: Option<Size>) -> Result<Vec<Row>, Never> {
    let Ok(level) = nothing();
    let Ok(grid) = grid();

    screen_rows(
      Some(50),
      level,
      None,
      NightShift::Off,
      Some(ScreenScale {
        connector: None,
        zoom: standing,
        turn: None,
      }),
      grid,
    )
  }

  fn battery() -> Result<Vec<Row>, Never> {
    battery_rows(Some("balanced"), console_battery::Levels::default(), |_| {
      nothing()
    })
  }

  fn sample_languages() -> Result<Vec<Language>, Never> {
    let Ok(names) = Names::none();
    let Ok(supported) = crate::languages::supported(
      "en_GB.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\nnl_NL.UTF-8 UTF-8\nth_TH.UTF-8 UTF-8",
    );

    crate::languages::languages(&supported, &names)
  }

  fn recorder() -> Result<(Recorded, impl Opening), Never> {
    let (telling, seen) = std::sync::mpsc::sync_channel(128);

    Ok((seen, move |at: u32, name: &str| {
      assert_eq!(telling.try_send((at, name.to_string())), Ok(()));
      Handler::and_stay(|_| ())
    }))
  }

  fn opened(seen: &Recorded) -> Result<Vec<(u32, String)>, Never> {
    Ok(seen.try_iter().collect())
  }

  fn opened_from(rows: &[Row], seen: &[(u32, String)]) -> Result<(), Never> {
    for (place, says) in seen {
      let Ok(place_at) = index(*place);
      let standing = rows.get(place_at).map(|row| row.says.as_str());

      assert_eq!(
        standing,
        Some(says.as_str()),
        "opened from row {place}, and that row is {standing:?}"
      );
    }

    Ok(())
  }

  fn language() -> Result<Vec<Row>, Never> {
    let Ok(nothing) = Handler::and_stay(|_| ());
    let Ok(also) = Handler::and_stay(|_| ());
    let Ok(third) = Handler::and_stay(|_| ());

    language_rows(
      Languages {
        says: "English (United Kingdom)",
        types: "Latin, Thai",
        listens: "Dutch",
      },
      [nothing, also, third],
    )
  }

  #[test]
  fn measurements_say_whether_they_are_on() {
    let Ok(off) = measurements(Measuring::Off);
    let Ok(on) = measurements(Measuring::On);

    assert_eq!(
      (off.says.as_str(), off.control),
      ("Measurements", Some(Control::Switch(Switch::Off)))
    );
    assert_eq!(on.control, Some(Control::Switch(Switch::On)));
    assert!(off.does.is_some(), "the row is a switch someone can press");
  }

  #[test]
  fn the_display_brightness_is_a_level() -> Result<(), Failure> {
    let Ok(screen) = sized(Some(Size::Normal));
    let screen_first = at(&screen, 0)?;
    assert!(screen_first.level.is_some(), "the screen is not a level");

    Ok(())
  }

  #[test]
  fn the_profile_in_use_is_the_one_chosen() -> Result<(), Failure> {
    let Ok(rows) = battery_rows(
      Some("performance"),
      console_battery::Levels::default(),
      |_| nothing(),
    );
    let high = Word::HighPower.english();
    let (_speeds, chosen) = offered(&rows, &Word::PowerMode.english())?;

    assert_eq!(chosen, Some(high.as_str()));
    assert_eq!(
      marked(&rows),
      Ok(Vec::new()),
      "a speed is still written as a row of its own"
    );

    Ok(())
  }

  #[test]
  fn the_battery_tab_opens_on_stopping_the_machine() -> Result<(), Failure> {
    let Ok(rows) = battery();
    let rows_part = part(&rows, (0, 4))?;
    let Ok(said) = says(rows_part);

    assert_eq!(said, ["Sleep", "Restart", "Shut Down", "Log Out"]);

    Ok(())
  }

  #[test]
  fn the_three_speeds_are_one_row_with_the_least_of_them_first() -> Result<(), Failure> {
    let Ok(rows) = battery();
    let Ok(actions) = power_rows();
    let Ok(controls) = console_core_number_conversion::fitted::<_, u32>(actions.len());
    let named = at(&rows, controls)?;
    let (speeds, chosen) = offered(&rows, &Word::PowerMode.english())?;
    let automatic = Word::Automatic.english();

    assert_eq!(
      named.says,
      Word::PowerMode.english(),
      "the speeds are not under stopping the machine"
    );
    assert_eq!(
      speeds,
      [
        Word::LowPower.english(),
        Word::Automatic.english(),
        Word::HighPower.english()
      ]
    );
    assert_eq!(chosen, Some(automatic.as_str()));

    Ok(())
  }

  #[test]
  fn the_books_tab_marks_the_page_the_ink_and_the_face_that_were_chosen() -> Result<(), Failure> {
    let Ok(grid) = appearance::grid();
    let page = grid
      .get(2)
      .and_then(|row| row.get(3))
      .ok_or("the grid has a third row of four")?;
    let now = Appearance {
      background: Paint::Chosen(*page),
      text: Paint::Desktop,
      typeface: Typeface::Monospaced,
      ..Appearance::default()
    };
    let Ok(rows) = books_rows(now);
    let marked: Vec<&str> = rows
      .iter()
      .filter(|row| row.aside == NOW)
      .map(|row| row.says.as_str())
      .collect();

    assert_eq!(
      marked,
      ["Default", "Monospaced"],
      "the ink is the desktop's and the face was chosen"
    );

    let lit: Vec<(u32, console_panel_user_interface::page::Face)> = rows
      .iter()
      .filter_map(|row| row.buttons.as_ref())
      .flat_map(|across| {
        across
          .presses
          .iter()
          .filter(|press| press.now == Active::Yes)
          .map(move |press| (across.at, press.face))
      })
      .collect();

    assert_eq!(
      lit,
      [(3, console_panel_user_interface::page::Face::Swatch(*page))],
      "the page chosen is the one swatch lit, and it is where the row starts"
    );
    assert_eq!(
      rows.len(),
      grid
        .len()
        .saturating_add(1)
        .saturating_mul(2)
        .saturating_add(3)
        .saturating_add(TYPEFACES.len())
    );

    Ok(())
  }

  #[test]
  fn each_power_source_has_its_own_display_and_sleep_controls() {
    let Ok(rows) = inactivity_rows(console_battery::PowerSource::OnBattery);
    let find = |name| rows.iter().filter(|row| row.says == name).count();
    assert_eq!(find("On Battery"), 1);
    assert_eq!(find("Plugged In"), 1);
    assert_eq!(find("Turn Displays Off After Inactivity"), 2);
    assert_eq!(find("Suspend After Inactivity"), 2);
    let Ok(display) = sized(None);
    assert!(
      !display
        .iter()
        .any(|row| row.says.contains("After Inactivity"))
    );
  }

  #[test]
  fn the_screen_and_how_hard_the_machine_works_are_two_tabs() {
    let Ok(rows) = battery();
    let Ok(said) = says(&rows);
    let battery = said.join("\n");

    for screen in [Word::Brightness.english(), Word::DisplayZoom.english()] {
      assert!(
        !battery.contains(&screen),
        "{screen:?} is still on the Battery tab"
      );
    }

    assert!(
      !battery.contains("night colors"),
      "the evening is still on the Battery tab"
    );
  }

  #[test]
  fn the_sizes_are_one_row_with_the_smallest_of_them_first() -> Result<(), Failure> {
    let Ok(rows) = sized(Some(Size::Normal));
    let (ladder, chosen) = offered(&rows, &Word::DisplayZoom.english())?;
    let usual = Word::SizeDefault.english();

    assert_eq!(
      ladder,
      [
        Word::SizeSmallest.english(),
        Word::SizeSmaller.english(),
        Word::SizeDefault.english(),
        Word::SizeLarger.english(),
        Word::SizeLargest.english(),
      ]
    );
    assert_eq!(chosen, Some(usual.as_str()));
    assert!(
      rows
        .iter()
        .take_while(|row| row.says != Word::DisplayZoom.english())
        .any(|row| row.level.is_some()),
      "the brightness is above the sizes, not under them"
    );

    Ok(())
  }

  #[test]
  fn the_home_screens_own_shape_is_under_the_size_of_everything_else() -> Result<(), Failure> {
    let Ok(rows) = sized(Some(Size::Normal));
    let Ok(named) = from(&rows, &Word::HomeScreen.english());
    let Ok(ladder) = from(&rows, &Word::DisplayZoom.english());
    let named_after = after(named, 1)?;
    let Ok(shape) = says(named_after);

    assert!(!ladder.is_empty(), "the sizes are named");
    assert!(
      ladder.len() > named.len(),
      "the home screen is under the ladder, not over it"
    );
    let named_first = at(named, 0)?;
    assert!(
      named_first.naming,
      "the name is a row the highlight can land on"
    );
    assert_eq!(
      shape,
      [
        Word::Columns.english(),
        Word::Rows.english(),
        Word::IconSize.english()
      ]
    );

    Ok(())
  }

  #[test]
  fn the_home_screens_rows_say_what_they_are_at_and_can_all_be_moved() -> Result<(), Failure> {
    let Ok(wide) = Shape::USUAL.with_columns(7);

    let Ok(deep) = wide.with_rows(4);

    let Ok(shape) = deep.sized(console_home_screen::shape::Size::Bigger);

    let Ok(across) = nothing();
    let Ok(down) = nothing();
    let Ok(size) = nothing();
    let Ok(rows) = home_rows(shape, across, down, size);
    let moved: Vec<&str> = rows
      .iter()
      .filter(|row| row.level.is_some())
      .map(|row| row.aside.as_str())
      .collect();
    let (_sizes, chosen) = offered(&rows, &Word::IconSize.english())?;
    let larger = Word::SizeLarger.english();

    assert_eq!(
      moved,
      ["7", "4"],
      "one of them cannot be moved or says nothing"
    );
    assert_eq!(
      chosen,
      Some(larger.as_str()),
      "the icons are not at the size chosen"
    );

    Ok(())
  }

  #[test]
  fn the_way_up_the_screen_stands_is_the_one_chosen_and_every_way_is_offered()
  -> Result<(), Failure> {
    let Ok(level) = nothing();
    let Ok(grid) = grid();
    let Ok(rows) = screen_rows(
      Some(50),
      level,
      None,
      NightShift::Off,
      Some(ScreenScale {
        connector: None,
        zoom: None,
        turn: Some(Turn::Left),
      }),
      grid,
    );
    let (ways, chosen) = offered(&rows, &Word::Rotation.english())?;
    let left = Word::RotatedLeft.english();

    assert_eq!(
      ways,
      [
        Word::RotatedLeft.english(),
        Word::Standard.english(),
        Word::RotatedRight.english(),
        Word::UpsideDown.english()
      ]
    );
    assert_eq!(chosen, Some(left.as_str()));

    Ok(())
  }

  #[test]
  fn the_size_the_screen_is_at_is_the_one_chosen() -> Result<(), Failure> {
    let Ok(rows) = sized(Some(Size::Bigger));
    let larger = Word::SizeLarger.english();
    let (_ladder, chosen) = offered(&rows, &Word::DisplayZoom.english())?;

    assert_eq!(chosen, Some(larger.as_str()));

    Ok(())
  }

  #[test]
  fn a_screen_at_a_size_of_its_own_marks_none_of_the_rungs() {
    let Ok(rows) = sized(None);

    assert_eq!(marked(&rows), Ok(Vec::new()), "something is marked");
    assert_eq!(
      rows.iter().filter(|row| row.does.is_some()).count(),
      EVERY.len().saturating_add(turning::EVERY.len()),
      "a rung or a way up went missing"
    );
  }

  #[test]
  fn three_battery_thresholds_are_adjustable_and_the_final_cutoff_is_fixed() -> Result<(), Failure>
  {
    let Ok(rows) = dwindling(console_battery::Levels::default(), |_| nothing());
    let Ok(said) = says(&rows);

    assert_eq!(
      said,
      [
        Word::LowBattery.english(),
        Word::AlertAt.english(),
        Word::AlertAgainAt.english(),
        Word::ShutDownAt.english(),
        Word::EmergencyProtectionAt.english(),
      ]
    );
    let rows_after = after(&rows, 1)?;
    let (emergency, configurable) = rows_after.split_last().ok_or("an emergency threshold")?;
    assert!(
      configurable.iter().all(|row| row.level.is_some()),
      "a threshold that cannot be moved"
    );
    assert!(emergency.level.is_none());
    assert_eq!(emergency.aside, "1%");
    let second = at(&rows, 1)?;
    assert_eq!(second.aside, "25%");

    Ok(())
  }

  #[test]
  fn a_threshold_turned_off_says_so_in_a_word() {
    assert_eq!(threshold(console_battery::NEVER), Ok(Word::Never.english()));
    assert_eq!(threshold(5), Ok("5%".to_string()));
  }

  #[test]
  fn the_engine_in_use_is_the_one_marked() {
    let Ok(rows) = searching("startpage");

    assert_eq!(marked(&rows), Ok(vec!["Startpage"]));
  }

  #[test]
  fn the_browsers_are_told_without_stopping_to_ask_for_a_password() {
    let Ok(telling) = set_engine_command("startpage");

    assert_eq!(
      telling.program,
      console_program_contract::Executable::External(Program::Sudo)
    );
    assert_eq!(telling.arguments, ["-n", "console-engine", "startpage"]);
  }

  #[test]
  fn the_list_is_the_way_back_and_then_a_row_that_only_reads() -> Result<(), Failure> {
    let Ok(rows) = searching("duckduckgo");
    let Ok(configured) = configuration();
    let back = at(&rows, 0)?;
    let named = at(&rows, 1)?;

    assert!(
      back.says.ends_with(&configured),
      "{:?} is not the way back",
      back.says
    );
    assert_eq!(named.says, "Search Engine");
    assert_eq!(named.heading(), Ok(Heading::Yes));

    Ok(())
  }

  #[test]
  fn the_engine_is_named_the_way_it_is_named_on_its_own_row() {
    assert_eq!(engine_says("startpage"), Ok("Startpage".to_string()));
    assert_eq!(engine_says("telepathy"), Ok(String::new()));
  }

  #[test]
  fn the_language_being_listened_for_is_the_one_marked() {
    let Ok(rows) = listening_for("nl");

    assert_eq!(marked(&rows), Ok(vec!["Dutch"]));
  }

  #[test]
  fn chinese_is_not_on_the_list() -> Result<(), Failure> {
    let Ok(rows) = listening_for("auto");
    let Ok(said) = says(&rows);
    let rows_after = after(&rows, 2)?;
    let Ok(offered) = says(rows_after);

    assert!(!said.contains(&"Chinese"));
    assert_eq!(offered, ["Automatic", "English", "Dutch", "Thai"]);

    Ok(())
  }

  #[test]
  fn the_languages_are_a_list_under_the_tab_like_the_engines() -> Result<(), Failure> {
    let Ok(rows) = listening_for("auto");
    let Ok(tab) = the_language();
    let Ok(listens) = text(&Word::DictationLanguage);
    let back = at(&rows, 0)?;
    let named = at(&rows, 1)?;

    assert!(
      back.says.ends_with(&tab),
      "{:?} is not the way back",
      back.says
    );
    assert_eq!(named.says, listens);
    assert_eq!(named.heading(), Ok(Heading::Yes));

    Ok(())
  }

  #[test]
  fn the_language_is_named_the_way_it_is_named_on_its_own_row() {
    assert_eq!(dictation_says("th"), Ok("Thai".to_string()));
    assert_eq!(dictation_says("auto"), Ok("Automatic".to_string()));
    assert_eq!(dictation_says("zh"), Ok(String::new()));
  }

  #[test]
  fn the_language_tab_is_three_rows_that_open_and_one_that_says_what_it_does_not_do()
  -> Result<(), Failure> {
    let Ok(rows) = language();
    let Ok(words) = text(&Word::PreferredLanguage);
    let Ok(types) = text(&Word::Keyboards);
    let Ok(listens) = text(&Word::DictationLanguage);
    let Ok(english) = text(&Word::EnglishOnly);
    let three = part(&rows, (0, 3))?;
    let Ok(said) = says(three);

    assert_eq!(said, [words.as_str(), types.as_str(), listens.as_str()]);

    for row in three {
      assert_eq!(row.acts(), Ok(Action::Yes), "{:?}", row.says);
    }

    assert_eq!(rows.last().map(|row| row.says.clone()), Some(english));

    Ok(())
  }

  #[test]
  fn each_of_the_three_says_what_it_is_now_beside_it() {
    let Ok(rows) = language();
    let asides: Vec<&str> = rows.iter().take(3).map(|row| row.aside.as_str()).collect();

    assert_eq!(asides, ["English (United Kingdom)", "Latin, Thai", "Dutch"]);
  }

  #[test]
  fn the_languages_are_the_way_back_a_heading_and_then_every_language() -> Result<(), Failure> {
    let Ok(spoken) = sample_languages();
    let Ok(nowhere) = nowhere();
    let Ok(rows) = language_picker_rows(&spoken, None, nowhere, opening);
    let Ok(tab) = the_language();
    let back = at(&rows, 0)?;
    let rows_after = after(&rows, 2)?;
    let Ok(languages) = says(rows_after);

    assert!(
      back.says.ends_with(&tab),
      "{:?} is not the way back",
      back.says
    );
    let second = at(&rows, 1)?;
    assert_eq!(second.heading(), Ok(Heading::Yes));
    assert_eq!(languages, ["en", "nl", "th"]);

    Ok(())
  }

  #[test]
  fn every_language_carries_the_row_it_was_opened_from_so_b_lands_back_on_it() {
    let Ok((seen, opening)) = recorder();
    let Ok(spoken) = sample_languages();
    let Ok(nowhere) = nowhere();
    let Ok(rows) = language_picker_rows(&spoken, None, nowhere, opening);
    let Ok(seen_2) = opened(&seen);
    let Ok(()) = opened_from(&rows, &seen_2);
  }

  #[test]
  fn every_part_of_the_world_carries_the_row_it_was_opened_from() {
    let Ok((seen, opening)) = recorder();
    let Ok(zones) = hours::zones("Europe/Amsterdam\nAsia/Bangkok\nUTC");
    let Ok(regions) = hours::regions(&zones);
    let Ok(nowhere) = nowhere();
    let Ok(rows) = region_rows(&regions, None, nowhere, opening);
    let Ok(seen_2) = opened(&seen);
    let Ok(()) = opened_from(&rows, &seen_2);
  }

  #[test]
  fn the_language_the_machine_is_in_is_the_one_marked() {
    let Ok(spoken) = sample_languages();
    let Ok(standing) = crate::languages::current_locale(&spoken, Some("nl_NL.UTF-8"));
    let Ok(nowhere) = nowhere();
    let Ok(rows) = language_picker_rows(&spoken, standing.as_ref(), nowhere, opening);

    assert_eq!(marked(&rows), Ok(vec!["nl"]));
  }

  #[test]
  fn the_places_a_language_is_spoken_are_a_list_under_it() -> Result<(), Failure> {
    let Ok(spoken) = sample_languages();
    let Ok(names) = Names::none();
    let english = spoken
      .iter()
      .find(|language| language.language == "en")
      .ok_or("English")?;
    let Ok(standing) = crate::languages::current_locale(&spoken, Some("en_GB.UTF-8"));
    let Ok(nowhere) = nowhere();
    let Ok(rows) = place_rows(english, &names, &[], standing.as_ref(), nowhere);
    let rows_after = after(&rows, 2)?;
    let Ok(places) = says(rows_after);

    assert_eq!(places, ["GB", "US"]);
    assert_eq!(marked(&rows), Ok(vec!["GB"]));

    Ok(())
  }

  #[test]
  fn the_parts_of_the_world_open_onto_the_places_in_them() -> Result<(), Failure> {
    let Ok(zones) = hours::zones("Europe/Amsterdam\nEurope/London\nAsia/Bangkok");
    let Ok(regions) = hours::regions(&zones);
    let Ok(nowhere) = nowhere();
    let Ok(rows) = region_rows(&regions, Some("Europe/Amsterdam"), nowhere, opening);
    let rows_after = after(&rows, 2)?;
    let Ok(parts) = says(rows_after);

    assert_eq!(parts, ["Asia", "Europe"]);
    assert_eq!(marked(&rows), Ok(vec!["Europe"]));

    Ok(())
  }

  #[test]
  fn a_part_of_the_world_is_its_places_with_the_one_it_is_in_marked() -> Result<(), Failure> {
    let Ok(zones) = hours::zones("Europe/Amsterdam\nEurope/London\nAsia/Bangkok");
    let Ok(places) = hours::places(&zones, "Europe");
    let Ok(nowhere) = nowhere();
    let Ok(rows) = zone_rows("Europe", &places, Some("Europe/London"), nowhere);
    let rows_after = after(&rows, 2)?;
    let Ok(cities) = says(rows_after);

    assert_eq!(cities, ["Amsterdam", "London"]);
    assert_eq!(marked(&rows), Ok(vec!["London"]));

    Ok(())
  }

  #[test]
  fn the_clock_is_the_hour_written_both_ways_with_one_of_them_marked() -> Result<(), Failure> {
    let Ok(nowhere) = nowhere();
    let Ok(rows) = clock_rows(Clock::Twelve, nowhere);
    let rows_after = after(&rows, 2)?;
    let Ok(ways) = says(rows_after);

    assert_eq!(ways, ["14:30", "2:30 pm"]);
    assert_eq!(marked(&rows), Ok(vec!["2:30 pm"]));

    Ok(())
  }

  #[test]
  fn the_machines_name_is_a_row_that_asks_rather_than_one_that_opens() {
    let Ok(row) = called_row("legion");
    let Ok(asks) = text(&Word::Name);

    assert_eq!(row.says, asks);
    assert_eq!(row.aside, "legion");
    assert_eq!(row.acts(), Ok(Action::Yes));
  }

  #[test]
  fn every_tab_is_named_once() {
    let Ok(tabs) = tabs();
    let named: BTreeSet<&String> = tabs.iter().collect();

    assert_eq!(named.len(), tabs.len());
  }
}
