mod benchmarks;
mod buttons;
mod controls;
mod labels;
mod layout;
mod listing;
mod navigation;
mod pictures;
mod prompts;
mod selection;
mod tasks;
mod window;

use super::activation::took;
use super::buttons::press_face;
use super::headlines::BIG;
use super::labels::{label_size, row_label};
use super::listing::worth;
use super::measurement::{MeasuredRow, RowIdentity, RowLabels};
use super::navigation::apply_meaning;
use super::opening::opening_identity;
use super::pictures::{panning, place_picture, stage, wanted_of, zoom_on};
use super::pointer::hover_region;
use super::prompts::submit_answer;
use super::row::Lit;
use super::{
  Beside, Card, Driving, Lands, Opened, Outcome, Path, RowPresentation, Selection, Span, State,
  TextField, Viewport, beside_the_words, carried_out, driving, measure_tabs, pressed_here,
  scrolled, shapes, stepped_onto,
};
use crate::keys::Meaning;
use crate::page::{ActionOutcome, Aside, Handler, Page, Picture, Row, Rows};
use crate::surface::{HitRegion, Panelled, what_it_drew};
use buttons::transport;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_atomic_writes::LocalFiles;
use console_core_color::palette::{self, Wearing};
use console_core_controls::Switch;
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_shapes::{Clip, Edge, Pixels, Round, Shape, hover_indicator};
use console_core_time::{Duration, DurationArithmetic};
use console_draw_painting::Frame;
use console_draw_surface::{KeyPressKind, Keysym};
use controls::{picking, slid, switched};
use selection::landing;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;
use tasks::fixture_room;

type Failure = Box<dyn std::error::Error>;

const SAMPLE_PALETTE: &str = "edge=333333\nfill=222222\nground=111111\nnight=0a0a0a\npanel=1a1a1a\npink=ffb0d0\ncoral=ff6b6b\nsoft=999999\ntext=eeeeee";

const SCREEN: Size<i32> = Size {
  width: 1024,
  height: 640,
};

#[test]
fn a_local_picker_is_marked_open_after_its_first_frame() {
  let mut frame = super::FirstFrame::LocalPicker;
  let mut calls = Vec::new();
  let draw = |record: &mut Vec<&str>, finished: Option<super::DrawingSender>| {
    assert!(finished.is_none());
    record.push("draw");

    Ok::<(), Never>(())
  };
  let mark_picker = |record: &mut Vec<&str>| {
    record.push("mark open");

    Ok(())
  };

  let Ok(()) = frame.draw(&mut calls, draw, mark_picker);
  let Ok(()) = frame.draw(&mut calls, draw, mark_picker);

  assert_eq!(calls, ["draw", "mark open", "draw"]);
}

#[test]
fn a_failed_first_frame_leaves_the_local_picker_unmarked() {
  let mut frame = super::FirstFrame::LocalPicker;
  let mut marked = false;
  let drawn = frame.draw(
    &mut marked,
    |_, _| Err("draw failed"),
    |seen| {
      *seen = true;

      Ok(())
    },
  );

  assert_eq!(drawn, Err("draw failed"));
  assert!(!marked);
}

#[test]
fn removing_the_active_tab_falls_back_and_keeps_other_tab_viewports() -> Result<(), Failure> {
  let Ok(home) = page("Home", &["Documents"]);
  let Ok(first) = home.updating_tabs(|| {
    let Ok(kept_home) = page("Home", &["Documents"]);
    let Ok(other) = page("Other drive", &["Photos"]);

    Ok(Some(crate::page::TabUpdate {
      pages: vec![(kept_home, Some(0)), (other, Some(2))],
    }))
  });
  let Ok(removed) = page("Removed drive", &["Videos"]);
  let Ok(other) = page("Other drive", &["Photos"]);
  let mut state = state_of(vec![first, removed, other])?;
  state.model.at = Some(0);
  state.model.scroll = 37;
  let Ok(()) = super::stood_on(&mut state.model, 2);
  state.model.scroll = 72;
  let Ok(()) = super::stood_on(&mut state.model, 1);

  assert_eq!(
    super::update_tabs(&mut state.model),
    Ok(super::TabGrowth::Grew)
  );
  assert_eq!(state.model.here, 0);
  assert_eq!(state.model.at, Some(0));
  assert_eq!(state.model.scroll, 37);
  let Ok(()) = super::stood_on(&mut state.model, 1);
  assert_eq!(state.model.scroll, 72);

  Ok(())
}

#[test]
fn choosing_an_edge_tab_extends_its_neighbor_without_changing_the_selection()
-> Result<(), Failure> {
  use crate::page::Neighbor;

  let Ok(first) = page("October 2026", &["October"]);
  let Ok(with_earlier) = first.with_neighbors(|direction| match direction {
    Neighbor::Before => {
      let Ok(earlier) = page("September 2026", &["September"]);
      Ok(Some(earlier))
    }
    Neighbor::After => Ok(None),
  });
  let Ok(last) = page("November 2026", &["November"]);
  let Ok(with_later) = last.with_neighbors(|direction| match direction {
    Neighbor::Before => Ok(None),
    Neighbor::After => {
      let Ok(later) = page("December 2026", &["December"]);
      Ok(Some(later))
    }
  });
  let mut state = state_of(vec![with_earlier, with_later])?;
  let Ok(()) = super::stood_on(&mut state.model, 0);
  assert_eq!(
    super::extend_tabs(&mut state.model, None),
    Ok(super::TabGrowth::Grew)
  );
  assert_eq!(state.here, 1);
  let Ok(()) = super::stood_on(&mut state.model, 2);
  assert_eq!(
    super::extend_tabs(&mut state.model, None),
    Ok(super::TabGrowth::Grew)
  );
  assert_eq!(state.here, 2);
  let titles: Vec<_> = state.pages.iter().map(|page| page.title.as_str()).collect();
  assert_eq!(
    titles,
    [
      "September 2026",
      "October 2026",
      "November 2026",
      "December 2026"
    ]
  );

  Ok(())
}

