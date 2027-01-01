use super::*;
use crate::surface;

#[test]
fn a_row_of_cells_draws_every_cell_and_lights_the_one_that_is_now() -> Result<(), Failure> {
  let Ok(before) = crate::page::Cell::new("8", crate::page::Active::No);
  let Ok(today) = crate::page::Cell::new("9", crate::page::Active::Yes);
  let Ok(row) = Row::celled(vec![before, today]);
  let Ok(page) = Page::new("Calendar", Rows::Fixed(vec![row]));
  let (_, _, wearing, panelled) = rendered_page(page)?;
  let eight = drawn_text(&panelled, "8")?;
  let nine = drawn_text(&panelled, "9")?;

  assert!(
    eight.at.x < nine.at.x,
    "the cells stand in the order they were given"
  );
  assert_eq!(nine.ink, wearing.night, "today is not lit");
  assert_eq!(eight.ink, wearing.text);

  Ok(())
}

pub(super) fn transport(taken: &mpsc::SyncSender<u32>) -> Result<Row, Never> {
  let presses: Vec<crate::page::ButtonPress> = [
    crate::icons::Icon::Previous,
    crate::icons::Icon::Play,
    crate::icons::Icon::Next,
  ]
  .into_iter()
  .zip(0u32..)
  .map(|(icon, at)| {
    let report = taken.clone();
    let Ok(press) = crate::page::ButtonPress::new(icon, crate::page::Active::No, move |_| {
      let _test_reads_the_chosen_button = report.try_send(at);
    });

    press
  })
  .collect();

  Row::pressing(presses, 1)
}

#[test]
fn a_primary_key_keeps_its_accent_and_marks_keyboard_focus() -> Result<(), Failure> {
  let wearing = sample_palette()?;
  let Ok(key) = crate::page::ButtonPress::labelled("=", crate::page::Active::No, |_| {});
  let Ok(primary) = key.styled(crate::page::ButtonStyle::Filled);
  let frame = console_core_shapes::Panel {
    at: surface::Point { x: 0, y: 0 },
    size: Size {
      width: 48,
      height: 48,
    },
    round: Round(12),
    fill: wearing.night,
    edge: Edge::None,
  };
  let Ok((ready, ink)) = press_face(frame, &primary, surface::Highlight::No, &wearing);
  let Ok((focused, _)) = press_face(frame, &primary, surface::Highlight::Yes, &wearing);

  assert_eq!((ready.fill, ink), (wearing.pink, wearing.night));
  assert_eq!(focused.fill, ready.fill);
  assert_eq!(ready.edge, Edge::None);
  assert_eq!(
    focused.edge,
    Edge::Of {
      wide: surface::CARD_EDGE,
      color: wearing.night
    }
  );
  Ok(())
}

#[test]
fn a_strip_of_buttons_draws_each_one_where_a_finger_can_press_it() -> Result<(), Failure> {
  let (record, taken) = mpsc::sync_channel(8);
  let Ok(transport) = transport(&record);
  let rows = vec![transport];
  let Ok(page) = Page::new("Viewing", Rows::Fixed(rows.clone()));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let mut state = state_of(vec![page])?;

  let Ok(panelled) = drawn(&state, &card, &wearing);
  let presses: Vec<&HitRegion> = panelled
    .touching
    .iter()
    .reject(|touching| !matches!(touching.lands, Lands::ButtonPress { .. }))
    .collect();

  assert_eq!(
    presses.len(),
    3,
    "a transport with three buttons drew {} of them",
    presses.len()
  );
  assert!(
    presses
      .iter()
      .zip(presses.iter().skip(1))
      .all(|(one, next)| one.panel.at.x < next.panel.at.x),
    "the buttons stand in order"
  );

  let Ok(play) = crate::icons::Icon::Play.glyph();
  let drew_play = panelled.shapes.iter().any(|shape| match shape {
    surface::Shape::Text(text) => text.said == play,
    surface::Shape::Panel(_)
    | surface::Shape::Picture(_)
    | surface::Shape::Cropped(_)
    | surface::Shape::Line(_)
    | surface::Shape::Clip(_) => false,
  });

  assert!(drew_play, "nothing on the glass says where play is");

  let next = presses.get(2).ok_or("no third button")?;
  let Ok(half_width) = fitted::<u32, i32>(::core::primitive::u32::wrapping_div(
    next.panel.size.width,
    2,
  ));
  let Ok(half_height) = fitted::<u32, i32>(::core::primitive::u32::wrapping_div(
    next.panel.size.height,
    2,
  ));
  let at = surface::Point {
    x: next.panel.at.x.within_limits_add(half_width),
    y: next.panel.at.y.within_limits_add(half_height),
  };
  let Ok(target) = surface::hit_test(&panelled.touching, at);
  assert_eq!(target, Some(next.lands));
  let Ok(gone) = surface::tapped(&mut state, target, at, &card);

  assert_eq!(gone, ActionOutcome::Stay);
  assert_eq!(
    taken.try_recv(),
    Ok(2),
    "a tap on next pressed something else"
  );
  let Ok(gone_2) = pressed(&mut state, &rows, Keysym::Return);
  assert_eq!(gone_2, ActionOutcome::Stay);
  assert_eq!(taken.try_recv(), Ok(2));

  Ok(())
}

