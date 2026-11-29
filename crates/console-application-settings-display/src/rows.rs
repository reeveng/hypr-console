use crate::learned::Following;
use crate::size::{EVERY, Size};
use crate::turning::{self, Turn};
use console_application_settings_controls::level::{Muted, slider};
use console_application_settings_controls::rows::{
  OFF, ON, Offered, choices, one_of_with, picking_among, turned_by,
};
use console_application_settings_controls::words::Word;
use console_core_controls::Switch;
use console_core_internal_programs::InternalProgram;
use console_core_localization::text;
use console_core_never::Never;
use console_home_screen::shape::Shape;
use console_night_light::NightShift;
use console_panel_user_interface::page::{Aside, Level, Row, YET};
use console_program_contract::Command;

pub fn following(following: Following) -> Result<Row, Never> {
  let Ok(follow_the_room) = text(&Word::AutoBrightness);

  let state = match following {
    Following::Yes => Switch::On,
    Following::No => Switch::Off,
  };

  let Ok(following_2) = Command::internal(InternalProgram::Brightness, &["follow-or-not"]);

  turned_by(&follow_the_room, state, following_2)
}

pub fn warmth(warm: NightShift) -> Result<Row, Never> {
  let Ok(night_colors) = text(&Word::NightShift);

  let chosen = match warm {
    NightShift::Off => 0,
    NightShift::Scheduled => 1,
    NightShift::On => 2,
  };
  let Ok(scheduled) = text(&Word::Scheduled);
  let offered = [(OFF, "off"), (&scheduled, "scheduled"), (ON, "on")]
    .into_iter()
    .map(|(said, word)| {
      let Ok(runs) = Command::internal(InternalProgram::NightShift, &[word]);
      Offered {
        said: said.to_owned(),
        runs,
      }
    })
    .collect();

  picking_among(
    &night_colors,
    offered,
    chosen,
    crate::display::rows::display_task,
  )
}

pub fn home_rows(
  shape: Shape,
  across: Level,
  down: Level,
  sized: Level,
) -> Result<Vec<Row>, Never> {
  let Ok(the_home_screen) = text(&Word::HomeScreen);
  let Ok(naming) = Row::naming(&the_home_screen, Aside(""));
  let Ok(applications_across) = text(&Word::Columns);
  let Ok(columns) = Row::text(&applications_across, Aside(&shape.columns.to_string()));
  let Ok(columns_2) = columns.with_level(across);
  let Ok(applications_down) = text(&Word::Rows);
  let Ok(down_row) = Row::text(&applications_down, Aside(&shape.rows.to_string()));
  let Ok(down_row_2) = down_row.with_level(down);
  let Ok(how_big_they_are) = text(&Word::IconSize);
  let Ok(big) = icon_sizes(&how_big_they_are, shape.size, sized);

  Ok(vec![naming, columns_2, down_row_2, big])
}

fn icon_sizes(
  says: &str,
  now: console_home_screen::shape::Size,
  sized: Level,
) -> Result<Row, Never> {
  let every = console_home_screen::shape::EVERY;
  let said: Vec<String> = every
    .iter()
    .map(|size| {
      let Ok(word) = word_of_home_size(*size);
      let Ok(said) = text(&word);

      said
    })
    .collect();

  match every.iter().position(|size| *size == now) {
    Some(at) => {
      let Ok(chosen) = console_core_number_conversion::fitted::<_, u32>(at);
      let Ok(from) = console_core_number_conversion::fitted::<u32, i32>(chosen);
      let Ok(control) = choices(said, chosen, move |_showing, which| {
        let Ok(to) = console_core_number_conversion::fitted::<u32, i32>(which);

        sized(to.saturating_sub(from));
      });

      Row::picking(says, control)
    }
    None => {
      let Ok(word) = word_of_home_size(now);
      let Ok(words) = text(&word);
      let Ok(row) = Row::text(says, Aside(&words));

      row.with_level(sized)
    }
  }
}

