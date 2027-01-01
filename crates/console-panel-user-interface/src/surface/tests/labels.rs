use super::*;
use crate::surface;

fn written_on(rows: Vec<Row>) -> Result<Vec<console_core_shapes::Text>, Failure> {
  let Ok(page) = Page::new("Now", Rows::Fixed(rows));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![page])?;
  let Ok(panelled) = drawn(&state, &card, &wearing);

  Ok(
    panelled
      .shapes
      .into_iter()
      .flat_map(|shape| match shape {
        console_core_shapes::Shape::Text(text) => Some(text),
        console_core_shapes::Shape::Panel(_)
        | console_core_shapes::Shape::Picture(_)
        | console_core_shapes::Shape::Cropped(_)
        | console_core_shapes::Shape::Line(_)
        | console_core_shapes::Shape::Clip(_) => None,
      })
      .collect(),
  )
}

#[test]
fn a_download_title_fits_beside_its_status_and_menu() -> Result<(), Failure> {
  let title = "Audio — Substantial - To This Union A Sun Was Born - Executive Producer: \
    Nujabes (Full Album) 2001";
  let Ok(job) = Row::text(title, Aside("Running (Pause)"));
  let Ok(with_menu) = job.offering(|_| ActionOutcome::Stay);
  let Ok(next) = Row::text("Next download", Aside(""));
  let drawn = written_on(vec![with_menu, next])?;
  let label = drawn
    .iter()
    .find(|text| text.said.starts_with("Audio —"))
    .ok_or("missing download title")?;
  let status = drawn
    .iter()
    .find(|text| text.said == "Running (Pause)")
    .ok_or("missing download status")?;
  let following = drawn
    .iter()
    .find(|text| text.said == "Next download")
    .ok_or("missing next download")?;
  let Ok(lines) = console_draw_painting::wrapped(
    surface::Run {
      said: &label.said,
      weight: label.weight,
      width: label.width,
    },
    &label.font,
  );
  let Ok(width) = fitted::<u32, i32>(label.width);

  assert_eq!(lines.len(), 1);
  assert!(label.said.ends_with(console_draw_painting::CUT));
  assert!(label.at.x.within_limits_add(width) < status.at.x);
  assert_eq!(
    following.at.y.within_limits_subtract(label.at.y),
    crate::fitting::ROW
  );
  Ok(())
}

#[test]
fn an_unbroken_name_keeps_a_prefix_when_the_ellipsis_is_wider_than_two_letters()
-> Result<(), Failure> {
  let Ok(face) = surface::font(surface::TextStyle::Body);
  let weight = surface::Weight::Plain;
  let name = "iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii.ogg";
  let Ok(natural) = label_size(name, weight, &face);
  let Ok(room) = label_size("iiiiiiiiiiii", weight, &face);
  let run = surface::Run {
    said: name,
    width: room.width,
    weight,
  };
  let Ok(label) = row_label(run, natural, &face);
  let (shown, size) = label.ok_or("missing filename")?;

  assert!(shown.starts_with('i'));
  assert!(shown.ends_with(console_draw_painting::CUT));
  assert!(size.width <= room.width);
  assert_eq!(size.height, room.height);

  let Ok(narrow) = row_label(surface::Run { width: 1, ..run }, natural, &face);
  assert!(narrow.is_none());
  Ok(())
}

#[test]
fn an_explicit_line_break_does_not_move_a_fixed_row_heading() -> Result<(), Failure> {
  let Ok(heading) = Row::naming("First heading\nExtra line", Aside(""));
  let Ok(next) = Row::naming("Next heading", Aside(""));
  let drawn = written_on(vec![heading, next])?;
  let first = drawn
    .iter()
    .find(|text| text.said.starts_with("First"))
    .ok_or("missing first heading")?;
  let following = drawn
    .iter()
    .find(|text| text.said == "Next heading")
    .ok_or("missing next heading")?;

  assert!(first.said.ends_with(console_draw_painting::CUT));
  assert!(!first.said.contains('\n'));
  assert_eq!(
    following.at.y.within_limits_subtract(first.at.y),
    crate::fitting::ROW
  );
  Ok(())
}

