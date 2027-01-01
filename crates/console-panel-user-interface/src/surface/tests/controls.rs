use super::tasks::{ended_quietly, task_fixture};
use super::*;
use crate::surface;

#[test]
fn a_bar_draws_how_far_along_it_is_and_a_tap_on_it_goes_there() -> Result<(), Failure> {
  let (seeked, landed) = mpsc::sync_channel(1);
  let Ok(nothing) = Handler::and_stay(|_| {});
  let Ok(row) = Row::new("0:25", Aside("1:40"), nothing);
  let Ok(row_2) = row.picturing(Picture::Bar(crate::page::Bar { at: 25, of: 100 }));
  let Ok(row_3) = row_2.seeking(move |_, fraction| {
    let _test_checks_the_seek_fraction = seeked.try_send(fraction);
  });
  let Ok(page) = Page::new("Viewing", Rows::Fixed(vec![row_3]));
  let (mut state, card, wearing, panelled) = rendered_page(page)?;
  let seek = panelled
    .touching
    .iter()
    .find(|touching| matches!(touching.lands, Lands::Seek { .. }))
    .ok_or("a bar that seeks has nowhere to tap")?;
  let (rail, quarter) = prepare_rail(wearing, &panelled)?;
  let Ok(marker) = knob_of(&panelled, wearing.text);
  let knob = marker.ok_or("the bar has no knob")?;
  let half_a_knob = prepare_half_a_knob(wearing, &panelled, knob)?;

  assert_eq!(
    knob.within_limits_add(half_a_knob),
    rail.at.x.within_limits_add(quarter),
    "the knob is not where the lit part ends"
  );

  let Ok(along) = console_core_number_conversion::fitted::<u32, i32>(
    rail
      .size
      .width
      .within_limits_multiply(3)
      .within_limits_divide(4),
  );
  let hit = surface::Point {
    x: rail.at.x.within_limits_add(along),
    y: seek.panel.at.y,
  };
  let Ok(_gone) = surface::tapped(&mut state, Some(seek.lands), hit, &card);
  check_landed(&landed)
}

#[cfg(test)]
fn prepare_rail(
  wearing: Wearing,
  panelled: &Panelled,
) -> Result<(console_core_shapes::Panel, i32), Failure> {
  let rail = panelled
    .shapes
    .iter()
    .find_map(|shape| match shape {
      surface::Shape::Panel(panel) => (panel.fill == wearing.soft).then_some(*panel),
      surface::Shape::Text(_)
      | surface::Shape::Picture(_)
      | surface::Shape::Cropped(_)
      | surface::Shape::Line(_)
      | surface::Shape::Clip(_) => None,
    })
    .ok_or("the bar has no rail")?;
  let fill = wearing.pink;
  let filled = panelled.shapes.iter().any(|shape| match shape {
    surface::Shape::Panel(panel) => {
      (&panel.fill, panel.at.x, panel.size.width)
        == (&fill, rail.at.x, rail.size.width.within_limits_divide(4))
    }
    surface::Shape::Text(_)
    | surface::Shape::Picture(_)
    | surface::Shape::Cropped(_)
    | surface::Shape::Line(_)
    | surface::Shape::Clip(_) => false,
  });

  assert!(
    filled,
    "a quarter of the way through is not a quarter of the bar lit"
  );

  let Ok(quarter) =
    console_core_number_conversion::fitted::<u32, i32>(rail.size.width.within_limits_divide(4));
  Ok((rail, quarter))
}

#[cfg(test)]
fn prepare_half_a_knob(wearing: Wearing, panelled: &Panelled, knob: i32) -> Result<i32, Failure> {
  let knob_wide = panelled
    .shapes
    .iter()
    .find_map(|shape| match shape {
      surface::Shape::Panel(panel) => match (panel.fill == wearing.text, panel.at.x == knob) {
        (true, true) => Some(panel.size.width),
        (true, false) | (false, _) => None,
      },
      surface::Shape::Text(_)
      | surface::Shape::Picture(_)
      | surface::Shape::Cropped(_)
      | surface::Shape::Line(_)
      | surface::Shape::Clip(_) => None,
    })
    .ok_or("the knob has no size")?;
  let Ok(half_a_knob) =
    console_core_number_conversion::fitted::<u32, i32>(knob_wide.within_limits_divide(2));
  Ok(half_a_knob)
}

