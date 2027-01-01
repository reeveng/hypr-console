use super::*;
use crate::surface;

#[test]
fn every_visible_row_gets_a_touching_entry() -> Result<(), Failure> {
  let Ok(test) = page("test", &["alpha", "bravo", "charlie"]);
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![test])?;
  let Ok(panelled) = drawn(&state, &card, &wearing);
  let Ok(rows) = landing_on_rows(&panelled);

  assert_eq!(rows.len(), 3, "one touching per row");

  Ok(())
}

#[test]
fn a_row_scrolled_half_out_of_view_is_drawn_and_cut_at_the_edge() -> Result<(), Failure> {
  let says: Vec<String> = (0..30).map(|n| format!("row {n}")).collect();
  let said: Vec<&str> = says.iter().map(String::as_str).collect();
  let Ok(test) = page("test", &said);
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let mut state = state_of(vec![test])?;

  state.scroll = crate::fitting::ROW.within_limits_divide(2);

  let Ok(panelled) = drawn(&state, &card, &wearing);
  let drawn: Vec<&str> = panelled
    .shapes
    .iter()
    .flat_map(|shape| match shape {
      Shape::Text(words) => Some(words.said.as_str()),
      Shape::Panel(_)
      | Shape::Picture(_)
      | Shape::Cropped(_)
      | Shape::Line(_)
      | Shape::Clip(_) => None,
    })
    .collect();

  assert!(
    drawn.contains(&"row 0"),
    "the first row is half in view and was not drawn: {drawn:?}"
  );

  let Ok((clips, first_top)) = prepare_clips(&panelled);
  let Ok(start) = rows_start(&card);

  assert_eq!(
    first_top,
    Some(start),
    "the rows are cut to the list: {clips:?}"
  );
  assert_eq!(
    clips.last(),
    Some(&&Clip::Lifted),
    "the clip is lifted before whatever stands over the rows"
  );

  let Ok(rows) = landing_on_rows(&panelled);
  let Ok(card_bounds) = card.bounds();

  for row in &rows {
    let Ok(bounds) = row.panel.bounds();
    let top = bounds.y0;
    let bottom = bounds.y1;

    assert!(
      bottom <= card_bounds.y1,
      "row extends past card at {bottom}"
    );
    assert!(
      top >= start,
      "a row cut by the edge answers a finger: {top}..{bottom}"
    );
  }

  let Ok(rows_drawn) = fitted::<_, u32>(
    drawn
      .iter()
      .reject(|said_2| !said_2.starts_with("row "))
      .count(),
  );
  let Ok(rows_touched) = fitted::<_, u32>(rows.len());

  assert_eq!(
    rows_drawn,
    rows_touched.within_limits_add(2),
    "the rows cut at the top and at the bottom are both drawn: {drawn:?}"
  );

  Ok(())
}

#[cfg(test)]
fn prepare_clips(panelled: &Panelled) -> Result<(Vec<&Clip>, Option<i32>), Never> {
  let clips: Vec<&Clip> = panelled
    .shapes
    .iter()
    .flat_map(|shape| match shape {
      Shape::Clip(clip) => Some(clip),
      Shape::Panel(_)
      | Shape::Text(_)
      | Shape::Picture(_)
      | Shape::Cropped(_)
      | Shape::Line(_) => None,
    })
    .collect();

  let first_top = clips.first().and_then(|clip| match clip {
    Clip::To { at, .. } => Some(at.y),
    Clip::Lifted => None,
  });
  Ok((clips, first_top))
}

#[test]
fn rows_are_placed_at_expected_positions() -> Result<(), Failure> {
  let Ok(test) = page("test", &["one", "two", "three"]);
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let rows_start = card
    .y
    .within_limits_add(crate::fitting::STRIP)
    .within_limits_add(10);
  let row_tall = crate::fitting::ROW;
  let state = state_of(vec![test])?;
  let Ok(panelled) = drawn(&state, &card, &wearing);
  let Ok(rows) = landing_on_rows(&panelled);

  for (index, touching) in rows.iter().enumerate() {
    let Ok(step) = console_core_number_conversion::fitted::<_, i32>(index);
    let expected_y = rows_start.within_limits_add(step.within_limits_multiply(row_tall));

    assert_eq!(
      touching.panel.at.y, expected_y,
      "row {index} should be at y={expected_y}"
    );
  }

  Ok(())
}

