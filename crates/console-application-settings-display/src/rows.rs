use crate::learned::Following;
use crate::size::{EVERY, Size};
use crate::turning::{self, Turn};
use console_application_settings_controls::level::Muted;
use console_application_settings_controls::rows::{
  OFF, ON, Offered, one_of_with, picking_among, turned_by,
};
use console_application_settings_controls::words::Word;
use console_core_controls::Switch;

use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_home_screen::shape::Shape;
use console_night_light_client::NightShift;
use console_panel_user_interface::page::{Aside, Level, Row, YET};

pub fn following(following: Following) -> Result<Row, Never> {
  following_with::<console_application_settings_controls::Linux>(following)
}

pub fn following_with<P: crate::DisplaySettings>(following: Following) -> Result<Row, Never> {
  let Ok(follow_the_room) = LocalLocale::run(text(&Word::AutoBrightness));

  let state = match following {
    Following::Yes => Switch::On,
    Following::No => Switch::Off,
  };

  let Ok(following_2) = P::auto_brightness();

  turned_by(&follow_the_room, state, following_2)
}

pub fn warmth(warm: NightShift) -> Result<Row, Never> {
  warmth_with::<console_application_settings_controls::Linux>(warm)
}

pub fn warmth_with<P: crate::DisplaySettings>(warm: NightShift) -> Result<Row, Never> {
  let Ok(night_colors) = LocalLocale::run(text(&Word::NightShift));

  let chosen = match warm {
    NightShift::Off => 0,
    NightShift::Scheduled => 1,
    NightShift::On => 2,
  };
  let Ok(scheduled) = LocalLocale::run(text(&Word::Scheduled));
  let offered = [
    (OFF, NightShift::Off),
    (&scheduled, NightShift::Scheduled),
    (ON, NightShift::On),
  ]
  .into_iter()
  .map(|(said, word)| {
    let Ok(runs) = P::night_shift(word);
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

pub fn home_rows(shape: Shape, across: Level, down: Level) -> Result<Vec<Row>, Never> {
  let Ok(the_home_screen) = LocalLocale::run(text(&Word::HomeScreen));
  let Ok(naming) = Row::naming(&the_home_screen, Aside(""));
  let Ok(applications_across) = LocalLocale::run(text(&Word::Columns));
  let Ok(columns) = Row::text(&applications_across, Aside(&shape.columns.to_string()));
  let Ok(columns_2) = columns.with_level(across);
  let Ok(applications_down) = LocalLocale::run(text(&Word::Rows));
  let Ok(down_row) = Row::text(&applications_down, Aside(&shape.rows.to_string()));
  let Ok(down_row_2) = down_row.with_level(down);

  Ok(vec![naming, columns_2, down_row_2])
}

pub struct ScreenControls<'a> {
  pub brightness: Option<crate::Shown>,
  pub dim: Level,
  pub room: Option<Following>,
  pub warm: NightShift,
  pub scale: Option<ScreenScale<'a>>,
  pub home: Vec<Row>,
}

pub fn screen_rows(
  brightness: Option<crate::Shown>,
  dim: Level,
  room: Option<Following>,
  warm: NightShift,
  scale: Option<ScreenScale<'_>>,
  home: Vec<Row>,
) -> Result<Vec<Row>, Never> {
  screen_rows_with::<console_application_settings_controls::Linux>(ScreenControls {
    brightness,
    dim,
    room,
    warm,
    scale,
    home,
  })
}

pub fn screen_rows_with<P: crate::DisplaySettings>(
  controls: ScreenControls<'_>,
) -> Result<Vec<Row>, Never> {
  let ScreenControls {
    brightness,
    dim,
    room,
    warm,
    scale,
    home,
  } = controls;
  let Ok(level) = screen_rows_with_level(&brightness);
  let Ok(screen_brightness) = LocalLocale::run(text(&Word::Brightness));
  let Ok(bright) = Row::text(&screen_brightness, Aside(&level));
  let Ok(bright_2) = bright.with_level(dim);

  let Ok(bright_3) = match brightness {
    Some(shown) => bright_2.sliding(shown.standing),
    None => Ok(bright_2),
  };
  let Ok(warmth) = warmth_with::<P>(warm);
  let mut rows = vec![bright_3];

  match room {
    Some(room_2) => {
      let Ok(row) = following_with::<P>(room_2);

      rows.push(row);
    }
    None => {}
  }

  rows.push(warmth);

  match scale {
    Some(scale_2) => {
      let Ok(controls_2) = screen_scale_rows::<P>(scale_2);
      rows.extend(controls_2);
    }
    ::core::option::Option::None => {}
  }

  rows.extend(home);

  Ok(rows)
}

fn screen_rows_with_level(
  brightness: &Option<crate::contract::Shown>,
) -> Result<std::string::String, Never> {
  Ok(match brightness {
    Some(shown) => {
      let Ok(said) = console_application_settings_controls::level::said(shown.points, Muted::No);

      said
    }
    None => YET.to_string(),
  })
}

pub struct ScreenScale<'a> {
  pub connector: Option<&'a str>,
  pub zoom: Option<Size>,
  pub turn: Option<Turn>,
}

fn screen_scale_rows<P: crate::DisplaySettings>(
  scale: ScreenScale<'_>,
) -> Result<Vec<Row>, Never> {
  let Ok(zoom) = LocalLocale::run(text(&Word::DisplayZoom));
  let task = crate::display::rows::display_task;
  let Ok(mut rows) = one_of_with(
    &zoom,
    (&EVERY, scale.zoom),
    |size| {
      let Ok(word) = word_of_size(size);
      let Ok(said) = LocalLocale::run(text(&word));
      let Ok(runs) = P::zoom(scale.connector, size);

      Ok(Offered { said, runs })
    },
    task,
  );

  let Ok(which_way_up) = LocalLocale::run(text(&Word::Rotation));
  let Ok(ways) = one_of_with(
    &which_way_up,
    (&turning::EVERY, scale.turn),
    |turn| {
      let Ok(word) = word_of_turn(turn);
      let Ok(said) = LocalLocale::run(text(&word));
      let Ok(runs) = P::rotate(scale.connector, turn);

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