#[cfg(test)]
fn check_landed(landed: &std::sync::mpsc::Receiver<f64>) -> Result<(), Failure> {
  let fraction = landed.try_recv()?;

  assert!((fraction - 0.75).abs() < 0.01, "{fraction:?}");

  Ok(())
}

pub(super) fn switched(
  says: &str,
  now: console_core_controls::Switch,
  turned: &mpsc::SyncSender<()>,
) -> Result<Row, Never> {
  let counting = turned.clone();
  let Ok(turning) = Handler::and_stay(move |_| {
    let _test_counts_switching = counting.try_send(());
  });
  let Ok(row) = Row::new(says, Aside(""), turning);

  row.switched(now)
}

pub(super) fn slid(at: u32, heard: &mpsc::SyncSender<i32>) -> Result<Row, Never> {
  let hearing = heard.clone();
  let Ok(nothing) = Handler::and_stay(|_| {});
  let Ok(row) = Row::new("Speakers", Aside("20%"), nothing);
  let Ok(row_2) = row.adjusting(move |step| {
    let _test_collects_level_steps = hearing.try_send(step);
  });
  let Ok(slider) =
    console_core_controls::Slider::new(at, std::num::NonZeroU32::MIN.within_limits_add(9));

  row_2.sliding(slider)
}

fn knob_of(panelled: &Panelled, ink: console_core_color::Oklch) -> Result<Option<i32>, Never> {
  Ok(panelled.shapes.iter().rev().find_map(|shape| match shape {
    Shape::Panel(panel) => (panel.fill == ink).then_some(panel.at.x),
    Shape::Text(_) | Shape::Picture(_) | Shape::Cropped(_) | Shape::Line(_) | Shape::Clip(_) => {
      None
    }
  }))
}

#[test]
fn a_switch_is_drawn_where_its_word_was_with_the_knob_on_the_side_it_is_set_to()
-> Result<(), Failure> {
  let (turns, _turned) = mpsc::sync_channel(8);
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let Ok(on) = switched("Wi-Fi", console_core_controls::Switch::On, &turns);
  let Ok(off) = switched("Wi-Fi", console_core_controls::Switch::Off, &turns);
  let page = Page::new("Settings", Rows::Fixed(vec![on]))?;
  let on_state = state_of(vec![page])?;
  let wifi_off = Page::new("Settings", Rows::Fixed(vec![off]))?;
  let off_state = state_of(vec![wifi_off])?;
  let Ok(drawn_on) = drawn(&on_state, &card, &wearing);
  let Ok(drawn_off) = drawn(&off_state, &card, &wearing);
  let Ok(on_knob) = knob_of(&drawn_on, wearing.text);
  let Ok(off_knob) = knob_of(&drawn_off, wearing.text);
  let Ok(words) = check_switch_labels(&drawn_on);

  assert!(
    on_knob
      .zip(off_knob)
      .is_some_and(|(on_position, off_position)| on_position > off_position),
    "{on_knob:?} is not right of {off_knob:?}"
  );
  assert!(
    !words.iter().any(|said| ["On", "Off"].contains(said)),
    "the switch was written as well as drawn: {words:?}"
  );

  Ok(())
}

#[cfg(test)]
fn check_switch_labels(drawn_on: &Panelled) -> Result<Vec<&str>, Never> {
  let words: Vec<&str> = drawn_on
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
  Ok(words)
}

