use crate::learned::Following;
use crate::size::Size;
use crate::turning::Turn;
use console_application_settings_controls::level::Muted;
use console_application_settings_controls::rows::{
  OFF, ON, Offered, one_of_with, picking_among, turned_by,
};
use console_application_settings_controls::words::Word;
use console_core_controls::Switch;

use console_core_localization::{LocalLocale, text};
use console_core_never::Never;
use console_application_home_screen::shape::Shape;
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

mod night_light;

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

pub fn screen_rows(controls: ScreenControls<'_>) -> Result<Vec<Row>, Never> {
  screen_rows_with::<console_application_settings_controls::Linux>(controls)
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
  let Ok(mut rows) = brightness_rows::<P>(brightness, dim);
  let Ok(warmth) = warmth_with::<P>(warm);

  match room {
    Some(room_2) => {
      let Ok(row) = following_with::<P>(room_2);

      rows.push(row);
    }
    None => {}
  }

  rows.push(warmth);
  let Ok(()) = night_light::append::<P>(&mut rows, warm);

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

fn brightness_controls<P: crate::DisplaySettings>(
  limits: crate::screen::Limits,
) -> Result<Vec<Row>, Never> {
  use crate::screen::Control;
  use console_application_settings_controls::rows::adjustment;
  use console_core_arithmetic::{WithinLimitsDivide, WithinLimitsSubtract};
  use console_core_controls::Slider;
  use console_core_number_conversion::fitted;
  use console_core_schema::Schema;
  use std::num::NonZeroU32;

  let mut rows = Vec::new();

  for (control, title) in [
    (Control::Minimum, "Minimum brightness"),
    (Control::Maximum, "Maximum brightness"),
    (Control::Step, "Brightness step"),
  ] {
    let Ok(field) = control.preference();
    let Ok(range) = field.schema.describe();
    let Ok(value) = control.value(limits);
    let Ok(at) = fitted::<i32, u32>(value.within_limits_subtract(*range.start()));
    let Ok(span) = fitted::<i32, u32>(range.end().within_limits_subtract(*range.start()));
    let most = match NonZeroU32::new(span) {
      Some(count) => count,
      None => continue,
    };
    let Ok(slider) = Slider::new(at, most);
    let Ok(adjust) = adjustment(move |by| {
      let Ok(()) = P::adjust_limit(control, by);
    });
    let tenths = match value.checked_rem(10) {
      Some(remainder) => remainder,
      None => continue,
    };
    let percentage = format!("{}.{}%", value.within_limits_divide(10), tenths);
    let Ok(row) = Row::text(title, Aside(&percentage));
    let Ok(adjustable) = row.with_level(adjust);
    let Ok(sliding) = adjustable.sliding(slider);
    rows.push(sliding);
  }

  Ok(rows)
}

#[test]
fn brightness_sliders_show_tenths_of_the_panel_range() -> Result<(), &'static str> {
  use console_panel_user_interface::page::Control;
  let Ok(rows) = brightness_controls::<console_application_settings_controls::Linux>(
    crate::screen::Limits::default(),
  );
  assert_eq!(rows.len(), 3);

  let expected = [("4.9%", 0, 351), ("97.7%", 377, 377), ("9.2%", 82, 190)];

  for (row, (label, at, span)) in rows.iter().zip(expected) {
    let slider = match row.control {
      Some(Control::Slider(slider)) => slider,
      Some(Control::Switch(_)) | None => return Err("missing brightness slider"),
    };
    let Ok(most) = slider.most();
    assert_eq!(row.aside, label);
    assert_eq!(slider.at(), Ok(at));
    assert_eq!(most.get(), span);
    row.level.as_ref().ok_or("missing adjustment")?;
  }

  Ok(())
}

#[test]
fn manual_backlights_offer_limits_without_a_light_sensor() -> Result<(), Never> {
  use console_application_settings_controls::rows::adjustment;
  use console_core_controls::Slider;
  use std::num::NonZeroU32;

  let Ok(standing) = Slider::new(1, NonZeroU32::MIN);
  let shown = crate::Shown {
    points: 50,
    standing,
  };

  for (brightness, count) in [(Some(shown), 5), (None, 2)] {
    let Ok(dim) = adjustment(|_| {});
    let Ok(rows) = screen_rows(ScreenControls {
      brightness,
      dim,
      room: None,
      warm: NightShift::Off,
      scale: None,
      home: Vec::new(),
    });
    assert_eq!(rows.len(), count);
  }

  Ok(())
}

fn brightness_rows<P: crate::DisplaySettings>(
  brightness: Option<crate::Shown>,
  dim: Level,
) -> Result<Vec<Row>, Never> {
  let Ok(level) = screen_rows_with_level(&brightness);
  let Ok(title) = LocalLocale::run(text(&Word::Brightness));
  let Ok(row) = Row::text(&title, Aside(&level));
  let Ok(control) = row.with_level(dim);

  match brightness {
    Some(shown) => {
      let Ok(slider) = control.sliding(shown.standing);
      let Ok(limits) = P::brightness_limits();
      let Ok(fields) = brightness_controls::<P>(limits);
      let mut rows = vec![slider];
      rows.extend(fields);
      Ok(rows)
    }
    None => Ok(vec![control]),
  }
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
    (Size::VARIANTS, scale.zoom),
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
    (Turn::VARIANTS, scale.turn),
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