#[test]
fn a_tab_without_rows_displays_loading_and_keeps_its_tab_controls() -> Result<(), Failure> {
  let Ok(sound) = page("Sound", &["Speakers"]);
  let Ok(battery) = page("Battery", &[]);
  let mut state = state_of(vec![sound, battery])?;
  state.here = 1;
  state.rows.clear();
  state.row_presentation = RowPresentation::Loading;
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let Ok(panelled) = drawn(&state, &card, &wearing);

  for mark in [crate::marks::BEFORE, crate::marks::AFTER] {
    assert!(panelled.shapes.iter().any(|shape| {
      matches!(shape, console_core_shapes::Shape::Text(text) if text.said == mark)
    }));
  }

  assert!(panelled.shapes.iter().any(|shape| {
    matches!(shape, console_core_shapes::Shape::Text(text) if text.said == "Loading…")
  }));
  assert!(
    panelled
      .touching
      .iter()
      .any(|region| region.lands == Lands::Tab(0))
  );
  assert!(
    !panelled
      .touching
      .iter()
      .any(|region| matches!(region.lands, Lands::Row(_)))
  );

  Ok(())
}

fn plain_inks() -> Result<super::Inks, Never> {
  let ground = console_core_color::Oklch::BLACK;
  let words = console_core_color::Oklch::WHITE;

  Ok(super::Inks { ground, words })
}

fn sample_palette() -> Result<Wearing, Failure> {
  let Ok(spent) = palette::read(SAMPLE_PALETTE);
  let wearing = Wearing::out_of(&spent)?;

  Ok(wearing)
}

fn collected<T>(reports: &mpsc::Receiver<T>) -> Result<Vec<T>, Never> {
  Ok(reports.try_iter().take(32).collect())
}

fn empty_answer() -> Result<crate::page::Answer, Never> {
  let Ok(answer) = crate::page::retained(|_: &dyn crate::page::Showing, _: &str| {});
  Ok(answer)
}

fn ignored_choice() -> Result<crate::page::OnChosen, Never> {
  let Ok(choice) = crate::page::retained(|_: &dyn crate::page::Showing, _: u32| {});
  Ok(choice)
}

fn rows_start(card: &Card) -> Result<i32, Never> {
  Ok(
    card
      .y
      .within_limits_add(crate::fitting::STRIP)
      .within_limits_add(super::OVER_ROWS),
  )
}

fn highlighted_rows(
  panelled: &super::Panelled,
  card: &Card,
  wearing: &Wearing,
) -> Result<Vec<i32>, Never> {
  let Ok(start) = rows_start(card);

  Ok(
    panelled
      .shapes
      .iter()
      .flat_map(|shape| match shape {
        console_core_shapes::Shape::Panel(panel) => Some(panel),
        console_core_shapes::Shape::Text(_)
        | console_core_shapes::Shape::Picture(_)
        | console_core_shapes::Shape::Cropped(_)
        | console_core_shapes::Shape::Line(_)
        | console_core_shapes::Shape::Clip(_) => None,
      })
      .reject(|panel| panel.fill != wearing.pink)
      .reject(|panel| !(panel.at.y >= start))
      .map(|panel| panel.at.y)
      .collect(),
  )
}

fn said_row(says: &str) -> Result<Row, Never> {
  Row::text(says, Aside(""))
}

#[test]
fn input_method_preedit_is_provisional_and_passwords_keep_surrounding_text_private()
-> Result<(), Failure> {
  let Ok(page) = page("Files", &[]);
  let mut state = state_of(vec![page])?;
  let Ok(answer) = empty_answer();
  let Ok(()) = super::effects::dispatch(
    &mut state.model,
    &state.rows,
    super::effects::Source::Focused,
    |showing, _| showing.ask("Password", answer),
  );

  let pending = console_draw_surface::Composition {
    text: "仮名".to_owned(),
    cursor_begin: 3,
    cursor_end: 3,
  };
  let Ok(changed) = super::apply_text_input(
    &mut state,
    console_draw_surface::TextInputChange {
      preedit: Some(pending),
      ..Default::default()
    },
  );
  assert_eq!(changed, super::Dirty::Yes);
  let asking = state.asking.as_ref().ok_or("missing password prompt")?;
  assert_eq!(asking.typed.text(), Ok(""));
  let Ok((shown, before, _)) = super::in_the_line(&state);
  assert_eq!(shown, crate::marks::HIDDEN.repeat(2));
  assert_eq!(before, crate::marks::HIDDEN);

  let Ok(_changed) = super::apply_text_input(
    &mut state,
    console_draw_surface::TextInputChange {
      commit: Some("仮名".to_owned()),
      ..Default::default()
    },
  );
  assert!(state.preedit.is_none());
  let asking_2 = state.asking.as_ref().ok_or("missing password prompt")?;
  assert_eq!(asking_2.typed.text(), Ok("仮名"));
  let Ok(card) = card();
  let Ok(active) = super::text_input_state(&state, &card);
  let input = active.ok_or("missing input state")?;
  assert_eq!(input.content, console_draw_surface::InputContent::Password);
  Ok(())
}

