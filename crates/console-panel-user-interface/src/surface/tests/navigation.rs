use super::*;
use crate::surface;

#[test]
fn the_dpad_lands_on_a_row_that_does_something_and_steps_over_the_heading_over_it()
-> Result<(), Failure> {
  let Ok(heading) = Row::placeholder("Sound");
  let Ok(volume) = Handler::run(&["console-volume"]);
  let Ok(balance) = Handler::run(&["console-balance"]);
  let Ok(first) = Row::new("Volume", Aside(""), volume);
  let Ok(second) = Row::new("Balance", Aside(""), balance);
  let rows = vec![heading, first, second];
  let Ok(page) = Page::new("Settings", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(down) = apply_meaning(&mut state, Meaning::Step(1), &rows);

  assert_eq!(down, Outcome::Redrawn);
  assert_eq!(state.at, Some(1), "the first press skips the heading");

  let Ok(_again) = apply_meaning(&mut state, Meaning::Step(1), &rows);

  assert_eq!(state.at, Some(2));

  let Ok(_at_the_end) = apply_meaning(&mut state, Meaning::Step(1), &rows);

  assert_eq!(
    state.at,
    Some(2),
    "the list does not wrap past its last row"
  );

  Ok(())
}

#[test]
fn a_step_is_heard_only_when_it_lands_somewhere_else() -> Result<(), Failure> {
  let Ok(volume) = Handler::run(&["console-volume"]);
  let Ok(balance) = Handler::run(&["console-balance"]);
  let Ok(first) = Row::new("Volume", Aside(""), volume);
  let Ok(second) = Row::new("Balance", Aside(""), balance);
  let rows = vec![first, second];
  let Ok(page) = Page::new("Settings", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let before = state.at;
  let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);

  assert_eq!(stepped_onto(Meaning::Step(1), before, &state), Ok(Some(0)));

  let before_2 = state.at;
  let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);

  assert_eq!(
    stepped_onto(Meaning::Step(1), before_2, &state),
    Ok(Some(1))
  );

  let before_3 = state.at;
  let Ok(_at_the_end) = apply_meaning(&mut state, Meaning::Step(1), &rows);

  assert_eq!(
    stepped_onto(Meaning::Step(1), before_3, &state),
    Ok(None),
    "the end of the list is silent"
  );
  assert_eq!(
    stepped_onto(Meaning::Tab(1), Some(0), &state),
    Ok(None),
    "a tab is not a step"
  );

  Ok(())
}

#[test]
fn a_is_the_row_doing_what_it_says_it_does() -> Result<(), Failure> {
  let (report, pressed) = mpsc::sync_channel(1);
  let Ok(does) = Handler::and_stay(move |_showing| {
    let _test_collects_the_press = report.try_send(());
  });
  let Ok(row) = Row::new("Rename", Aside(""), does);
  let rows = vec![row];
  let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);
  let Ok(chose) = apply_meaning(&mut state, Meaning::Choose, &rows);

  assert_eq!(chose, Outcome::Activate(0, Selection::Chose));

  let Ok(gone) = carried_out(&mut state, &rows, chose);

  assert_eq!(
    gone,
    ActionOutcome::Stay,
    "a row that stays leaves the panel up"
  );
  assert_eq!(
    pressed.try_recv(),
    Ok(()),
    "the row was chosen and nothing ran"
  );

  Ok(())
}

#[test]
fn primary_secondary_and_button_actions_can_close_the_panel() -> Result<(), Failure> {
  let Ok(closes) = Handler::call(|_| ActionOutcome::Close);
  let Ok(row) = Row::new("Close", Aside(""), closes);
  let Ok(offering) = row.offering(|_| ActionOutcome::Close);
  let Ok(press) = crate::page::ButtonPress::labelled("Close", crate::page::Active::No, |_| {});
  let Ok(close_button) =
    crate::page::retained(|_: &dyn crate::page::Showing| ActionOutcome::Close);
  let Ok(button) = Row::pressing(
    vec![crate::page::ButtonPress {
      does: close_button,
      ..press
    }],
    0,
  );
  let rows = vec![offering, button];
  let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  for picked in [
    Outcome::Activate(0, Selection::Chose),
    Outcome::Activate(0, Selection::Else),
    Outcome::Activate(1, Selection::Chose),
  ] {
    let Ok(outcome) = carried_out(&mut state, &rows, picked);

    assert_eq!(outcome, ActionOutcome::Close);
  }

  Ok(())
}