#[test]
fn right_turns_a_switch_on_and_right_on_one_already_on_does_nothing() -> Result<(), Failure> {
  let (turns, turned) = mpsc::sync_channel(8);
  let Ok(off) = switched("Wi-Fi", console_core_controls::Switch::Off, &turns);
  let Ok(on) = switched("Bluetooth", console_core_controls::Switch::On, &turns);
  let page = Page::new("Settings", Rows::Fixed(vec![off, on]))?;
  let mut state = state_of(vec![page])?;
  let rows = state.rows.clone();

  state.at = Some(0);

  let Ok(turning_on) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
  let Ok(_gone) = carried_out(&mut state, &rows, turning_on);

  state.at = Some(1);

  let Ok(already) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
  let Ok(_gone) = carried_out(&mut state, &rows, already);
  let Ok(turning_off) = apply_meaning(&mut state, Meaning::Nudge(-1), &rows);

  assert_eq!(turning_on, Outcome::Activate(0, Selection::Chose));
  assert_eq!(already, Outcome::None);
  assert_eq!(turning_off, Outcome::Activate(1, Selection::Chose));
  assert_eq!(
    turned.try_iter().take(8).count(),
    1,
    "right on a switch that was on turned it over"
  );

  Ok(())
}

#[test]
fn a_tap_along_a_slider_moves_the_level_by_the_steps_between_the_knob_and_the_finger()
-> Result<(), Failure> {
  let (record, heard) = mpsc::sync_channel(8);
  let Ok(row) = slid(2, &record);
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let page = Page::new("Sound", Rows::Fixed(vec![row]))?;
  let mut state = state_of(vec![page])?;
  let Ok(panelled) = drawn(&state, &card, &wearing);
  let slider = panelled
    .touching
    .iter()
    .find(|touching| matches!(touching.lands, Lands::Slider { .. }))
    .ok_or("the slider has nowhere to be pressed")?;
  let span = prepare_span(card, &mut state, slider)?;
  let Ok(stepped) = collected(&heard);

  assert!(span > 0, "the slider was drawn with no track");
  assert_eq!(
    stepped,
    vec![5],
    "seven tenths along from two is five steps on"
  );

  Ok(())
}

#[cfg(test)]
fn prepare_span(card: Card, state: &mut State, slider: &HitRegion) -> Result<i32, Failure> {
  let frame = match slider.lands {
    Lands::Slider { row: _, frame } => frame,
    Lands::Row(_)
    | Lands::Answer(_)
    | Lands::Nudge { .. }
    | Lands::Else(_)
    | Lands::ButtonPress { .. }
    | Lands::Seek { .. }
    | Lands::Picker { .. }
    | Lands::Tab(_)
    | Lands::More(_)
    | Lands::Back
    | Lands::Search
    | Lands::Reveal => return Err(Failure::from("the slider landed somewhere else")),
  };
  let knob = frame
    .size
    .height
    .within_limits_multiply(2)
    .within_limits_divide(3);
  let span = frame.size.width.within_limits_subtract(knob);
  let along = frame
    .origin
    .x
    .within_limits_add(knob.within_limits_divide(2))
    .within_limits_add(span.within_limits_multiply(7).within_limits_divide(10));
  let hit = surface::Point {
    x: along,
    y: slider.panel.at.y,
  };
  let Ok(_gone) = surface::tapped(state, Some(slider.lands), hit, &card);
  Ok(span)
}

#[test]
fn a_finger_dragging_a_slider_asks_for_the_steps_from_where_it_last_left_the_knob()
-> Result<(), Failure> {
  let (record, heard) = mpsc::sync_channel(8);
  let Ok(row) = slid(2, &record);
  let rows = vec![row];
  let frame = console_core_geometry::Rectangle {
    origin: surface::Point { x: 0, y: 0 },
    size: console_core_geometry::Size {
      width: 230,
      height: 60,
    },
  };
  let Ok(first) = surface::adjustments::slid(
    &rows,
    0,
    (
      console_core_controls::Press::Drag(surface::Point { x: 120, y: 30 }),
      frame,
    ),
    None,
  );
  let Ok(second) = surface::adjustments::slid(
    &rows,
    0,
    (
      console_core_controls::Press::Drag(surface::Point { x: 9000, y: 30 }),
      frame,
    ),
    first,
  );
  let Ok(stepped) = collected(&heard);

  assert_eq!((first, second), (Some(5), Some(10)));
  assert_eq!(
    stepped,
    vec![3, 5],
    "the second step was counted from the knob the panel last read rather than the finger"
  );

  Ok(())
}