#[test]
fn highlight_selects_the_right_row() -> Result<(), Failure> {
  let Ok(first) = Row::naming("Storage", Aside(""));
  let Ok(choose) = Handler::and_stay(|_| {});
  let Ok(second) = Row::new("Browse files", Aside(""), choose);
  let Ok(third) = Row::text("Available space", Aside("8 GB"));
  let Ok(test) = Page::new("test", Rows::Fixed(vec![first, second, third]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let mut state = state_of(vec![test])?;

  state.at = Some(1);

  let Ok(panelled) = drawn(&state, &card, &wearing);
  let Ok(highlights) = highlighted_rows(&panelled, &card, &wearing);

  assert_eq!(
    highlights.len(),
    1,
    "exactly one row is standing under the highlight"
  );

  let under_the_second_row = highlights
    .first()
    .ok_or("the highlight was counted and then could not be found")?;
  let Ok(start) = rows_start(&card);

  assert_eq!(
    *under_the_second_row,
    start
      .within_limits_add(crate::fitting::ROW)
      .within_limits_add(surface::BETWEEN_ROWS.within_limits_divide(2)),
    "the highlight is behind the row the pad is standing on"
  );

  state.at = Some(2);
  let Ok(passive) = drawn(&state, &card, &wearing);
  let Ok(no_highlights) = highlighted_rows(&passive, &card, &wearing);
  assert!(no_highlights.is_empty());

  Ok(())
}

#[test]
fn no_highlight_when_at_is_none() -> Result<(), Failure> {
  let Ok(test) = page("test", &["x", "y"]);
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![test])?;
  let Ok(panelled) = drawn(&state, &card, &wearing);
  let Ok(highlights) = highlighted_rows(&panelled, &card, &wearing);

  assert_eq!(
    highlights.len(),
    0,
    "nothing is standing under a highlight until something is standing on a row"
  );

  Ok(())
}

#[test]
fn a_long_window_title_wraps_above_the_next_row() -> Result<(), Failure> {
  let title = "Workspace 2 — A window with a long document title that needs several lines \
    to show its name, location, and the rest of its text on the handheld screen";
  let Ok(row) = Row::stacked(Picture::None, "Writer", Aside(title));
  let Ok(handler) = Handler::and_stay(|_| {});
  let Ok(row_2) = row.choosing(handler);
  let Ok(opening) = row_2.opening();
  let Ok(next) = said_row("Next window");
  let Ok(page) = Page::new("Task Manager", Rows::Fixed(vec![opening, next]));
  let mut state = state_of(vec![page])?;
  let card = Card {
    x: 0,
    y: 0,
    width: 360,
    height: 520,
  };
  let Ok(marks) = surface::measure_marks();
  let Ok(()) = state.measure_rows(&card, marks);
  let wearing = sample_palette()?;
  let Ok(panelled) = drawn(&state, &card, &wearing);
  check_panelled(title, &state, &panelled)
}

#[cfg(test)]
fn check_panelled(title: &str, state: &State, panelled: &Panelled) -> Result<(), Failure> {
  let text = |said: &str| {
    panelled.shapes.iter().find_map(|shape| match shape {
      surface::Shape::Text(text) => (text.said == said).then_some(text),
      surface::Shape::Panel(_)
      | surface::Shape::Picture(_)
      | surface::Shape::Cropped(_)
      | surface::Shape::Line(_)
      | surface::Shape::Clip(_) => None,
    })
  };
  let name = text("Writer").ok_or("missing application name")?;
  let detail = text(title).ok_or("missing complete window title")?;
  let next_text = text("Next window").ok_or("missing next window")?;
  let Ok(lines) = console_draw_painting::wrapped(
    surface::Run {
      said: &detail.said,
      weight: detail.weight,
      width: detail.width,
    },
    &detail.font,
  );
  let Ok(size) = console_draw_painting::measure_text(
    surface::Run {
      said: &detail.said,
      weight: detail.weight,
      width: detail.width,
    },
    &detail.font,
  );
  let Ok(height) = fitted::<u32, i32>(size.height);
  let Ok(layout) = state.layout();
  let Ok((second, _)) = layout.row(1);

  assert!(lines.len() > 2);
  assert_eq!(name.at.x, detail.at.x);
  assert!(name.at.y < detail.at.y);
  assert!(detail.at.y.within_limits_add(height) < next_text.at.y);
  assert!(second.top > crate::fitting::ROW);
  assert_eq!(
    scrolled(
      Some(1),
      Viewport {
        room: second.height,
        y: 0
      },
      layout
    ),
    Ok(second.top)
  );
  Ok(())
}

#[test]
fn an_app_is_the_whole_screen_and_a_panel_is_a_card_on_it() {
  let Ok(app) = surface::card_on(&SCREEN, Opened::No, surface::Framing::Window);
  let Ok(panel) = surface::card_on(&SCREEN, Opened::No, surface::Framing::Card);

  assert_eq!(
    app,
    Card {
      x: 0,
      y: 0,
      width: 1024,
      height: 640
    },
    "an app left a margin round itself, which is a panel"
  );
  assert!(
    matches!((panel.width, panel.height), (..1024, ..640)),
    "a panel took the whole screen, which is an app"
  );
}

#[test]
fn opened_out_is_the_whole_screen_and_the_picture_runs_to_its_edges() -> Result<(), Failure> {
  let Ok(whole) = surface::card_on(&SCREEN, Opened::Expanded, surface::Framing::Card);
  let Ok(card) = surface::card_on(&SCREEN, Opened::No, surface::Framing::Card);

  assert_eq!(
    whole,
    Card {
      x: 0,
      y: 0,
      width: 1024,
      height: 640
    },
    "opened out left a margin round the card"
  );
  assert!(
    matches!((card.width, card.height), (..1024, ..640)),
    "a card that is not opened out is still a card"
  );

  let Ok(row) = Row::picture(Picture::Playing(Some(PathBuf::from("/nowhere/a-film.mkv"))));
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row]));
  let wearing = sample_palette()?;
  let mut state = state_of(vec![page])?;

  state.opened = Opened::Expanded;
  state.at = Some(0);

  let Ok(panelled) = drawn(&state, &whole, &wearing);
  let moving = panelled.moving.ok_or("the film has nowhere to be drawn")?;

  assert_eq!(
    moving.at,
    surface::Point { x: 0, y: 0 },
    "the picture does not start at the corner of the screen"
  );
  assert_eq!(
    moving.room.width, 1024,
    "the picture is not given the width of the screen"
  );

  let lit = panelled.shapes.iter().any(|shape| match shape {
    surface::Shape::Panel(panel) => panel.fill == wearing.pink,
    surface::Shape::Text(_)
    | surface::Shape::Picture(_)
    | surface::Shape::Cropped(_)
    | surface::Shape::Line(_)
    | surface::Shape::Clip(_) => false,
  });

  assert!(!lit, "something pink stands round a picture opened out");

  Ok(())
}