fn word_of_home_size(size: console_home_screen::shape::Size) -> Result<Word, Never> {
  Ok(match size {
    console_home_screen::shape::Size::Tiny => Word::SizeSmallest,
    console_home_screen::shape::Size::Smaller => Word::SizeSmaller,
    console_home_screen::shape::Size::Normal => Word::SizeDefault,
    console_home_screen::shape::Size::Bigger => Word::SizeLarger,
    console_home_screen::shape::Size::Huge => Word::SizeLargest,
  })
}

pub fn screen_rows(
  brightness: Option<i32>,
  dim: Level,
  room: Option<Following>,
  warm: NightShift,
  scale: Option<ScreenScale<'_>>,
  home: Vec<Row>,
) -> Result<Vec<Row>, Never> {
  let level = match brightness {
    Some(level) => console_application_settings_controls::level::said(level, Muted::No)?,
    None => YET.to_string(),
  };
  let Ok(screen_brightness) = text(&Word::Brightness);
  let Ok(bright) = Row::text(&screen_brightness, Aside(&level));
  let Ok(bright_2) = bright.with_level(dim);

  let Ok(bright_3) = match brightness {
    Some(level_2) => {
      let Ok(standing_2) = slider(level_2);

      bright_2.sliding(standing_2)
    }
    None => Ok(bright_2),
  };
  let Ok(warmth) = warmth(warm);
  let mut rows = vec![bright_3];

  match room {
    Some(room_2) => {
      let Ok(row) = following(room_2);

      rows.push(row);
    }
    None => {}
  }

  rows.push(warmth);

  match scale {
    Some(scale_2) => {
      let Ok(controls) = screen_scale_rows(scale_2);
      rows.extend(controls);
    }
    ::core::option::Option::None => {}
  }

  rows.extend(home);

  Ok(rows)
}

pub struct ScreenScale<'a> {
  pub connector: Option<&'a str>,
  pub zoom: Option<Size>,
  pub turn: Option<Turn>,
}

fn screen_scale_rows(scale: ScreenScale<'_>) -> Result<Vec<Row>, Never> {
  let command = |written| match scale.connector {
    Some(output) => Command::internal(InternalProgram::Scale, &["--output", output, written]),
    None => Command::internal(InternalProgram::Scale, &[written]),
  };
  let Ok(zoom) = text(&Word::DisplayZoom);
  let task = crate::display::rows::display_task;
  let Ok(mut rows) = one_of_with(
    &zoom,
    (&EVERY, scale.zoom),
    |size| {
      let Ok(word) = word_of_size(size);
      let Ok(said) = text(&word);
      let Ok(written) = size.written();
      let Ok(runs) = command(written);

      Ok(Offered { said, runs })
    },
    task,
  );

  let Ok(which_way_up) = text(&Word::Rotation);
  let Ok(ways) = one_of_with(
    &which_way_up,
    (&turning::EVERY, scale.turn),
    |turn| {
      let Ok(word) = word_of_turn(turn);
      let Ok(said) = text(&word);
      let Ok(written) = turn.written();
      let Ok(runs) = command(written);

      Ok(Offered { said, runs })
    },
    task,
  );

  rows.extend(ways);

  Ok(rows)
}

fn word_of_turn(turn: Turn) -> Result<Word, Never> {
  Ok(match turn {
    Turn::Left => Word::RotatedLeft,
    Turn::Upright => Word::Standard,
    Turn::Right => Word::RotatedRight,
    Turn::Over => Word::UpsideDown,
  })
}

fn word_of_size(size: Size) -> Result<Word, Never> {
  Ok(match size {
    Size::Tiny => Word::SizeSmallest,
    Size::Smaller => Word::SizeSmaller,
    Size::Normal => Word::SizeDefault,
    Size::Bigger => Word::SizeLarger,
    Size::Huge => Word::SizeLargest,
  })
}