#[test]
fn cancelling_a_drag_asks_for_the_step_the_gesture_opened_on() -> Result<(), Failure> {
  let (record, heard) = mpsc::sync_channel(8);
  let Ok(row) = slid(2, &record);
  let rows = vec![row];
  let frame = console_core_geometry::Rectangle {
    origin: surface::Point { x: 0, y: 0 },
    size: console_core_geometry::Size {
      width: 230,
      height: 60,
    },
  };
  let mut held = None;
  let Ok(first) = surface::slide(
    &rows,
    0,
    (
      console_core_controls::Press::Drag(surface::Point { x: 120, y: 30 }),
      frame,
    ),
    &mut held,
  );
  let Ok(second) = surface::slide(
    &rows,
    0,
    (
      console_core_controls::Press::Drag(surface::Point { x: 9000, y: 30 }),
      frame,
    ),
    &mut held,
  );
  let Ok(restored) = surface::restore_running(&mut held, &rows);
  let Ok(()) = surface::keep_adjustment(&mut held);
  let Ok(left) = surface::restore_running(&mut held, &rows);
  let Ok(stepped) = collected(&heard);

  assert_eq!((first, second), (Some(5), Some(10)));
  assert_eq!(restored, surface::Restored::Yes);
  assert_eq!(left, surface::Restored::No);
  assert_eq!(stepped, vec![3, 5, -8]);

  Ok(())
}

pub(super) fn picking(chosen: u32, heard: &mpsc::SyncSender<u32>) -> Result<Row, Never> {
  let hearing = heard.clone();
  let Ok(report) = crate::page::retained(move |_: &dyn crate::page::Showing, which| {
    let _test_collects_choices = hearing.try_send(which);
  });
  let choices = crate::page::Choices {
    said: vec![
      "Low".to_string(),
      "Balanced".to_string(),
      "High".to_string(),
    ],
    chosen,
    choose: report,
  };

  Row::picking("Power", choices)
}

#[test]
fn choosing_a_picker_option_starts_its_task() -> Result<(), Failure> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let (waking, door, command) = task_fixture(("picked-task", "right"))?;
  let Ok(task) = crate::tasks::Task::of(command.clone());
  let Ok(choose) =
    crate::page::retained(
      move |showing: &dyn crate::page::Showing, which| match which {
        1 => {
          showing.run(task.clone());
        }
        _ => {}
      },
    );
  let Ok(row) = Row::picking(
    "Rotation",
    crate::page::Choices {
      said: vec!["Standard".to_owned(), "Rotated Right".to_owned()],
      chosen: 0,
      choose,
    },
  );
  let rows = vec![row];
  let Ok(page) = Page::new("Display", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;
  state.at = Some(0);
  let Ok(outcome) = pressed(&mut state, &rows, Keysym::Right);
  let Ok(running) = crate::tasks::running_now(&state.tasks);

  assert_eq!(outcome, ActionOutcome::Stay);
  assert_eq!(running.started.len(), 1);
  assert_eq!(
    running.started.first().map(|task_2| &task_2.command),
    Some(&command)
  );
  ended_quietly(door, &state.tasks, &waking)?;

  Ok(())
}

#[test]
fn left_and_right_on_a_row_of_choices_choose_the_one_beside_and_stop_at_the_ends()
-> Result<(), Failure> {
  let (record, heard) = mpsc::sync_channel(8);
  let Ok(middle) = picking(1, &record);
  let Ok(last) = picking(2, &record);
  let page = Page::new("Battery", Rows::Fixed(vec![middle, last]))?;
  let mut state = state_of(vec![page])?;
  let rows = state.rows.clone();

  state.at = Some(0);

  let Ok(on) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
  let Ok(_gone) = carried_out(&mut state, &rows, on);

  state.at = Some(1);

  let Ok(past_the_end) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
  let Ok(chosen) = collected(&heard);

  assert_eq!(on, Outcome::Picked { row: 0, which: 2 });
  assert_eq!(past_the_end, Outcome::None);
  assert_eq!(chosen, vec![2]);

  Ok(())
}