#[test]
fn a_row_that_has_a_square_at_its_front_starts_its_words_after_it() {
  let Ok(room) = beside_the_words(&crate::page::Picture::Space);
  let Ok(none) = beside_the_words(&crate::page::Picture::None);
  let Ok(at) = beside_the_words(&crate::page::Picture::At(PathBuf::from("/x.png")));

  assert!(
    room > crate::strip::PICTURE,
    "the square and the gap after it"
  );
  assert_eq!(
    at, room,
    "a picture takes the room a blank square holds open"
  );
  assert_eq!(
    none, 0,
    "and a row with nothing at its front gives none of it away"
  );
}

#[test]
fn a_row_whose_picture_is_not_made_yet_asks_for_it_rather_than_drawing_it() {
  let at = crate::page::Picture::At(PathBuf::from("/usr/share/x.png"));
  let Ok(wanted) = wanted_of(&at);
  let Ok(sleeve) = wanted_of(&crate::page::Picture::Sleeve(None));
  let Ok(named) = wanted_of(&crate::page::Picture::Named(crate::icons::Icon::Folder));

  assert_eq!(wanted.and_then(Path::to_str), Some("/usr/share/x.png"));
  assert_eq!(
    sleeve, None,
    "a sleeve nobody found is nothing to ask the maker for"
  );
  assert_eq!(
    named, None,
    "and an icon is a name the store is not keyed by"
  );
}

#[test]
fn a_row_with_a_level_draws_its_two_marks_where_a_thumb_can_find_them() -> Result<(), Failure> {
  let Ok(label) = Row::text("Volume", Aside("40%"));
  let Ok(row) = label.adjusting(|_step| {});
  let Ok(page) = Page::new("Sound", Rows::Fixed(vec![row]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![page])?;

  let Ok(panelled) = drawn(&state, &card, &wearing);

  let marks: Vec<Lands> = panelled
    .touching
    .iter()
    .map(|touching| touching.lands)
    .reject(|lands| !matches!(lands, Lands::Nudge { row: _, step: _ }))
    .collect();

  assert_eq!(
    marks,
    vec![
      Lands::Nudge { row: 0, step: 1 },
      Lands::Nudge { row: 0, step: -1 }
    ],
    "both ends of the level can be pressed"
  );

  let said: Vec<String> = panelled
    .shapes
    .iter()
    .flat_map(|shape| match shape {
      console_core_shapes::Shape::Text(text) => Some(text.said.clone()),
      console_core_shapes::Shape::Panel(_)
      | console_core_shapes::Shape::Picture(_)
      | console_core_shapes::Shape::Cropped(_)
      | console_core_shapes::Shape::Line(_)
      | console_core_shapes::Shape::Clip(_) => None,
    })
    .collect();

  assert!(
    said.contains(&crate::marks::LESS.to_string()),
    "the end that takes away: {said:?}"
  );
  assert!(
    said.contains(&crate::marks::MORE.to_string()),
    "the end that adds: {said:?}"
  );
  assert!(
    said.contains(&"40%".to_string()),
    "and what it is now: {said:?}"
  );

  Ok(())
}