#[test]
fn an_application_handoff_runs_after_the_panel_is_dismissed() -> Result<(), Failure> {
  let (observed, events) = mpsc::sync_channel(2);
  let launched = observed.clone();
  let Ok(handler) = Handler::after_close(move || {
    assert_eq!(launched.try_send("launch"), Ok(()));
    Ok(())
  });
  let Ok(row) = Row::new("Open", Aside(""), handler);
  let rows = vec![row];
  let Ok(page) = Page::new("Menu", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;
  state.at = Some(0);

  let Ok(outcome) = pressed(&mut state, &rows, Keysym::Return);
  assert_eq!(outcome, ActionOutcome::Close);
  assert_eq!(events.try_recv(), Err(mpsc::TryRecvError::Empty));

  let mut dependency = ();
  let Ok(work) = state.model.dismiss(&mut dependency, |_| {
    assert_eq!(observed.try_send("hidden"), Ok(()));
    Ok(())
  });
  let Ok(()) = { work.ok_or("the panel dropped the launch request")? }.run();

  assert_eq!(events.try_recv(), Ok("hidden"));
  assert_eq!(events.try_recv(), Ok("launch"));
  let Ok(repeated) = state.model.dismiss(&mut dependency, |_| Ok(()));
  assert!(repeated.is_none());

  Ok(())
}

#[test]
fn entering_a_page_and_backing_out_of_it_apply_their_callbacks() -> Result<(), Failure> {
  let Ok(page) = page("Settings", &["First", "Second"]);
  let (record, callbacks) = mpsc::sync_channel(3);
  let arriving = record.clone();
  let Ok(page_2) = page.on_arriving(move |_| {
    let _sent = arriving.try_send("Arrived");
  });
  let Ok(page_3) = page_2.on_back(move |showing| {
    let _sent = record.try_send("Back");
    showing.replace(1);
    ActionOutcome::Stay
  });
  let mut state = state_of(vec![page_3])?;
  let Ok(outcome) = surface::entered(&mut state.model);
  assert_eq!(outcome, ActionOutcome::Stay);
  assert_eq!(callbacks.try_recv(), Ok("Arrived"));

  let rows = state.rows.clone();
  let Ok(outcome_2) = pressed(&mut state, &rows, Keysym::Escape);
  assert_eq!(outcome_2, ActionOutcome::Stay);
  assert_eq!(callbacks.try_recv(), Ok("Back"));
  assert_eq!(state.at, Some(1));

  let Ok(card) = card();
  let back = landing(&state, &card, Lands::Back)?;
  let Ok(outcome_3) = surface::tapped(&mut state, Some(back.lands), back.panel.at, &card);
  assert_eq!(outcome_3, ActionOutcome::Stay);
  assert_eq!(callbacks.try_recv(), Ok("Back"));
  Ok(())
}

#[test]
fn tapping_back_dismisses_the_prompt_without_running_the_pages_back_action() -> Result<(), Failure>
{
  let Ok(page) = page("Settings", &["First"]);
  let Ok(page_2) = page.on_back(|_| ActionOutcome::Close);
  let mut state = state_of(vec![page_2])?;
  let Ok(answer) = empty_answer();
  let Ok(()) = surface::effects::dispatch(
    &mut state.model,
    &[],
    surface::effects::Source::Page,
    |showing, _| showing.ask("Password", answer),
  );
  let Ok(card) = card();
  let back = landing(&state, &card, Lands::Back)?;

  let Ok(outcome) = surface::tapped(&mut state, Some(back.lands), back.panel.at, &card);
  assert_eq!(outcome, ActionOutcome::Stay);
  assert!(state.asking.is_none());
  Ok(())
}

#[test]
fn b_over_a_picture_puts_the_picture_away_and_not_the_panel() -> Result<(), Failure> {
  let Ok(one) = page("One", &["a"]);
  let mut state = state_of(vec![one])?;

  state.opened = Opened::Expanded;

  let Ok(back) = apply_meaning(&mut state, Meaning::Close, &[]);

  assert_eq!(back, Outcome::Redrawn);
  assert_eq!(state.opened, Opened::No);

  let Ok(away) = apply_meaning(&mut state, Meaning::Close, &[]);

  assert_eq!(away, Outcome::Closing, "the second press is the panel's");

  Ok(())
}

#[test]
fn b_puts_the_panel_away_and_the_shoulders_turn_the_page() -> Result<(), Failure> {
  let Ok(one) = page("One", &["a"]);
  let Ok(two) = page("Two", &["b"]);
  let mut state = state_of(vec![one, two])?;

  let Ok(along) = apply_meaning(&mut state, Meaning::Tab(1), &[]);

  assert_eq!(along, Outcome::Redrawn);
  assert_eq!(state.here, 1);

  let Ok(away) = apply_meaning(&mut state, Meaning::Close, &[]);

  assert_eq!(away, Outcome::Closing);

  Ok(())
}

#[test]
fn a_highlight_under_the_card_brings_the_list_up_to_it() {
  let room = crate::fitting::ROW.within_limits_multiply(4);
  let layout = &surface::RowLayout::Uniform;

  let top = Viewport { room, y: 0 };

  assert_eq!(scrolled(None, top, layout), Ok(0));
  assert_eq!(
    scrolled(Some(2), top, layout),
    Ok(0),
    "a row already in the room does not move it"
  );
  assert_eq!(
    scrolled(Some(5), top, layout),
    Ok(crate::fitting::ROW.within_limits_multiply(2)),
    "the sixth row of four is two rows down"
  );
  assert_eq!(
    scrolled(
      Some(1),
      Viewport {
        room,
        y: crate::fitting::ROW.within_limits_multiply(3)
      },
      layout,
    ),
    Ok(crate::fitting::ROW),
    "stepping back up brings the row to the top"
  );
}

#[test]
fn a_search_edits_and_notifies_with_control_backspace() -> Result<(), Failure> {
  let (sent, heard) = mpsc::sync_channel(1);
  let Ok(page) = Page::new("Menu", Rows::Fixed(Vec::new()));
  let Ok(searchable) = page.searching("Search", move |_, query| {
    assert!(matches!(sent.try_send(query.to_owned()), Ok(())));
  });
  let mut state = state_of(vec![searchable])?;
  let Ok(typed) = TextField::holding("one two");
  state.model.typed = typed;
  let Ok(press) =
    surface::KeyPress::with_modifiers(Keysym::BackSpace, surface::KeyPress::CONTROL);
  let Ok(driving) = driving(&state);
  let Ok(meaning) = crate::keys::meaning(press.key, driving);

  let Ok(outcome) = pressed_here(&mut state.model, &[], press, meaning, driving);
  let query = heard.try_recv()?;

  assert_eq!(outcome, ActionOutcome::Stay);
  assert_eq!(state.model.typed.text(), Ok("one "));
  assert_eq!(query, "one ");

  Ok(())
}

fn search_key_press(
  code: console_input_event_devices::KeyCode,
  symbol: Keysym,
  kind: KeyPressKind,
) -> Result<console_draw_surface::PhysicalKeyPress, Never> {
  Ok(console_draw_surface::PhysicalKeyPress {
    code: u32::from(code.0),
    depressed_modifiers: 0,
    translated: surface::KeyPress {
      key: symbol,
      kind,
      modifiers: 0,
    },
  })
}

#[test]
fn typing_during_loading_then_choosing_by_key_click_or_touch() -> Result<(), Failure> {
  use console_draw_surface::fingers::{Fingers, Touch};
  use console_draw_surface::{KeyPressKind::Initial, PointerEvent};
  use console_input_event_devices::KeyCode;

  let (typed, queries) = mpsc::sync_channel(1);
  let Ok(loading) = Row::placeholder("Loading apps…");
  let Ok(page) = Page::new("Menu", Rows::Fixed(vec![loading]));
  let Ok(menu) = page.searching("Search", move |_, query| {
    assert_eq!(typed.try_send(query.to_owned()), Ok(()));
  });
  let (mut state, card, wearing, preview) = rendered_page(menu)?;
  let Ok(mut reported) = focused_report();
  let mut input = surface::input::PanelInput {
    state: &mut state,
    step_sound: &mut |_| Ok(()),
    view: &preview,
    card: &card,
    room: card.height,
    finger: &mut None,
    reported: &mut reported,
    dirty: &mut surface::Dirty::No,
    stale: &mut surface::Stale::No,
  };
  let Ok(letter) = search_key_press(KeyCode::KEY_J, Keysym::j, Initial);
  assert_eq!(input.key(letter), Ok(ActionOutcome::Stay));
  let query = queries.try_recv()?;
  assert_eq!(query, "j");
  assert_eq!(*input.stale, surface::Stale::Yes);

  let (selected, actions) = mpsc::sync_channel(3);
  let Ok(first) = Handler::and_stay(|_| {});
  let Ok(second) = Handler::and_stay(move |_| {
    assert_eq!(selected.try_send("journal"), Ok(()));
  });
  let Ok(one) = Row::new("Jukebox", Aside(""), first);
  let Ok(two) = Row::new("Journal", Aside(""), second);
  let Ok(()) = surface::apply_rows(input.state, vec![one, two]);
  let Ok(view) = drawn(input.state, &card, &wearing);
  input.view = &view;
  let Ok(down) = search_key_press(KeyCode::KEY_DOWN, Keysym::Down, Initial);
  let Ok(enter) = search_key_press(KeyCode::KEY_ENTER, Keysym::Return, Initial);
  assert_eq!(input.key(down), Ok(ActionOutcome::Stay));
  assert_eq!(input.key(enter), Ok(ActionOutcome::Stay));
  assert_eq!(actions.try_recv(), Ok("journal"));

  let Ok(targets) = landing_on_rows(&view);
  let target = targets.get(1).ok_or("missing Journal row")?;
  assert_eq!(target.lands, Lands::Row(1));
  let at = (f64::from(target.panel.at.x), f64::from(target.panel.at.y));
  assert_eq!(
    input.pointer(PointerEvent::Down { at }),
    Ok(ActionOutcome::Stay)
  );
  assert_eq!(input.pointer(PointerEvent::Up), Ok(ActionOutcome::Stay));
  assert_eq!(actions.try_recv(), Ok("journal"));

  let mut fingers = Fingers::default();

  for touch in [Touch::Down { id: 1, at }, Touch::Up { id: 1 }] {
    let Ok(event) = fingers.handle_touch(touch);
    let tap = event.ok_or("missing tap")?;
    assert_eq!(input.pointer(tap), Ok(ActionOutcome::Stay));
  }

  assert_eq!(actions.try_recv(), Ok("journal"));
  Ok(())
}

#[test]
fn direct_input_precedes_counts_and_navigation_restores_focused_enter() -> Result<(), Failure> {
  use crate::page::KeyOutcome;
  use console_draw_surface::KeyPressKind::Initial;
  use console_input_event_devices::KeyCode;

  let (record, chosen) = mpsc::sync_channel(2);
  let Ok(buttons) = transport(&record);
  let (typed, received) = mpsc::sync_channel(4);
  let Ok(page) = Page::new("Keys", Rows::Fixed(vec![buttons]));
  let Ok(keypad) = page.on_key(move |key| match key {
    Keysym::_3 | Keysym::plus | Keysym::Return => {
      assert_eq!(typed.try_send(key), Ok(()));
      Ok(KeyOutcome::Handled)
    }
    _ => Ok(KeyOutcome::Ignored),
  });
  let mut state = state_of(vec![keypad])?;
  state.at = Some(0);
  let Ok(card) = card();
  let wearing = sample_palette()?;
  let Ok(view) = drawn(&state, &card, &wearing);
  let Ok(mut reported) = focused_report();
  let mut input = surface::input::PanelInput {
    state: &mut state,
    step_sound: &mut |_| Ok(()),
    view: &view,
    card: &card,
    room: card.height,
    finger: &mut None,
    reported: &mut reported,
    dirty: &mut surface::Dirty::No,
    stale: &mut surface::Stale::No,
  };
  let Ok(enter) = search_key_press(KeyCode::KEY_ENTER, Keysym::Return, Initial);
  let Ok(three) = search_key_press(KeyCode::KEY_3, Keysym::_3, Initial);
  let mut shortcut = three;
  shortcut.translated.modifiers = surface::KeyPress::CONTROL;
  shortcut.depressed_modifiers = surface::KeyPress::CONTROL;
  let Ok(mut plus) = search_key_press(KeyCode::KEY_EQUAL, Keysym::plus, Initial);
  plus.translated.modifiers = 1;
  plus.depressed_modifiers = 1;
  let Ok(right) = search_key_press(KeyCode::KEY_RIGHT, Keysym::Right, Initial);

  assert_eq!(input.key(enter), Ok(ActionOutcome::Stay));
  assert_eq!(chosen.try_recv(), Ok(1));
  *input.stale = surface::Stale::No;
  assert_eq!(input.key(three), Ok(ActionOutcome::Stay));
  assert_eq!(*input.stale, surface::Stale::Yes);
  assert_eq!(received.try_recv(), Ok(Keysym::_3));
  assert_eq!(input.key(plus), Ok(ActionOutcome::Stay));
  assert_eq!(received.try_recv(), Ok(Keysym::plus));
  assert_eq!(input.key(shortcut), Ok(ActionOutcome::Stay));
  assert_eq!(input.key(enter), Ok(ActionOutcome::Stay));
  assert_eq!(received.try_recv(), Ok(Keysym::Return));
  assert_eq!(input.key(right), Ok(ActionOutcome::Stay));
  assert_eq!(input.key(enter), Ok(ActionOutcome::Stay));
  assert_eq!(chosen.try_recv(), Ok(2));

  Ok(())
}

#[test]
fn escape_leaves_search_and_keeps_the_app_open() -> Result<(), Failure> {
  use console_draw_surface::KeyPressKind::{Initial, Repeated};
  use console_input_event_devices::KeyCode;

  let Ok(stay) = Handler::and_stay(|_| {});
  let Ok(first) = Row::new("First", Aside(""), stay.clone());
  let Ok(second) = Row::new("Second", Aside(""), stay);
  let Ok(page) = Page::new("Menu", Rows::Fixed(vec![first, second]));
  let Ok(page_2) = page.searching("Search", |_, _| {});
  let mut state = state_of(vec![page_2])?;
  state.framing = surface::Framing::Window;
  state.at = Some(0);
  let Ok(query) = TextField::holding("second");
  state.typed = query;
  let Ok(card) = card();
  let wearing = sample_palette()?;
  let Ok(view) = drawn(&state, &card, &wearing);
  let Ok(mut reported) = focused_report();
  let (record, heard) = mpsc::sync_channel(1);
  let mut input = surface::input::PanelInput {
    state: &mut state,
    step_sound: &mut move |row| {
      assert_eq!(record.try_send(row), Ok(()));
      Ok(())
    },
    view: &view,
    card: &card,
    room: card.height,
    finger: &mut None,
    reported: &mut reported,
    dirty: &mut surface::Dirty::No,
    stale: &mut surface::Stale::No,
  };
  let Ok(escape) = search_key_press(KeyCode::KEY_ESC, Keysym::Escape, Initial);
  let Ok(repeated) = search_key_press(KeyCode::KEY_ESC, Keysym::Escape, Repeated);
  let Ok(down) = search_key_press(KeyCode::KEY_J, Keysym::j, Initial);

  assert!(matches!(
    surface::text_input_state(input.state, &card),
    Ok(Some(_))
  ));
  assert_eq!(input.key(escape), Ok(ActionOutcome::Stay));
  assert!(matches!(
    surface::text_input_state(input.state, &card),
    Ok(None)
  ));
  assert_eq!(input.key(repeated), Ok(ActionOutcome::Stay));
  assert_eq!(input.key(down), Ok(ActionOutcome::Stay));
  assert_eq!(input.state.at, Some(1));
  assert_eq!(input.state.typed.text(), Ok("second"));

  let search = view
    .touching
    .iter()
    .find(|region| region.lands == Lands::Search)
    .ok_or("missing search field")?;
  let Ok(outcome) = surface::tapped(input.state, Some(search.lands), search.panel.at, &card);
  assert_eq!(outcome, ActionOutcome::Stay);
  assert_eq!(driving(input.state), Ok(Driving::Search));
  assert_eq!(input.key(escape), Ok(ActionOutcome::Stay));
  assert_eq!(input.key(escape), Ok(ActionOutcome::Stay));
  assert_eq!(driving(input.state), Ok(Driving::Panel));
  assert_eq!(input.state.typed.text(), Ok("second"));
  let Ok(steps) = collected(&heard);
  assert_eq!(steps, [1]);
  Ok(())
}

#[test]
fn escape_can_dismiss_a_picker_but_cannot_close_a_window_through_back() -> Result<(), Failure> {
  let Ok(page) = page("Settings", &["First"]);
  let Ok(root) = page.on_back(|_| ActionOutcome::Close);
  let mut state = state_of(vec![root])?;
  state.framing = surface::Framing::Window;
  assert_eq!(
    pressed(&mut state, &[], Keysym::Escape),
    Ok(ActionOutcome::Stay)
  );
  assert_eq!(
    pressed(&mut state, &[], Keysym::BackSpace),
    Ok(ActionOutcome::Close)
  );

  state.framing = surface::Framing::Card;
  assert_eq!(
    pressed(&mut state, &[], Keysym::Escape),
    Ok(ActionOutcome::Close)
  );
  Ok(())
}

#[test]
fn tab_and_shift_tab_return_to_search_after_escape() -> Result<(), Failure> {
  use console_draw_surface::KeyPressKind::{Initial, Repeated};
  use surface::KeyPress;

  let Ok(page) = Page::new("Menu", Rows::Fixed(Vec::new()));
  let Ok(searchable) = page.searching("Search", |_, _| {});
  let mut state = state_of(vec![searchable])?;
  let Ok(query) = TextField::holding("second");
  state.typed = query;
  let presses = [
    (Keysym::Escape, 0, Initial, Driving::Panel),
    (Keysym::Tab, KeyPress::CONTROL, Initial, Driving::Panel),
    (Keysym::Tab, 0, Initial, Driving::Search),
    (Keysym::Tab, 0, Repeated, Driving::Search),
    (Keysym::Tab, 0, Initial, Driving::Panel),
    (Keysym::ISO_Left_Tab, 1, Initial, Driving::Search),
    (Keysym::s, 0, Initial, Driving::Search),
  ];

  for (key, modifiers, kind, focused) in presses {
    let press = KeyPress {
      key,
      modifiers,
      kind,
    };
    let Ok(before) = driving(&state);
    let Ok(meaning) = crate::keys::meaning(key, before);

    assert_eq!(
      pressed_here(&mut state.model, &[], press, meaning, before),
      Ok(ActionOutcome::Stay)
    );
    assert_eq!(driving(&state), Ok(focused), "after {press:?}");
  }

  assert_eq!(state.typed.text(), Ok("seconds"));
  Ok(())
}

#[test]
fn the_line_to_type_in_stands_over_the_rows_and_pushes_them_down() -> Result<(), Failure> {
  let Ok(aether) = said_row("Aether");
  let Ok(page) = Page::new("Menu", Rows::Fixed(vec![aether]));
  let Ok(page_2) = page.searching("Type to narrow the list", |_showing, _word| {});
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![page_2])?;

  let Ok(panelled) = drawn(&state, &card, &wearing);

  let Ok(rows) = landing_on_rows(&panelled);
  let first = rows.first().ok_or("a page with one row drew no row")?;
  let Ok(start) = rows_start(&card);

  assert_eq!(
    first.panel.at.y,
    start.within_limits_add(crate::fitting::ROW),
    "the rows begin a line below where they would without one to type in"
  );

  Ok(())
}