#[test]
fn choices_that_fit_stand_side_by_side_and_answer_taps_and_drags() -> Result<(), Failure> {
  let (record, heard) = mpsc::sync_channel(8);
  let Ok(row) = picking(1, &record);
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let page = Page::new("Battery", Rows::Fixed(vec![row]))?;
  let mut state = state_of(vec![page])?;
  let Ok(panelled) = drawn(&state, &card, &wearing);
  let Ok(words) = visible_words(&panelled.shapes);
  let picker = panelled
    .touching
    .iter()
    .find(|touching| matches!(touching.lands, Lands::Picker { .. }))
    .ok_or("the choices have nowhere to be pressed")?;
  let Ok(sixth) = fitted::<u32, i32>(picker.panel.size.width.within_limits_divide(6));
  let hit = surface::Point {
    x: picker.panel.at.x.within_limits_add(sixth),
    y: picker.panel.at.y,
  };
  let Ok(_gone) = surface::tapped(&mut state, Some(picker.lands), hit, &card);
  let Ok(chosen) = collected(&heard);

  assert!(
    ["Low", "Balanced", "High"]
      .iter()
      .all(|said| words.contains(said)),
    "{words:?}"
  );
  assert_eq!(
    chosen,
    vec![0],
    "a tap on the first of three did not choose it"
  );

  let Ok(room) = surface::scroll_room(&state, &card);
  let Ok(mut reported) = focused_report();
  let mut dirty = surface::Dirty::No;
  let mut stale = surface::Stale::No;
  let mut finger = None;
  let mut input = surface::input::PanelInput {
    state: &mut state,
    step_sound: &mut |_| Ok(()),
    view: &panelled,
    card: &card,
    room,
    finger: &mut finger,
    reported: &mut reported,
    dirty: &mut dirty,
    stale: &mut stale,
  };
  let y = f64::from(hit.y.within_limits_add(10));
  let start = f64::from(picker.panel.at.x);
  let Ok(_) = input.pointer(console_draw_surface::PointerEvent::Down {
    at: (f64::from(hit.x), y),
  });
  let Ok(_) = input.pointer(console_draw_surface::PointerEvent::Moved {
    at: (start + f64::from(sixth.within_limits_multiply(5)), y),
  });
  assert_eq!(heard.try_recv(), Err(mpsc::TryRecvError::Empty));
  let Ok(_) = input.pointer(console_draw_surface::PointerEvent::Up);
  assert_eq!(heard.try_recv(), Ok(2));
  assert_eq!(heard.try_recv(), Err(mpsc::TryRecvError::Empty));

  Ok(())
}

#[test]
fn accessibility_can_choose_a_label_and_set_a_slider_value() -> Result<(), Failure> {
  use accesskit::{Action, ActionData, ActionRequest, Role, Toggled, TreeId};
  use std::hash::RandomState;
  use surface::accessibility::{Snapshot, TreeChange, perform};

  let (record, heard) = mpsc::sync_channel(8);
  let (levels, adjusted) = mpsc::sync_channel(8);
  let Ok(picker) = picking(1, &record);
  let Ok(slider) = slid(2, &levels);
  let Ok(page) = Page::new("Settings", Rows::Fixed(vec![picker, slider]));
  let (mut state, card, _, view) = rendered_page(page)?;
  let Ok(snapshot) = Snapshot::from_panel(&RandomState::new(), "Settings", &state, &view);
  let Ok(tree) = snapshot.changes(&Snapshot::default(), TreeChange::InitialTree);
  let Ok(room) = surface::scroll_room(&state, &card);
  assert!(tree.nodes.iter().any(|(_, node)| {
    (node.role(), node.label(), node.toggled())
      == (Role::RadioButton, Some("Balanced"), Some(Toggled::True))
  }));
  let (high, _) = tree
    .nodes
    .iter()
    .find(|(_, node)| (node.role(), node.label()) == (Role::RadioButton, Some("High")))
    .ok_or("the High choice is missing from the accessibility tree")?;
  let (slider_2, _) = tree
    .nodes
    .iter()
    .find(|(_, node)| node.role() == Role::Slider)
    .ok_or("the slider is missing from the accessibility tree")?;

  let Ok(choice) = snapshot.action(
    ActionRequest {
      action: Action::Click,
      target_tree: TreeId::ROOT,
      target_node: *high,
      data: None,
    },
    &view,
  );
  let Ok(outcome) = perform(&mut state, &card, room, {
    choice.ok_or("High cannot be clicked")?
  });
  assert_eq!(outcome, ActionOutcome::Stay);
  assert_eq!(heard.try_recv(), Ok(2));

  let Ok(value) = snapshot.action(
    ActionRequest {
      action: Action::SetValue,
      target_tree: TreeId::ROOT,
      target_node: *slider_2,
      data: Some(ActionData::NumericValue(7.0)),
    },
    &view,
  );
  let Ok(outcome_2) = perform(&mut state, &card, room, {
    value.ok_or("the slider value cannot be set")?
  });
  assert_eq!(outcome_2, ActionOutcome::Stay);
  assert_eq!(adjusted.try_recv(), Ok(5));
  Ok(())
}