#[test]
fn a_row_keeps_its_measurement_identity_when_moved_but_text_changes_invalidate_it() {
  let Ok(original) = Row::text("Old name", Aside("file"));
  let Ok(row) = original.selectable("file-id");
  let Ok(renamed) = Row::text("New name", Aside("file"));
  let Ok(new) = renamed.selectable("file-id");
  assert!(RowIdentity::of(&row, 2) == RowIdentity::of(&new, 5));
  let Ok(labels) = RowLabels::capture(&row, 200);
  assert_eq!(labels.matches(&row, 200), Ok(crate::page::Same::Yes));
  assert_eq!(labels.matches(&new, 200), Ok(crate::page::Same::No));
  assert_eq!(labels.matches(&row, 199), Ok(crate::page::Same::No));
}

#[test]
fn measurements_release_handlers_and_expire_after_the_last_visible_frame() -> Result<(), Failure>
{
  use console_core_effect::budget::WorkerBudget;
  use console_core_effect::portable::Effect;

  let (send, received) = mpsc::sync_channel(1);
  let Ok(action) = Handler::and_stay(move |_| {
    let _sent = send.try_send(());
  });
  let Ok(row) = Row::new("Open", Aside("file"), action);
  let Ok(first) = row.selectable("first");
  let Ok(other) = Row::text("Other", Aside("file"));
  let Ok(second) = other.selectable("second");
  let Ok(empty) = page("Files", &[]);
  let mut state = state_of(vec![empty])?;
  let Ok(()) = state.install_rows(vec![first, second]);
  let Ok(card) = card();
  let Ok(width) = wide_of(&card);
  let Ok(tabs) = measure_tabs(&state.pages, width);
  let Ok(marks) = super::measure_marks();
  let Ok(fits) = fits_for(&card);
  let mut cache = super::RowMeasurements::default();
  let wearing = sample_palette()?;
  let Ok(retained) = WorkerBudget::new(
    |rows: &super::RowMeasurements| {
      Ok(match rows.try_borrow() {
        Ok(entries) => {
          let Ok(count) = fitted::<_, u32>(entries.len());
          Some(count)
        }
        Err(_busy) => None,
      })
    },
    |before, after| Ok((before, after)),
  );
  let scene = |current: &State, rows: &mut super::RowMeasurements| {
    let Ok(measured) = super::measured_now(current, &tabs, rows, marks);
    shapes(current, &card, fits, &measured, &wearing)
  };
  let draw = |current: &State, cache_rows: &mut super::RowMeasurements, expected| {
    retained
      .measure(
        |rows: &mut super::RowMeasurements| scene(current, rows),
        |change| {
          assert_eq!(change, expected);
          Ok(())
        },
      )
      .run(cache_rows)
  };
  let Ok(initial) = draw(&state, &mut cache, (Some(0), Some(2)));
  let Ok(repeated) = draw(&state, &mut cache, (Some(2), Some(2)));
  assert_eq!(initial, repeated);
  let Ok(replacement) = Row::text("Changed", Aside("file"));
  let Ok(kept) = replacement.selectable("second");
  let Ok(()) = state.install_rows(vec![kept]);
  assert_eq!(received.try_recv(), Err(mpsc::TryRecvError::Disconnected));

  let Ok(updated) = draw(&state, &mut cache, (Some(2), Some(1)));
  let Ok(reference) = drawn(&state, &card, &wearing);
  assert_eq!(updated, reference);

  Ok(())
}

#[test]
fn accessibility_updates_focus_without_resending_rows_and_checks_action_targets()
-> Result<(), Failure> {
  use super::accessibility::{Snapshot, TreeChange};
  use accesskit::{Action, ActionRequest, Role, TreeId};
  use std::hash::RandomState;

  let Ok(first) = Row::text("First file", Aside("File"));
  let Ok(first_2) = first.selectable("/files/one");
  let Ok(second) = Row::text("Second file", Aside("File"));
  let Ok(second_2) = second.selectable("/files/two");
  let Ok(detail) = Row::text("Available space", Aside("8 GB"));
  let Ok(page) = Page::new("Files", Rows::Fixed(vec![first_2, second_2, detail]));
  let mut state = state_of(vec![page])?;
  let Ok(card) = card();
  let wearing = sample_palette()?;
  let ids = RandomState::new();
  state.at = Some(0);
  let Ok(view) = drawn(&state, &card, &wearing);
  let Ok(initial) = Snapshot::from_panel(&ids, "Files", &state, &view);
  let Ok(update) = initial.changes(&Snapshot::default(), TreeChange::InitialTree);
  assert!(update.nodes.iter().any(|(id, node)| {
    (*id, node.role(), node.label()) == (update.focus, Role::ListItem, Some("First file"))
  }));
  let (_, detail_node) = update
    .nodes
    .iter()
    .find(|(_, node)| node.label() == Some("Available space"))
    .ok_or("read-only detail missing from the accessibility tree")?;
  assert!(!detail_node.supports_action(Action::Focus));

  state.at = Some(1);
  let Ok(view_2) = drawn(&state, &card, &wearing);
  let Ok(next) = Snapshot::from_panel(&ids, "Files", &state, &view_2);
  let Ok(moved) = next.changes(&initial, TreeChange::ChangedNodes);
  assert_ne!(moved.focus, update.focus);
  assert!(moved.nodes.is_empty());
  let request = |action| ActionRequest {
    action,
    target_tree: TreeId::ROOT,
    target_node: moved.focus,
    data: None,
  };
  let Ok(focus) = next.action(request(Action::Focus), &view_2);
  let Ok(edit) = next.action(request(Action::SetValue), &view_2);
  assert!(focus.is_some());
  assert!(edit.is_none());
  let hidden = Panelled {
    touching: Vec::new(),
    ..view_2
  };
  let Ok(hidden_focus) = next.action(request(Action::Focus), &hidden);
  assert!(hidden_focus.is_none());
  Ok(())
}