#[test]
fn a_strip_of_buttons_stands_on_the_card_with_no_row_behind_it() -> Result<(), Failure> {
  let (record, _taken) = mpsc::sync_channel(8);
  let Ok(transport) = transport(&record);
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![transport]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let mut state = state_of(vec![page])?;

  state.at = Some(0);

  let Ok(panelled) = drawn(&state, &card, &wearing);
  let Ok(button_wide) = fitted::<i32, u32>(surface::PRESS_WIDE);
  let behind: Vec<&console_core_shapes::Panel> = panelled
    .shapes
    .iter()
    .flat_map(|shape| match shape {
      surface::Shape::Panel(panel) => Some(panel),
      surface::Shape::Text(_)
      | surface::Shape::Picture(_)
      | surface::Shape::Cropped(_)
      | surface::Shape::Line(_)
      | surface::Shape::Clip(_) => None,
    })
    .reject(|panel| ![&wearing.ground, &wearing.pink].contains(&&panel.fill))
    .reject(|panel| !(panel.size.width > button_wide))
    .collect();

  assert!(
    behind.is_empty(),
    "the buttons sit on a row: {:?}",
    behind
      .iter()
      .map(|panel| panel.size.width)
      .collect::<Vec<_>>()
  );

  Ok(())
}

fn keypad_page() -> Result<Page, Never> {
  let Ok(number) = Row::headline(
    Picture::None,
    crate::page::Headline {
      title: "12 +".to_string(),
      big: "34".to_string(),
      alignment: crate::page::Alignment::Trailing,
      ..crate::page::Headline::default()
    },
  );
  let mut rows = vec![number];

  for _ in 0..5 {
    let presses: Vec<crate::page::ButtonPress> = ["7", "8", "9", "+"]
      .into_iter()
      .map(|says| {
        let Ok(press) = crate::page::ButtonPress::labelled(says, crate::page::Active::No, |_| ());

        press
      })
      .collect();
    let Ok(row) = Row::pressing(presses, 0);

    rows.push(row);
  }

  Page::new("Calculator", Rows::Fixed(rows))
}

#[test]
fn a_row_of_written_keys_fills_the_card_from_edge_to_edge() -> Result<(), Failure> {
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let Ok(keypad) = keypad_page();
  let state = state_of(vec![keypad])?;
  let Ok(panelled) = drawn(&state, &card, &wearing);
  let keys: Vec<&console_core_shapes::Panel> = panelled
    .touching
    .iter()
    .reject(|region| {
      !matches!(
        region.lands,
        surface::Lands::ButtonPress { row: 1, which: _ }
      )
    })
    .map(|region| &region.panel)
    .collect();
  let Ok(left) = surface::inside_left(&card);
  let Ok(right) = surface::inside_right(&card);
  let (first, last) = keys
    .first()
    .zip(keys.last())
    .ok_or("the keypad drew no keys")?;
  let Ok(last_wide) = fitted::<u32, i32>(last.size.width);
  let reaches = last.at.x.within_limits_add(last_wide);

  assert_eq!(keys.len(), 4);
  assert!(
    first.at.x.within_limits_subtract(left).abs() <= 4,
    "the first key stands at {}, off the edge at {left}",
    first.at.x
  );
  assert!(
    right.within_limits_subtract(reaches).abs() <= 4,
    "the last key ends at {reaches}, short of the edge at {right}"
  );

  Ok(())
}

#[test]
fn a_trailing_headline_draws_its_number_at_the_right_and_under_the_title_strip()
-> Result<(), Failure> {
  let Ok(keypad) = keypad_page();
  let (_, card, _, panelled) = rendered_page(keypad)?;
  let number = drawn_text(&panelled, "34")?;
  let key = panelled
    .touching
    .iter()
    .find(|region| {
      matches!(
        region.lands,
        surface::Lands::ButtonPress { row: 1, which: 0 }
      )
    })
    .ok_or("the keypad drew no keys")?;
  let Ok(right) = surface::inside_right(&card);
  let Ok(number_wide) = fitted::<u32, i32>(number.width);
  let big = number.font.height;
  let Ok(big_tall) = fitted::<u32, i32>(big);

  assert!(
    number.at.x > right.within_limits_divide(2),
    "the number stands at {} rather than at the right",
    number.at.x
  );
  assert!(
    number.at.x.within_limits_add(number_wide) <= right.within_limits_add(4),
    "the number runs past the edge"
  );
  assert!(
    number.at.y.within_limits_add(big_tall) <= key.panel.at.y,
    "the number runs into the keys"
  );
  assert!(
    number.at.y >= card.y.within_limits_add(surface::strip::EDGE),
    "the number rises out of the card"
  );
  assert!(
    big > BIG,
    "the number is drawn at {big}, no larger than a headline with a title beside it"
  );

  Ok(())
}