#[test]
fn long_artist_credits_stay_on_one_line_beside_the_song() -> Result<(), Failure> {
  let artists = "Jules Hiero, Antônio Neves, Ed Santana, Antônio Neves, Julian Wackers, \
    Eduardo Sanatana, Luiz Octávio, Jules Hiero, Antônio Neves, Ed Santana";
  let Ok(song) = Row::text("Aegean Breeze", Aside(artists));
  let Ok(with_menu) = song.offering(|_| ActionOutcome::Stay);
  let Ok(next) = Row::text("Affirmative Action", Aside("Nas, AZ, Cormega, Foxy Brown"));
  let drawn = written_on(vec![with_menu, next])?;
  let credit = drawn
    .iter()
    .find(|text| text.said.starts_with("Jules Hiero"))
    .ok_or("missing artist credit")?;
  let short = drawn
    .iter()
    .find(|text| text.said == "Nas, AZ, Cormega, Foxy Brown")
    .ok_or("the short artist credit was changed")?;
  let Ok(lines) = console_draw_painting::wrapped(
    surface::Run {
      said: &credit.said,
      weight: credit.weight,
      width: credit.width,
    },
    &credit.font,
  );

  assert_eq!(lines.len(), 1);
  assert!(credit.said.ends_with(console_draw_painting::CUT));
  assert_eq!(
    short.at.y.checked_sub(credit.at.y),
    Some(crate::fitting::ROW)
  );

  Ok(())
}

fn glyph_of(icon: crate::icons::Icon) -> Result<String, Never> {
  let Ok(glyph) = icon.glyph();

  Ok(glyph.to_string())
}

#[test]
fn an_icon_beside_a_row_is_drawn_rather_than_left_as_a_gap() -> Result<(), Failure> {
  let Ok(entry) = said_row("Tomorrow  Rain");
  let Ok(row) = entry.picturing(Picture::Named(crate::icons::Icon::Rain));
  let written = written_on(vec![row])?;
  let said: Vec<String> = written.into_iter().map(|text| text.said).collect();
  let Ok(rain) = glyph_of(crate::icons::Icon::Rain);

  assert!(said.contains(&rain), "the rain is not on the row: {said:?}");

  Ok(())
}

#[test]
fn a_cell_with_an_icon_draws_the_icon_before_its_words() -> Result<(), Failure> {
  let Ok(cell) = crate::page::Cell::new("Wind  10 km/h", crate::page::Active::No);
  let Ok(cell_2) = cell.with_icon(crate::icons::Icon::Wind);
  let Ok(row) = Row::celled(vec![cell_2]);
  let written = written_on(vec![row])?;
  let Ok(wind) = glyph_of(crate::icons::Icon::Wind);
  let glyph = written.iter().find(|text| text.said == wind);
  let words = written.iter().find(|text| text.said == "Wind  10 km/h");
  let (icon, title) = glyph
    .zip(words)
    .ok_or(format!("the icon or its words are missing: {written:?}"))?;

  assert!(icon.at.x < title.at.x, "the icon comes after its words");

  Ok(())
}

#[test]
fn a_headline_draws_the_temperature_large_with_its_sky_beside_an_icon() -> Result<(), Failure> {
  let headline = crate::page::Headline {
    title: "Brussels".to_string(),
    subtitle: "Thursday, updated 02:30".to_string(),
    icon: Some(crate::icons::Icon::CloudSun),
    says: "Partly Cloudy".to_string(),
    big: "17\u{b0}".to_string(),
    aside: "H:21\u{b0}  L:15\u{b0}".to_string(),
    alignment: crate::page::Alignment::Leading,
  };
  let Ok(row) = Row::headline(Picture::Showing(None), headline);
  let Ok(under) = said_row("under it");
  let written = written_on(vec![row, under])?;
  let said: Vec<&str> = written.iter().map(|text| text.said.as_str()).collect();
  let big = written.iter().find(|text| text.said == "17\u{b0}");
  let body = written.iter().find(|text| text.said == "under it");
  let Ok(sky) = glyph_of(crate::icons::Icon::CloudSun);

  for wanted in [
    "Brussels",
    "Thursday, updated 02:30",
    "Partly Cloudy",
    "H:21\u{b0}  L:15\u{b0}",
  ] {
    assert!(said.contains(&wanted), "{wanted} is missing: {said:?}");
  }

  assert!(
    said.contains(&sky.as_str()),
    "the sky has no icon: {said:?}"
  );

  let (temperature, below) = big.zip(body).ok_or(format!(
    "the temperature or the row under it is missing: {said:?}"
  ))?;

  assert!(
    temperature.font.height > below.font.height.within_limits_multiply(3),
    "the temperature is not large"
  );

  Ok(())
}