#[test]
fn accessibility_keeps_a_revealed_password_out_of_the_tree() -> Result<(), Failure> {
  use super::accessibility::{Snapshot, TreeChange};
  use accesskit::Role;

  let Ok(page) = page("Network", &[]);
  let mut state = state_of(vec![page])?;
  let Ok(answer) = empty_answer();
  let Ok(()) = super::effects::dispatch(
    &mut state.model,
    &state.rows,
    super::effects::Source::Focused,
    |showing, _| showing.ask("Password", answer),
  );
  let prompt = state.asking.as_mut().ok_or("missing password prompt")?;
  let Ok(typed) = TextField::holding("this must stay private");
  prompt.typed = typed;
  prompt.secret = super::Secret::Shown;
  let Ok(card) = card();
  let wearing = sample_palette()?;
  let Ok(view) = drawn(&state, &card, &wearing);
  let ids = std::hash::RandomState::new();
  let Ok(snapshot) = Snapshot::from_panel(&ids, "Network", &state, &view);
  let Ok(update) = snapshot.changes(&Snapshot::default(), TreeChange::InitialTree);
  let (_, input) = update
    .nodes
    .iter()
    .find(|(id, _)| *id == update.focus)
    .ok_or("missing field")?;
  assert_eq!(input.role(), Role::PasswordInput);
  assert_eq!(input.value(), None);
  assert!(!format!("{update:?}").contains("this must stay private"));
  Ok(())
}

fn wide_of(card: &Card) -> Result<u32, Never> {
  console_core_number_conversion::fitted::<i32, u32>(card.width)
}

#[test]
fn switching_panels_restores_each_panels_scroll_and_focus() -> Result<(), Failure> {
  let Ok(first) = page("Files", &[]);
  let Ok(second) = page("Downloads", &[]);
  let mut state = state_of(vec![first, second])?;
  state.at = Some(12);
  state.scroll = 483;

  let Ok(()) = super::stood_on(&mut state.model, 1);
  assert_eq!((state.at, state.scroll), (None, 0));
  state.at = Some(9);
  state.scroll = 372;

  let Ok(()) = super::stood_on(&mut state.model, 0);
  assert_eq!((state.at, state.scroll), (Some(12), 483));
  let Ok(()) = super::stood_on(&mut state.model, 1);
  assert_eq!((state.at, state.scroll), (Some(9), 372));

  Ok(())
}

#[test]
fn panels_focus_the_first_control_and_skip_passive_rows() -> Result<(), Failure> {
  let Ok(page) = page("Display", &[]);
  let mut state = state_of(vec![page])?;
  let Ok(heading) = Row::naming("Built-in display", Aside(""));
  let Ok(choose) = Handler::and_stay(|_| {});
  let Ok(resolution) = Row::new("Resolution", Aside("1920 × 1200"), choose.clone());
  let Ok(refresh) = Row::text("Refresh Rate", Aside("60 Hz"));
  let Ok(brightness) = Row::new("Brightness", Aside("40%"), choose);
  let passive = vec![heading.clone(), refresh.clone()];
  let Ok(()) = super::apply_rows(&mut state, passive.clone());
  assert_eq!(state.at, None);

  let rows = vec![heading, resolution, refresh, brightness];
  let Ok(()) = super::apply_rows(&mut state, rows.clone());
  assert_eq!(state.at, Some(1));

  let Ok(_up) = apply_meaning(&mut state.model, Meaning::Step(-1), &rows);
  assert_eq!(state.at, Some(1));

  let Ok(card) = card();
  let hit = landing(&state, &card, Lands::Row(2))?;
  let wearing = sample_palette()?;
  let Ok(view) = drawn(&state, &card, &wearing);
  assert_eq!(
    hover_region(&view, &state.rows, Some(hit.panel.at)),
    Ok(None)
  );
  let brightness_hit = landing(&state, &card, Lands::Row(3))?;
  assert_eq!(
    hover_region(&view, &state.rows, Some(brightness_hit.panel.at)),
    Ok(Some(brightness_hit))
  );
  assert_eq!(hover_region(&view, &state.rows, None), Ok(None));
  assert_eq!(state.at, Some(1));
  let Ok(_tap) = super::tapped(&mut state, Some(hit.lands), hit.panel.at, &card);
  assert_eq!(state.at, Some(1));

  let Ok(_down) = apply_meaning(&mut state.model, Meaning::Step(1), &rows);
  let Ok(()) = super::apply_rows(&mut state, rows);
  assert_eq!(state.at, Some(3));

  let Ok(()) = super::apply_rows(&mut state, passive.clone());
  let Ok(_over_passive_rows) = apply_meaning(&mut state.model, Meaning::Step(1), &passive);
  let Ok(_right) = apply_meaning(&mut state.model, Meaning::Nudge(1), &passive);
  assert_eq!(state.at, None);

  Ok(())
}

#[test]
fn returning_to_loaded_rows_keeps_the_saved_pixel_offset() -> Result<(), Failure> {
  let position = crate::page::PagePosition {
    key: None,
    scroll: 73,
  };
  let Ok(page) = page("Files", &[]);
  let Ok(remembering) = page.remembering_position(move || Some(position.clone()), |_| {});
  let mut state = state_of(vec![remembering])?;
  let Ok(row) = said_row("File");
  let Ok(()) = super::apply_rows(&mut state, vec![row; 20]);

  assert_eq!(
    state.visible_scroll(super::Viewport {
      room: 300,
      y: state.scroll
    }),
    Ok(73)
  );

  Ok(())
}

fn fits_for(card: &Card) -> Result<u32, Never> {
  let Ok(room) = crate::strip::room(crate::strip::Card {
    width: card.width,
    spent: 0,
  });

  crate::strip::fits(room, crate::strip::Cell(80))
}