#[test]
fn left_and_right_walk_a_strip_of_buttons_and_a_press_takes_the_one_stood_on()
-> Result<(), Failure> {
  let (record, taken) = mpsc::sync_channel(8);
  let Ok(transport) = transport(&record);
  let rows = vec![transport];
  let Ok(page) = Page::new("Viewing", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  state.at = Some(0);

  let Ok(_gone) = pressed(&mut state, &rows, Keysym::Return);

  assert_eq!(
    taken.try_recv(),
    Ok(1),
    "A before moving is the button the program stood on"
  );

  let Ok(_gone) = pressed(&mut state, &rows, Keysym::Left);
  let Ok(_gone) = pressed(&mut state, &rows, Keysym::Left);
  let Ok(_gone) = pressed(&mut state, &rows, Keysym::Return);

  assert_eq!(
    taken.try_recv(),
    Ok(0),
    "left twice from play is previous, and no further"
  );

  let Ok(_gone) = pressed(&mut state, &rows, Keysym::Right);
  let Ok(_gone) = pressed(&mut state, &rows, Keysym::Right);
  let Ok(_gone) = pressed(&mut state, &rows, Keysym::Return);

  assert_eq!(taken.try_recv(), Ok(2));

  Ok(())
}

#[test]
fn a_finger_on_a_card_that_has_gone_quiet_wakes_it_rather_than_pressing_what_is_under_it()
-> Result<(), Failure> {
  let Ok(row) = Row::text("a.png", Aside(""));
  let Ok(asleep) = Page::new("Viewing", Rows::Fixed(vec![row.clone()]))
    .and_then(|page| page.stirring(|| crate::page::WakeOutcome::Woke));
  let Ok(awake) = Page::new("Viewing", Rows::Fixed(vec![row]))
    .and_then(|page| page.stirring(|| crate::page::WakeOutcome::AlreadyAwake));
  let nothing = surface::Panelled {
    shapes: Vec::new(),
    touching: Vec::new(),
    moving: None,
    scrollbar: None,
  };
  let asleep_2 = state_of(vec![asleep])?;
  let awake_state = state_of(vec![awake])?;

  let Ok(woke) = surface::finger_down(&asleep_2, &nothing, (10.0, 10.0));
  let Ok(held) = surface::finger_down(&awake_state, &nothing, (10.0, 10.0));

  assert!(
    matches!(woke, surface::Down::Woke),
    "a tap on a quiet card pressed what was under it and the controls never came back"
  );
  assert!(
    matches!(held, surface::Down::Touched(_)),
    "a tap on an awake card did not press"
  );

  Ok(())
}

#[test]
fn a_press_put_in_the_corner_stands_at_the_far_end_and_the_rest_stay_in_the_middle()
-> Result<(), Failure> {
  let Ok(a) =
    crate::page::ButtonPress::new(crate::icons::Icon::ZoomOut, crate::page::Active::No, |_| {});
  let Ok(b) =
    crate::page::ButtonPress::new(crate::icons::Icon::ZoomIn, crate::page::Active::No, |_| {});
  let Ok(whole) = crate::page::ButtonPress::new(
    crate::icons::Icon::FullScreen,
    crate::page::Active::No,
    |_| {},
  );
  let Ok(whole_2) = whole.cornered();
  let across = crate::page::Across {
    presses: vec![a, b, whole_2],
    at: 0,
  };
  let measured = MeasuredRow {
    says: surface::NO_ROOM,
    aside: surface::NO_ROOM,
    less: surface::NO_ROOM,
    more: surface::NO_ROOM,
    cells: Vec::new(),
    presses: Vec::new(),
  };
  let strip = surface::buttons::ButtonStrip {
    band: surface::Band { top: 0, height: 60 },
    span: Span { from: 0, to: 1000 },
    standing: surface::Standing {
      at: 0,
      highlight: surface::Highlight::No,
      beside: Beside::No,
      press: 0,
      opened: Opened::No,
      zoom: crate::zoom::Zoom::default(),
      selected: surface::Selected::No,
      stacked: None,
    },
    lit: Lit::No,
  };
  let wearing = sample_palette()?;
  let Ok((_, touching)) = surface::buttons::press_shapes(&across, &measured, strip, &wearing);
  let far = |which: u32| {
    touching
      .iter()
      .find(|region| region.lands == surface::Lands::ButtonPress { row: 0, which })
      .map(|region| {
        let Ok(bounds) = region.panel.bounds();
        bounds.x1
      })
  };

  assert_eq!(
    far(2),
    Some(1000),
    "the corner press is not at the end of the row"
  );
  assert!(
    far(1).is_some_and(|end| end < 600),
    "the presses in the middle made room for the one in the corner"
  );
  assert!(
    far(0).is_some_and(|end| end > 400),
    "the presses in the middle were pushed to the start"
  );

  Ok(())
}
