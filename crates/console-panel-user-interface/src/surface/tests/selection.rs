use super::*;
use crate::surface;

fn a_folder_that_selects(
  acted_on: mpsc::SyncSender<Vec<String>>,
  opened: mpsc::SyncSender<()>,
) -> Result<State, Failure> {
  let rows: Vec<Row> = ["beach.jpg", "dune.jpg", "sea.jpg"]
    .iter()
    .map(|name| {
      let count = opened.clone();
      let Ok(opens) = Handler::and_stay(move |_| {
        let _test_counts_successful_opens = count.try_send(());
      });
      let Ok(row) = Row::new(name, crate::page::Aside(""), opens);
      let Ok(row_2) = row.selectable(name);

      row_2
    })
    .collect();
  let Ok(page) = Page::new("Pictures", Rows::Fixed(rows));
  let Ok(page_2) = page.selecting("Delete", move |_, keys| {
    let _test_checks_the_selected_paths = acted_on.try_send(keys.to_vec());
  });

  state_of(vec![page_2])
}

#[test]
fn once_something_is_selected_a_press_marks_rather_than_opens_and_y_acts_on_every_mark()
-> Result<(), Failure> {
  let (selected, acted) = mpsc::sync_channel(4);
  let (opens, opened) = mpsc::sync_channel(4);
  let mut state = a_folder_that_selects(selected.clone(), opens)?;
  let rows = state.rows.clone();

  let Ok(_opens) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

  assert_eq!(
    opened.try_recv(),
    Ok(()),
    "with nothing selected a press opens"
  );

  let Ok(()) = surface::effects::dispatch(
    &mut state.model,
    &state.rows,
    surface::effects::Source::Focused,
    |showing, _| showing.select(vec!["beach.jpg".to_string()]),
  );
  let Ok(_marks) = carried_out(&mut state, &rows, Outcome::Activate(2, Selection::Chose));
  let Ok(_marks) = carried_out(&mut state, &rows, Outcome::Activate(1, Selection::Chose));
  let Ok(_unmarks) = carried_out(&mut state, &rows, Outcome::Activate(1, Selection::Chose));

  assert_eq!(
    opened.try_recv(),
    Err(mpsc::TryRecvError::Empty),
    "a press while selecting opened the thing"
  );
  assert_eq!(
    state.selected,
    vec!["beach.jpg".to_string(), "sea.jpg".to_string()]
  );

  let Ok(_asks) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Else));
  let Ok(_outcome) = took(&mut state.model, &state.rows, 1);

  assert_eq!(
    acted.try_recv(),
    Ok(vec!["beach.jpg".to_string(), "sea.jpg".to_string()])
  );
  assert!(
    state.selected.is_empty(),
    "the selection outlived what was done with it"
  );

  Ok(())
}

pub(super) fn landing(state: &State, card: &Card, lands: Lands) -> Result<HitRegion, Failure> {
  let wearing = sample_palette()?;
  let Ok(panelled) = drawn(state, card, &wearing);
  let region = panelled
    .touching
    .into_iter()
    .find(|region| region.lands == lands)
    .ok_or(format!("nothing a finger can reach lands on {lands:?}"))?;

  Ok(region)
}

fn marks_drawn(state: &State, card: &Card) -> Result<u32, Failure> {
  let wearing = sample_palette()?;
  let Ok(panelled) = drawn(state, card, &wearing);
  let Ok(side) = fitted::<i32, u32>(surface::SELECTED_MARK);

  let Ok(marks) = fitted::<_, u32>(
    panelled
      .shapes
      .iter()
      .reject(|shape| !match shape {
        surface::Shape::Panel(panel) => {
          panel.size
            == console_core_geometry::Size {
              width: side,
              height: side,
            }
        }
        surface::Shape::Text(_)
        | surface::Shape::Picture(_)
        | surface::Shape::Cropped(_)
        | surface::Shape::Line(_)
        | surface::Shape::Clip(_) => false,
      })
      .count(),
  );

  Ok(marks)
}