fn opening_for(
  page: Page,
  geometry: (Size<u32>, console_draw_surface::Scale),
  wearing: Wearing,
  marks: super::MeasuredMarks,
) -> Result<Option<super::prepared::PreparedCard>, Failure> {
  let state = state_of(vec![page])?;
  let frame = super::prepared::initial_frame(state, geometry, wearing, marks)?;
  Ok(frame)
}

#[test]
fn a_prepared_opening_requires_the_same_content_geometry_scale_and_palette() -> Result<(), Failure>
{
  use super::prepared::{Appearance, Identity};
  use console_draw_surface::Scale;

  let Ok(rows) = Rows::computed(Vec::new);
  let Ok(base) = Page::new("Menu", rows);
  let Ok(fixed) = base.clone().fixed_opening("first");
  let Ok(page) = fixed.meanwhile(|| {
    let Ok(row) = Row::placeholder("Loading");
    vec![row]
  });
  let logical = Size {
    width: 800,
    height: 480,
  };
  let wearing = sample_palette()?;
  let Ok(marks) = super::measure_marks();
  let geometry = (logical, Scale::ONE);
  let unprepared = opening_for(base, geometry, wearing, marks)?;
  assert!(unprepared.is_none());
  let prepared = opening_for(page, geometry, wearing, marks)?;
  let frame = prepared.ok_or("fixed page should have a prepared frame")?;
  let mut key = Appearance {
    identity: Identity::Fixed("first"),
    logical,
    wearing,
    framing: super::Framing::Card,
  };
  assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(Some(1)));
  let Ok(larger) = Scale::of(180);
  assert_eq!(frame.matching_rows(&key, larger), Ok(None));
  key.identity = Identity::Fixed("other");
  assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(None));
  key.identity = Identity::Fixed("first");
  key.logical.height = 481;
  assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(None));
  key.logical = logical;
  key.wearing.panel = wearing.text;
  assert_eq!(frame.matching_rows(&key, Scale::ONE), Ok(None));
  Ok(())
}

#[test]
fn a_preview_requires_the_same_day_controls_and_tabs() -> Result<(), Failure> {
  use super::prepared::preview_identity;
  use crate::page::{Active, Cell, Control};
  let Ok(computed) = Rows::computed(Vec::new);
  let Ok(base) = Page::new("Calendar", computed);
  let Ok(page) = base.meanwhile(Vec::new);
  let mut state = state_of(vec![page])?;
  let Ok(cell) = Cell::new("1", Active::Yes);
  let Ok(mut row) = Row::celled(vec![cell]);
  let Ok(original) = preview_identity(&state, std::slice::from_ref(&row));
  assert!(original.is_some());
  let Ok(unchanged) = preview_identity(&state, std::slice::from_ref(&row));
  assert!(original == unchanged);
  let today = row.cells.first_mut().ok_or("no day")?;
  today.now = Active::No;
  let Ok(tomorrow) = preview_identity(&state, std::slice::from_ref(&row));
  assert!(original != tomorrow);
  row.control = Some(Control::Switch(Switch::On));
  let Ok(enabled) = preview_identity(&state, std::slice::from_ref(&row));
  row.control = Some(Control::Switch(Switch::Off));
  let Ok(disabled) = preview_identity(&state, std::slice::from_ref(&row));
  assert!(enabled != disabled);
  let tab = state.pages.first_mut().ok_or("no tab")?;
  tab.title = String::from("Renamed");
  let Ok(renamed) = preview_identity(&state, std::slice::from_ref(&row));
  assert!(disabled != renamed);
  row.picture = crate::page::Picture::At(std::path::PathBuf::from("external"));
  let Ok(external) = preview_identity(&state, &[row]);
  assert!(external.is_none());
  Ok(())
}

#[test]
fn a_loading_frame_is_specific_to_empty_rows_and_its_visible_tabs() -> Result<(), Failure> {
  let Ok(rows) = Rows::computed(Vec::new);
  let Ok(first) = Page::new("Waiting", rows.clone());
  let Ok(second) = Page::new("History", rows);
  let mut state = state_of(vec![first, second])?;
  let Ok(original) = opening_identity(&state);
  assert!(original.is_some());
  state.here = 1;
  let Ok(changed) = opening_identity(&state);
  assert!(original != changed);
  state.here = 0;
  let Ok(row) = said_row("Private result");
  let Ok(()) = state.install_rows(vec![row]);
  let Ok(loaded) = opening_identity(&state);
  assert!(loaded.is_none());
  let Ok(()) = state.install_rows(Vec::new());
  let first_tab = state.pages.first_mut().ok_or("missing first page")?;
  first_tab.title = String::from("Renamed");
  let Ok(renamed) = opening_identity(&state);
  assert!(original != renamed);
  let page = state.pages.first_mut().ok_or("missing first page")?;
  let Ok(preview) = page.clone().meanwhile(Vec::new);
  *page = preview;
  let Ok(dynamic) = opening_identity(&state);
  assert!(dynamic.is_none());
  Ok(())
}

