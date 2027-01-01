use super::*;
use crate::surface;

#[test]
fn what_a_film_says_is_drawn_over_the_foot_of_its_picture_and_goes_when_it_stops()
-> Result<(), Failure> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let film = PathBuf::from("/nowhere/said-over.mkv");
  let Ok(playing) = Row::picture(Picture::Playing(Some(film.clone())));
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![playing]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![page])?;
  let frame = Pixels {
    width: 4,
    height: 3,
    stride: 16,
    bytes: vec![9; 48],
  };
  let Ok(_first_look) = drawn(&state, &card, &wearing);
  let Ok(()) = crate::frames::insert(&film, frame.clone(), vec![String::from("Where are we?")]);
  let Ok(panelled) = drawn(&state, &card, &wearing);

  check_caption(&panelled)?;

  let Ok(()) = crate::frames::insert(&film, frame, Vec::new());
  let Ok(panelled_2) = drawn(&state, &card, &wearing);
  let Ok(remaining) = visible_words(&panelled_2.shapes);
  let still_said = remaining.contains(&"Where are we?");

  assert!(
    !still_said,
    "the words stayed after the film stopped saying them"
  );

  Ok(())
}

#[test]
fn a_picture_being_looked_at_is_drawn_across_the_card_with_its_rows_still_under_it()
-> Result<(), Failure> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("panel-looked-at"),
  )?;
  let at = folder.join("panel-looked-at.png");
  crate::frames::a_red_picture(
    &at,
    console_core_geometry::Size {
      width: 400,
      height: 300,
    },
  )?;

  let Ok(looked) = Row::picture(Picture::Showing(Some(at.clone())));
  let Ok(name) = said_row("red.png");
  let Ok(place) = said_row("1 of 3");
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![looked, name, place]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![page])?;
  let Ok(initial) = drawn(&state, &card, &wearing);
  let moving = initial
    .moving
    .ok_or("the looked-at picture has no layout")?;
  let Ok(_ready) = crate::frames::current(&moving.of, moving.room);
  check_patience(&at, wearing, card, &state)
}

#[cfg(test)]
fn check_patience(at: &Path, wearing: Wearing, card: Card, state: &State) -> Result<(), Failure> {
  let Ok(patience) = console_operating_system_waiting::Schedule::of(Duration::from_secs(20));

  let Ok(looked_at) =
    console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until_some(patience, || {
      let Ok(panelled) = drawn(state, &card, &wearing);

      Ok(panelled.shapes.iter().find_map(|shape| match shape {
        Shape::Picture(picture) => {
          let Ok(size) = picture.pixel_size();
          Some(size)
        }
        Shape::Panel(_)
        | Shape::Text(_)
        | Shape::Cropped(_)
        | Shape::Line(_)
        | Shape::Clip(_) => None,
      }))
    }));
  LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_file(at))?;

  let drawn_picture = looked_at.ok_or("the picture being looked at was never drawn")?;
  let Ok(row_tall) = fitted::<i32, u32>(crate::fitting::ROW);

  assert!(
    drawn_picture.height > row_tall.within_limits_multiply(3),
    "a picture looked at is drawn the size of a row: {looked_at:?}"
  );
  assert!(
    drawn_picture
      .width
      .within_limits_multiply(3)
      .abs_diff(drawn_picture.height.within_limits_multiply(4))
      <= 4,
    "the picture is stretched: {looked_at:?}"
  );

  let Ok(panelled) = drawn(state, &card, &wearing);
  let Ok(rows) = landing_on_rows(&panelled);
  let Ok(card_bounds) = card.bounds();

  assert_eq!(
    rows.len(),
    3,
    "every row under the picture is still on the card"
  );

  for row in rows {
    let Ok(bounds) = row.panel.bounds();

    assert!(
      bounds.y1 <= card_bounds.y1,
      "a row fell off the card: {row:?}"
    );
  }

  Ok(())
}

#[test]
fn a_film_on_the_card_says_where_its_frames_go_and_a_frame_of_any_shape_fits_there()
-> Result<(), Failure> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let Ok(playing) = Row::picture(Picture::Playing(Some(PathBuf::from("/nowhere/a-film.mkv"))));
  let Ok(name) = said_row("a-film.mkv");
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![playing, name]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![page])?;

  let Ok(panelled) = drawn(&state, &card, &wearing);
  let moving = panelled
    .moving
    .ok_or("a film on the card says where its frames go")?;
  let Ok(row_tall) = fitted::<i32, u32>(crate::fitting::ROW);

  assert!(
    moving.room.height > row_tall.within_limits_multiply(3),
    "{moving:?}"
  );

  for (wide, tall) in [(1920, 1080), (1080, 1920), (16, 16)] {
    let pixels = console_core_shapes::Pixels {
      width: wide,
      height: tall,
      stride: 4,
      bytes: Vec::new(),
    };
    let Ok(picture) = place_picture(&moving, pixels);
    let Ok(room) = surface::Rectangle::from_pixels(moving.at, moving.room);
    let Ok(room_bounds) = room.bounds();
    let Ok(bounds) = picture.bounds();
    let Ok(size) = picture.pixel_size();

    assert!(bounds.x0 >= f64::from(room_bounds.x0), "{picture:?}");
    assert!(bounds.y0 >= f64::from(room_bounds.y0), "{picture:?}");
    assert!(
      bounds.x1 <= f64::from(room_bounds.x1),
      "{picture:?} spills out of {moving:?}"
    );
    assert!(
      bounds.y1 <= f64::from(room_bounds.y1),
      "{picture:?} spills out of {moving:?}"
    );
    assert!(
      u64::from(size.width)
        .within_limits_multiply(u64::from(tall))
        .abs_diff(u64::from(size.height).within_limits_multiply(u64::from(wide)))
        <= u64::from(wide.max(tall)),
      "{wide}x{tall} drawn {size:?}"
    );
  }

  Ok(())
}