#[test]
fn right_on_a_slider_at_its_most_asks_nothing_of_the_level() -> Result<(), Failure> {
  let (record, heard) = mpsc::sync_channel(8);
  let Ok(full) = slid(10, &record);
  let Ok(half) = slid(5, &record);
  let page = Page::new("Sound", Rows::Fixed(vec![full, half]))?;
  let mut state = state_of(vec![page])?;
  let rows = state.rows.clone();

  state.at = Some(0);

  let Ok(at_the_most) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
  let refused = state.adjustment.as_ref().and_then(|held| held.refused);

  state.at = Some(1);

  let Ok(in_the_middle) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);
  let Ok(stepped) = collected(&heard);

  assert_eq!(at_the_most, Outcome::None);
  assert_eq!(refused, Some(console_core_controls::AS_FAR_AS_IT_GOES));
  assert_eq!(in_the_middle, Outcome::Redrawn);
  assert_eq!(stepped, vec![1]);

  Ok(())
}

#[test]
fn a_focused_slider_responds_to_arrows_and_physical_h_and_l() -> Result<(), Failure> {
  use console_core_state_machine::SingleEffectMachine;
  use console_draw_surface::{KeyPress, PhysicalKeyPress};
  use console_input_event_devices::KeyCode;

  let (record, heard) = mpsc::sync_channel(8);
  let Ok(slider) = slid(5, &record);
  let page = Page::new("Sound", Rows::Fixed(vec![slider]))?;
  let mut state = state_of(vec![page])?;
  state.at = Some(0);

  for (code, key) in [
    (KeyCode::KEY_LEFT, Keysym::Left),
    (KeyCode::KEY_H, Keysym::m),
    (KeyCode::KEY_RIGHT, Keysym::Right),
    (KeyCode::KEY_L, Keysym::i),
  ] {
    let Ok(translated) = KeyPress::unmodified(key);
    let press = PhysicalKeyPress {
      code: u32::from(code.0),
      depressed_modifiers: 0,
      translated,
    };
    let Ok(pending) = state.keys.navigation();
    let Ok(turn) = surface::NavigationKeys::handle(
      pending,
      surface::NavigationInput::Press {
        key: press,
        driving: Driving::Panel,
      },
    );
    let meaning = match turn.effect {
      Some(crate::keys::NavigationEffect::Apply(meaning)) => meaning,
      Some(crate::keys::NavigationEffect::Tab(_)) | None => {
        return Err(Failure::from("a slider key produced no adjustment"));
      }
    };
    let Ok(_outcome) = pressed_here(
      &mut state.model,
      &state.rows,
      press.translated,
      meaning,
      Driving::Panel,
    );
  }

  let Ok(steps) = collected(&heard);
  assert_eq!(steps, vec![-1, -1, 1, 1]);

  Ok(())
}