fn state_of(pages: Vec<Page>) -> Result<State, Failure> {
  let Ok(rows) = first_rows(&pages);
  let booted = crate::background_work::PROCESS_JOBS
    .run(console_actor::boot::<crate::tasks::Tasks, _>(()))?;
  let page_viewports = vec![super::PageViewport::default(); pages.len()];

  let mut state = State {
    rows: Vec::new(),
    task_rows: crate::tasks::TaskRows::default(),
    row_layout: super::LayoutCache::Unmeasured,
    wheel: super::scrolling::Position::default(),
    scrollbar_drag: crate::ui::list::scrollbar::Drag::Idle,
    clipboard: super::clipboard::Clipboard::default(),
    edit_menu: super::menu::Menu::default(),
    selection: super::gesture::Gesture::default(),
    row_presentation: RowPresentation::Rows,
    keys: super::PanelKeys::Navigating(super::Navigation::Ready),
    shortcuts: None,
    model: super::CardModel {
      leaving: super::Leaving::No,
      pages,
      page_viewports,
      here: 0,
      at: None,
      opened: Opened::No,
      from_tab: 0,
      scroll: 0,
      reveal: super::Reveal::Focus,
      search_focus: super::SearchFocus::Input,
      typed: TextField::default(),
      preedit: None,
      prompt_identity: 0,
      beside: Beside::No,
      asking: None,
      sure: None,
      pressing: None,
      zoom: None,
      shown: None,
      selected: Vec::new(),
      framing: super::Framing::Card,
      tasks: booted.actor,
      after_close: None,
      adjustment: None,
    },
  };
  let Ok(()) = state.install_rows(rows);

  Ok(state)
}

fn page(title: &str, says: &[&str]) -> Result<Page, Never> {
  let rows: Vec<Row> = says
    .iter()
    .map(|text| {
      let Ok(row) = Row::text(text, Aside(""));

      row
    })
    .collect();

  Page::new(title, Rows::Fixed(rows))
}

fn card() -> Result<Card, Never> {
  super::card_on(&SCREEN, Opened::No, super::Framing::Card)
}

fn first_rows(pages: &[Page]) -> Result<Vec<Row>, Never> {
  match pages.first() {
    Some(page) => page.rows.read(),
    None => Ok(Vec::new()),
  }
}

fn rendered_page(page: Page) -> Result<(State, Card, Wearing, Panelled), Failure> {
  let state = state_of(vec![page])?;
  let Ok(card) = card();
  let wearing = sample_palette()?;
  let Ok(view) = drawn(&state, &card, &wearing);
  Ok((state, card, wearing, view))
}

fn drawn(state: &State, card: &Card, wearing: &Wearing) -> Result<Panelled, Never> {
  let Ok(wide) = wide_of(card);
  let Ok(tabs) = measure_tabs(&state.pages, wide);
  let Ok(marks) = super::measure_marks();
  let rows = std::cell::RefCell::new(BTreeMap::new());
  let Ok(measured) = super::measured_now(state, &tabs, &rows, marks);
  let Ok(fits) = fits_for(card);

  shapes(state, card, fits, &measured, wearing)
}

fn painted(state: &State, into: &std::path::Path) -> Result<(), Failure> {
  let Ok(spent) = palette::read(include_str!(
    "../../../../files/usr/local/lib/console/palette.sh"
  ));
  let wearing = Wearing::out_of(&spent)?;
  let Ok(card) = card();
  let Ok(wide) = wide_of(&card);
  let Ok(measured_tabs) = measure_tabs(&state.pages, wide);
  let measured_rows = std::cell::RefCell::new(BTreeMap::new());
  let Ok(marks) = super::measure_marks();
  let Ok(measured) = super::measured_now(state, &measured_tabs, &measured_rows, marks);
  let Ok(fits) = fits_for(&card);
  let Ok(panelled) = shapes(state, &card, fits, &measured, &wearing);
  let device = console_core_geometry::Size {
    width: 2560_u32,
    height: 1600_u32,
  };
  let points = console_core_geometry::Size {
    width: 1024_u32,
    height: 640_u32,
  };
  let mut pixels = vec![0; 16_384_000];

  console_draw_painting::onto(
    &mut pixels,
    console_draw_painting::Frame { device, points },
    &panelled.shapes,
  )?;
  console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::whole(into, &pixels))?;

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  allow(
    explicit026_env_read_once,
    reason = "the picture is asked for by whoever runs this by hand, and nothing else reads the name"
  )
)]
fn paint_single_page(rows: &[Row], into: &std::path::Path) -> Result<(), Failure> {
  let Ok(single) = Page::new("Downloads", Rows::Fixed(rows.to_vec()));
  let mut state = state_of(vec![single])?;

  state.at = Some(4);
  state.beside = Beside::Yes;
  painted(&state, &into.join("single.bgra"))
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "This test alone owns CONSOLE_PANEL_PICTURE, the optional directory for exporting the panel fixtures"
  )
)]
#[test]
fn a_picture_of_a_panel_is_written_when_someone_asks_for_one() -> Result<(), Failure> {
  let into = match std::env::var("CONSOLE_PANEL_PICTURE") {
    Ok(into) => PathBuf::from(into),
    Err(_no_one_wants_to_look_at_one) => return Ok(()),
  };
  paint_panel_examples(into)
}

fn paint_panel_examples(into: PathBuf) -> Result<(), Failure> {
  let Ok(output) = Row::naming("Output", Aside(""));
  let Ok(volume) = Row::text("Volume", Aside("40%"));
  let Ok(volume_2) = volume.adjusting(|_step| {});
  let Ok(speakers) = Row::text("Speakers", Aside("In use"));
  let Ok(bluetooth) = Row::text("Bluetooth", Aside(""));
  let Ok(bluetooth_2) = bluetooth.opening();
  let Ok(ferry) = Row::text("Ferry.jpg", Aside("2.1 MB"));
  let Ok(ferry_2) = ferry.offering(|_showing| ActionOutcome::Stay);
  let rows = vec![output, volume_2, speakers, bluetooth_2, ferry_2];
  let Ok(sound) = Page::new("Sound", Rows::Fixed(rows.clone()));
  let Ok(network) = Page::new("Network", Rows::Fixed(Vec::new()));
  let Ok(display) = Page::new("Display", Rows::Fixed(Vec::new()));
  let mut state = state_of(vec![sound, network, display])?;

  state.at = Some(1);
  painted(&state, &into.join("tabs.bgra"))?;

  paint_single_page(&rows, &into)?;

  let Ok(sought) = Page::new("Menu", Rows::Fixed(rows));
  let Ok(sought_2) = sought.searching("Type to narrow the list", |_showing, _word| {});
  let mut state_3 = state_of(vec![sought_2])?;

  let Ok(typed) = TextField::holding("fir");

  state_3.typed = typed;
  state_3.at = Some(2);
  check_sync_channel(into, &state_3)
}