#[test]
fn a_finger_alone_can_select_act_on_and_put_down_a_selection() -> Result<(), Failure> {
  let (selected, acted) = mpsc::sync_channel(4);
  let (opens, opened) = mpsc::sync_channel(4);
  let mut state = a_folder_that_selects(selected.clone(), opens)?;
  let rows: Vec<Row> = state
    .rows
    .iter()
    .cloned()
    .map(|row| {
      let key = match row.key.clone() {
        Some(key) => key,
        None => String::new(),
      };
      let Ok(row_2) = row.offering(move |showing| {
        showing.select(vec![key.clone()]);

        ActionOutcome::Stay
      });

      row_2
    })
    .collect();
  let Ok(page) = Page::new("Pictures", Rows::Fixed(rows.clone()));
  let Ok(page_2) = page.selecting("Delete", move |_, keys| {
    let _test_checks_the_selected_paths = selected.try_send(keys.to_vec());
  });

  state.pages = vec![page_2];
  state.rows = rows;

  let Ok(card) = card();

  let unmarked = marks_drawn(&state, &card)?;

  assert_eq!(unmarked, 0, "a mark is drawn before anything is selected");

  let dots = landing(&state, &card, Lands::Else(0))?;
  let Ok(_selects) = surface::tapped(&mut state, Some(dots.lands), dots.panel.at, &card);
  check_marks_drawn(&acted, &opened, &mut state, card)
}

#[cfg(test)]
fn check_marks_drawn(
  acted: &std::sync::mpsc::Receiver<Vec<String>>,
  opened: &std::sync::mpsc::Receiver<()>,
  state: &mut State,
  card: Card,
) -> Result<(), Failure> {
  let row = landing(state, &card, Lands::Row(2))?;
  let Ok(_marks) = surface::tapped(state, Some(row.lands), row.panel.at, &card);

  let marked = marks_drawn(state, &card)?;

  assert_eq!(
    state.selected,
    vec!["beach.jpg".to_string(), "sea.jpg".to_string()]
  );
  assert_eq!(marked, 2, "what is selected is not marked on the glass");
  assert_eq!(
    opened.try_recv(),
    Err(mpsc::TryRecvError::Empty),
    "a tap while selecting opened the thing"
  );

  let dots_2 = landing(state, &card, Lands::Else(1))?;
  let Ok(_asks) = surface::tapped(state, Some(dots_2.lands), dots_2.panel.at, &card);
  let delete = landing(state, &card, Lands::Answer(1))?;
  let Ok(_deletes) = surface::tapped(state, Some(delete.lands), delete.panel.at, &card);

  assert_eq!(
    acted.try_recv(),
    Ok(vec!["beach.jpg".to_string(), "sea.jpg".to_string()])
  );
  assert!(state.selected.is_empty());

  state.selected = vec!["dune.jpg".to_string()];

  let shut = landing(state, &card, Lands::Back)?;
  let Ok(gone) = surface::tapped(state, Some(shut.lands), shut.panel.at, &card);

  assert_eq!(
    gone,
    ActionOutcome::Stay,
    "the \u{d7} closed the panel instead of putting the selection down"
  );
  assert!(state.selected.is_empty());

  Ok(())
}

#[test]
fn b_puts_a_selection_down_before_it_closes_anything() -> Result<(), Failure> {
  let (selected, _acted) = mpsc::sync_channel(4);
  let (opens, _opened) = mpsc::sync_channel(4);
  let mut state = a_folder_that_selects(selected, opens)?;
  let rows = state.rows.clone();

  state.selected = vec!["dune.jpg".to_string()];

  assert_eq!(
    apply_meaning(&mut state, Meaning::Close, &rows),
    Ok(Outcome::Redrawn)
  );
  assert!(state.selected.is_empty());
  assert_eq!(
    apply_meaning(&mut state, Meaning::Close, &rows),
    Ok(Outcome::Closing)
  );

  Ok(())
}

#[test]
fn select_all_marks_every_row_that_can_be_marked() -> Result<(), Failure> {
  let (selected, _acted) = mpsc::sync_channel(4);
  let (opens, _opened) = mpsc::sync_channel(4);
  let mut state = a_folder_that_selects(selected, opens)?;
  let rows = state.rows.clone();

  state.selected = vec!["dune.jpg".to_string()];

  let Ok(_asks) = carried_out(&mut state, &rows, Outcome::Activate(1, Selection::Else));
  let Ok(_outcome) = took(&mut state.model, &state.rows, 2);

  assert_eq!(state.selected.len(), 3, "{:?}", state.selected);

  Ok(())
}