#[test]
fn only_a_page_that_opens_on_a_picture_gives_its_first_row_the_room() {
  let Ok(looked) = Row::picture(Picture::Showing(None));
  let Ok(playing) = Row::picture(Picture::Playing(None));
  let Ok(a) = said_row("a");
  let Ok(b) = said_row("b");
  let room = crate::fitting::ROW.within_limits_multiply(10);
  let layout = &surface::RowLayout::Uniform;

  assert_eq!(
    stage(&[looked, a.clone(), b.clone()], room, layout),
    Ok(crate::fitting::ROW.within_limits_multiply(7))
  );
  assert_eq!(
    stage(&[playing], room, layout),
    Ok(crate::fitting::ROW.within_limits_multiply(9))
  );
  assert_eq!(stage(&[a, b], room, layout), Ok(0));
  assert_eq!(stage(&[], room, layout), Ok(0));
}

#[test]
fn a_choice_made_over_a_zoomed_picture_is_told_what_was_on_the_screen() -> Result<(), Failure> {
  let still = PathBuf::from("/nowhere/a.png");
  let room = console_core_geometry::Size {
    width: 1280,
    height: 800,
  };
  let mut state = state_of(Vec::new())?;
  let Ok(closer) = crate::zoom::Zoom::default().times(crate::zoom::STEP);

  let Ok(inks) = plain_inks();

  state.shown = Some(surface::Moving {
    of: still.clone(),
    at: console_core_geometry::Point { x: 0, y: 0 },
    room,
    inks,
  });
  state.zoom = Some((still.clone(), closer));

  let Ok(framed) = surface::effects::dispatch(
    &mut state.model,
    &state.rows,
    surface::effects::Source::Focused,
    |showing, _| showing.framed(),
  );

  assert_eq!(
    framed,
    Ok(Some(crate::zoom::Framed {
      of: still.clone(),
      zoom: closer,
      room
    })),
    "the viewer cannot crop to what it cannot see"
  );

  state.zoom = Some((PathBuf::from("/nowhere/b.png"), closer));
  let Ok(framed_3) = surface::effects::dispatch(
    &mut state.model,
    &state.rows,
    surface::effects::Source::Focused,
    |showing, _| showing.framed(),
  );

  assert_eq!(
    framed_3.map(|framed_4| framed_4.map(|framed_2| framed_2.zoom)),
    Ok(Some(crate::zoom::Zoom::default())),
    "another picture's zoom was handed on as this one's"
  );

  Ok(())
}

#[test]
fn the_zoom_buttons_and_the_full_screen_button_reach_the_picture_on_the_screen()
-> Result<(), Failure> {
  let Ok(row) = Row::picture(Picture::Showing(Some(PathBuf::from("/nowhere/a.png"))));
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row]));
  let mut state = state_of(vec![page])?;
  let Ok(()) = surface::effects::dispatch(
    &mut state.model,
    &state.rows,
    surface::effects::Source::Page,
    |showing, _| {
      showing.zoom_by(crate::zoom::STEP);
      showing.toggle_full_screen();
    },
  );
  let rows = state.rows.clone();
  let row_2 = rows.first().ok_or("the page lost its picture")?;
  let Ok(zoom) = zoom_on(&state, row_2);

  assert_eq!(
    zoom.by,
    crate::zoom::STEP,
    "the zoom button did not zoom the picture"
  );
  assert_eq!(
    state.opened,
    Opened::Expanded,
    "the full screen button did not open the picture out"
  );

  let Ok(()) = surface::effects::dispatch(
    &mut state.model,
    &state.rows,
    surface::effects::Source::Page,
    |showing, _| showing.toggle_full_screen(),
  );

  assert_eq!(
    state.opened,
    Opened::No,
    "pressed again, full screen did not give the card back"
  );

  Ok(())
}

#[test]
fn a_finger_drags_a_zoomed_picture_and_scrolls_a_whole_one() -> Result<(), Failure> {
  let still = PathBuf::from("/nowhere/a.png");
  let Ok(inks) = plain_inks();
  let moving = surface::Moving {
    of: still.clone(),
    at: surface::Point { x: 100, y: 100 },
    room: surface::Size {
      width: 800,
      height: 400,
    },
    inks,
  };
  let Ok(row) = Row::picture(Picture::Showing(Some(still.clone())));
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row]));
  let mut state = state_of(vec![page])?;
  let on_it = surface::Point { x: 500, y: 300 };
  let Ok(whole) = panning(&state, Some(&moving), on_it);

  assert_eq!(
    whole, None,
    "a whole picture was dragged rather than the page scrolled"
  );

  let Ok(closer) = crate::zoom::Zoom::default().times(crate::zoom::STEP);

  state.zoom = Some((still.clone(), closer));

  let Ok(zoomed) = panning(&state, Some(&moving), on_it);
  let Ok(beside) = panning(&state, Some(&moving), surface::Point { x: 50, y: 300 });

  assert_eq!(
    zoomed,
    Some((still, closer, moving.room)),
    "a zoomed picture does not follow the finger"
  );
  assert_eq!(beside, None, "a finger beside the picture dragged it");

  Ok(())
}