#[cfg(test)]
fn check_sync_channel(into: PathBuf, state_3: &State) -> Result<(), Failure> {
  painted(state_3, &into.join("search.bgra"))?;

  let (turns, _turned) = mpsc::sync_channel(8);
  let (steps, _heard) = mpsc::sync_channel(8);
  let Ok(wifi) = switched("Wi-Fi", console_core_controls::Switch::On, &turns);
  let Ok(bluetooth_3) = switched("Bluetooth", console_core_controls::Switch::Off, &turns);
  let Ok(speakers_2) = slid(6, &steps);
  let Ok(night) = switched("Night Shift", console_core_controls::Switch::On, &turns);
  let Ok(settings) = Page::new(
    "Settings",
    Rows::Fixed(vec![wifi, bluetooth_3, speakers_2, night]),
  );
  let mut state_4 = state_of(vec![settings])?;

  state_4.at = Some(0);
  painted(&state_4, &into.join("controls.bgra"))?;

  state_4.at = Some(2);
  painted(&state_4, &into.join("controls-slider.bgra"))?;

  paint_choice_example(&into)
}

fn paint_choice_example(into: &std::path::Path) -> Result<(), Failure> {
  let (choices, _chosen) = mpsc::sync_channel(8);
  let Ok(nothing) = Handler::and_stay(|_| {});
  let Ok(scrub) = Row::new("0:25", Aside("1:40"), nothing);
  let Ok(scrub_2) = scrub.picturing(Picture::Bar(crate::page::Bar { at: 25, of: 100 }));
  let Ok(scrub_3) = scrub_2.seeking(|_, _fraction| {});
  let Ok(power) = picking(1, &choices);
  let Ok(choose_zoom) = ignored_choice();
  let zoom = crate::page::Choices {
    said: ["Smallest", "Smaller", "Default", "Larger", "Largest"]
      .iter()
      .map(|said| (*said).to_string())
      .collect(),
    chosen: 2,
    choose: choose_zoom,
  };
  let Ok(zoom_2) = Row::picking("Display Zoom", zoom);
  let Ok(choose_rotation) = ignored_choice();
  let ways = crate::page::Choices {
    said: ["Rotated Left", "Standard", "Rotated Right", "Upside Down"]
      .iter()
      .map(|said| (*said).to_string())
      .collect(),
    chosen: 1,
    choose: choose_rotation,
  };
  let Ok(ways_2) = Row::picking("Rotation", ways);
  let Ok(chosen_page) = Page::new(
    "Settings",
    Rows::Fixed(vec![scrub_3, power, zoom_2, ways_2]),
  );
  let mut state_5 = state_of(vec![chosen_page])?;

  state_5.at = Some(1);
  painted(&state_5, &into.join("choices.bgra"))?;

  Ok(())
}

#[test]
fn a_page_that_can_be_searched_is_driven_as_a_search_line() -> Result<(), Failure> {
  let Ok(plain) = Page::new("Settings", Rows::Fixed(Vec::new()));
  let Ok(sought) = Page::new("Menu", Rows::Fixed(Vec::new()));
  let Ok(sought_2) = sought.searching("Type to narrow the list", |_showing, _word| {});
  let plain_2 = state_of(vec![plain])?;
  let sought_3 = state_of(vec![sought_2])?;

  assert_eq!(driving(&plain_2), Ok(Driving::Panel));
  assert_eq!(driving(&sought_3), Ok(Driving::Search));

  Ok(())
}

fn drawn_text<'a>(panel: &'a Panelled, words: &str) -> Result<&'a super::Text, Failure> {
  let Ok(mut runs) = console_core_shapes::text_runs(&panel.shapes);
  runs
    .find(|text| text.said == words)
    .ok_or_else(|| Failure::from(format!("missing text {words:?}")))
}

fn check_caption(panelled: &Panelled) -> Result<(), Failure> {
  let picture = panelled.shapes.iter().find_map(|shape| match shape {
    Shape::Picture(picture) => Some(picture.clone()),
    Shape::Panel(_) | Shape::Text(_) | Shape::Cropped(_) | Shape::Line(_) | Shape::Clip(_) => {
      None
    }
  });
  let picture_drawn = picture.as_ref().ok_or("the frame was never drawn")?;
  let caption_drawn = drawn_text(panelled, "Where are we?")?;
  let Ok(left) = picture_drawn.left();
  let Ok(middle) = left.midpoint();
  let caption_y = f64::from(caption_drawn.at.y);
  assert!(caption_y < left.end.y, "caption extends below picture");

  assert!(
    caption_y > middle.y,
    "the words are not over the foot of the picture: {caption_drawn:?} on {picture:?}"
  );

  Ok(())
}

fn visible_words(shapes: &[Shape]) -> Result<Vec<&str>, Never> {
  let Ok(runs) = console_core_shapes::text_runs(shapes);
  Ok(runs.map(|text| text.said.as_str()).collect())
}

fn focused_report() -> Result<super::Reported, Never> {
  Ok(super::Reported {
    first_frame: super::FirstFrame::Reported,
    preparation: None,
    marks: None,
    backdrop: super::feedback::Backdrop::default(),
    tells: None,
    presses: 0,
    told_presses: 0,
    keyboard: super::KeyboardFocus::Here,
    told_keyboard: super::KeyboardFocus::Here,
  })
}