#[test]
fn a_bar_that_steps_holds_its_buttons_at_its_own_ends_and_its_length_past_them()
-> Result<(), Failure> {
  let Ok(nothing) = Handler::and_stay(|_| {});
  let Ok(row) = Row::new("0:50", Aside("2:37"), nothing);
  let Ok(row_2) = row.picturing(Picture::Bar(crate::page::Bar { at: 50, of: 157 }));
  let Ok(row_3) = row_2.adjusting(|_step| {});
  let Ok(row_4) = row_3.seeking(|_, _fraction| {});
  let Ok(page) = Page::new("Now Playing", Rows::Fixed(vec![row_4]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let state = state_of(vec![page])?;

  let Ok(panelled) = drawn(&state, &card, &wearing);
  check_landing(&panelled)
}

#[cfg(test)]
fn check_landing(panelled: &Panelled) -> Result<(), Failure> {
  let landing = |wanted: fn(&Lands) -> bool| {
    panelled
      .touching
      .iter()
      .find(|touching| wanted(&touching.lands))
      .map(|touching| touching.panel)
  };
  let seek = landing(|lands| matches!(lands, Lands::Seek { .. })).ok_or("the bar is missing")?;
  let less = landing(|lands| matches!(lands, Lands::Nudge { step: -1, .. }))
    .ok_or("the minus is missing")?;
  let more = landing(|lands| matches!(lands, Lands::Nudge { step: 1, .. }))
    .ok_or("the plus is missing")?;
  let length = panelled.shapes.iter().find_map(|shape| match shape {
    surface::Shape::Text(text) => (text.said == "2:37").then_some(text.at.x),
    surface::Shape::Panel(_)
    | surface::Shape::Picture(_)
    | surface::Shape::Cropped(_)
    | surface::Shape::Line(_)
    | surface::Shape::Clip(_) => None,
  });
  let Ok(bar_wide) = console_core_number_conversion::fitted::<u32, i32>(seek.size.width);
  let bar_ends = seek.at.x.within_limits_add(bar_wide);

  assert!(
    less.at.x < seek.at.x,
    "the minus is not before the bar: {less:?} {seek:?}"
  );
  assert!(
    more.at.x >= bar_ends,
    "the plus is not after the bar: {more:?} {seek:?}"
  );
  assert!(
    length.is_some_and(|x| x > more.at.x),
    "the length is not past the plus: {length:?} {more:?}"
  );

  Ok(())
}

#[test]
fn a_bar_on_the_lit_row_fills_in_the_dark_rather_than_pink_on_pink() -> Result<(), Failure> {
  let Ok(nothing) = Handler::and_stay(|_| {});
  let Ok(entry) = Row::new("0:25", Aside("1:40"), nothing);
  let Ok(with_bar) = entry.picturing(Picture::Bar(crate::page::Bar { at: 25, of: 100 }));
  let Ok(row) = with_bar.seeking(|_, _fraction| {});
  let Ok(page) = Page::new("Now Playing", Rows::Fixed(vec![row]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let mut state = state_of(vec![page])?;

  state.at = Some(0);

  let Ok(panelled) = drawn(&state, &card, &wearing);
  let rail = check_rail(wearing, &panelled)?;
  let fill = wearing.night;
  let filled = panelled.shapes.iter().any(|shape| match shape {
    surface::Shape::Panel(panel) => {
      (&panel.fill, panel.at.x, panel.size.width)
        == (&fill, rail.at.x, rail.size.width.within_limits_divide(4))
    }
    surface::Shape::Text(_)
    | surface::Shape::Picture(_)
    | surface::Shape::Cropped(_)
    | surface::Shape::Line(_)
    | surface::Shape::Clip(_) => false,
  });

  assert!(filled, "the lit row's bar is not filled in the dark");

  Ok(())
}

#[cfg(test)]
fn check_rail(
  wearing: Wearing,
  panelled: &Panelled,
) -> Result<console_core_shapes::Panel, Failure> {
  let rail = panelled
    .shapes
    .iter()
    .find_map(|shape| match shape {
      surface::Shape::Panel(panel) => (panel.fill == wearing.soft).then_some(*panel),
      surface::Shape::Text(_)
      | surface::Shape::Picture(_)
      | surface::Shape::Cropped(_)
      | surface::Shape::Line(_)
      | surface::Shape::Clip(_) => None,
    })
    .ok_or("the bar has no rail")?;
  Ok(rail)
}