#[test]
fn settings_accepts_keyboard_navigation_before_the_first_click() {
  use super::Keyboard;
  use console_core_internal_programs::InternalProgram;

  for (owner, requested, expected) in [
    (
      InternalProgram::SettingsPanel,
      Keyboard::OnDemand,
      Keyboard::Takes,
    ),
    (
      InternalProgram::SettingsPanel,
      Keyboard::Declines,
      Keyboard::Declines,
    ),
    (
      InternalProgram::Launcher,
      Keyboard::OnDemand,
      Keyboard::OnDemand,
    ),
    (InternalProgram::Launcher, Keyboard::Takes, Keyboard::Takes),
  ] {
    let Ok(name) = owner.name();
    let Ok(layer) = super::covering(name.to_owned(), requested);
    assert_eq!(layer.keyboard, expected);
  }
}

#[test]
fn only_settings_publishes_the_tab_used_by_the_bar() {
  let Ok(settings) = console_core_internal_programs::InternalProgram::SettingsPanel.name();
  let Ok(launcher) = console_core_internal_programs::InternalProgram::Launcher.name();

  assert_eq!(
    super::settings_tab(settings, Some("Display")),
    Ok(Some("Display"))
  );
  assert_eq!(super::settings_tab(launcher, Some("Display")), Ok(None));
  assert_eq!(super::settings_tab(settings, None), Ok(None));
}

#[test]
fn what_a_card_says_it_drew_names_every_part_a_hand_could_land_on() -> Result<(), Failure> {
  let Ok(entry) = Row::text("Ferry.jpg", Aside("2.1 MB"));
  let Ok(row) = entry.offering(|_showing| ActionOutcome::Stay);
  let rows = vec![row];
  let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let mut state = state_of(vec![page])?;

  state.at = Some(0);

  let Ok(panelled) = drawn(&state, &card, &wearing);
  let Ok(told) = what_it_drew(&state, &panelled, &rows, (1024, 640));

  assert_eq!(told.tab, "Files");

  let Ok(worn) = told.spot("shut");

  assert!(worn.is_some(), "a card with no way out drawn on it");

  let Ok(tabs) = told.spot("tab");

  assert!(
    tabs.is_none(),
    "one tab is the panel's title, not a strip with nothing to turn to"
  );

  let Ok(line) = told.line_saying("Ferry.jpg");
  let line_2 = line.ok_or("the row")?;

  assert_eq!(line_2.standing, crate::description::Standing::On);
  assert_eq!(line_2.offers, crate::description::Offers::Yes);

  let Ok(extra_action) = line_2.spot("else");

  assert!(
    extra_action.is_some(),
    "a row offering something and drawing no mark for it"
  );

  let Ok(every) = told.every_spot();

  for spot in every {
    assert_eq!(
      crate::description::reachable(spot, told.room),
      Ok(crate::description::Reachable::Yes),
      "{} at {:?} of {:?} is off the glass",
      spot.name,
      spot.at,
      spot.big
    );
  }

  Ok(())
}

fn landing_on_rows(panelled: &Panelled) -> Result<Vec<&HitRegion>, Never> {
  Ok(
    panelled
      .touching
      .iter()
      .reject(|touching| !matches!(touching.lands, Lands::Row(_)))
      .collect(),
  )
}

fn pressed(state: &mut State, rows: &[Row], key: Keysym) -> Result<ActionOutcome, Never> {
  let Ok(driving) = driving(state);
  let Ok(meaning) = crate::keys::meaning(key, driving);
  let Ok(press) = super::KeyPress::unmodified(key);

  pressed_here(state, rows, press, meaning, driving)
}

#[test]
fn right_on_a_row_that_offers_something_stands_beside_it_and_a_runs_it() -> Result<(), Failure> {
  let (report, offered) = mpsc::sync_channel(1);
  let Ok(label) = Row::text("Ferry.jpg", Aside("2.1 MB"));
  let Ok(row) = label.offering(move |_showing| {
    let _test_checks_the_offer = report.try_send(());

    ActionOutcome::Stay
  });
  let rows = vec![row];
  let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_down) = apply_meaning(&mut state, Meaning::Step(1), &rows);
  let Ok(stood) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);

  assert_eq!(stood, Outcome::Redrawn);
  assert_eq!(
    state.beside,
    Beside::Yes,
    "the highlight is on what else the row offers"
  );

  let Ok(chose) = apply_meaning(&mut state, Meaning::Choose, &rows);

  assert_eq!(chose, Outcome::Activate(0, Selection::Else));
  assert_eq!(state.beside, Beside::No, "and it comes back to the row");

  let Ok(_ran) = carried_out(&mut state, &rows, chose);

  assert_eq!(
    offered.try_recv(),
    Ok(()),
    "what else the row offers was never run"
  );

  Ok(())
}

#[test]
fn right_on_a_row_that_holds_a_level_moves_the_level_instead() -> Result<(), Failure> {
  let (report, moved) = mpsc::sync_channel(1);
  let Ok(label) = Row::text("Volume", Aside("40%"));
  let Ok(row) = label.adjusting(move |step| {
    let _test_checks_the_level_delta = report.try_send(step);
  });
  let rows = vec![row];
  let Ok(page) = Page::new("Sound", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  state.at = Some(0);

  let Ok(nudged) = apply_meaning(&mut state, Meaning::Nudge(1), &rows);

  assert_eq!(nudged, Outcome::Redrawn);
  assert_eq!(
    state.beside,
    Beside::No,
    "a row with a level has nowhere to stand beside"
  );
  assert_eq!(moved.try_recv(), Ok(1), "the level was moved on");

  Ok(())
}
