use super::*;
use crate::surface;

#[test]
fn a_row_that_asks_whether_somebody_is_sure_is_answered_left_and_right() -> Result<(), Failure> {
  let (answering, taken) = mpsc::sync_channel(1);
  let Ok(does) = Handler::and_stay(move |showing| {
    let told_which = answering.clone();

    showing.sure(
      "Throw away",
      crate::page::Subject("Ferry.jpg"),
      &["Throw Away"],
      Box::new(move |_showing, which| {
        let _test_checks_the_answer = told_which.try_send(which);
      }),
    );
  });
  let Ok(row) = Row::new("Throw away", Aside(""), does);
  let rows = vec![row];
  let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_up) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

  assert_eq!(
    driving(&state),
    Ok(Driving::Sure),
    "a question is what is being driven"
  );

  let Ok(_cancelled) = pressed(&mut state, &rows, Keysym::Return);

  assert_eq!(
    taken.try_recv(),
    Err(mpsc::TryRecvError::Empty),
    "the answer standing first is the one that undoes the asking"
  );
  assert_eq!(driving(&state), Ok(Driving::Panel), "and the list is back");

  let Ok(_again) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
  let Ok(_leant) = pressed(&mut state, &rows, Keysym::Right);
  let Ok(_took) = pressed(&mut state, &rows, Keysym::Return);

  assert_eq!(
    taken.try_recv(),
    Ok(0),
    "the first thing it offers to do is done"
  );
  assert_eq!(driving(&state), Ok(Driving::Panel));

  Ok(())
}

fn answered(initial: &'static str, keys: &[Keysym]) -> Result<(String, Driving), Failure> {
  let (report, heard) = mpsc::sync_channel(1);
  let Ok(does) = Handler::and_stay(move |showing| {
    let answer = report.clone();
    let Ok(accept) = crate::page::retained(move |_: &dyn crate::page::Showing, word: &str| {
      let _test_checks_the_typed_word = answer.try_send(word.to_owned());
    });
    showing.ask_aloud(
      "What should it be called",
      crate::page::Initial(initial),
      accept,
    );
  });
  let Ok(row) = Row::new("Rename", Aside(""), does);
  let rows = vec![row];
  let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_up) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

  assert_eq!(driving(&state), Ok(Driving::Question));

  for key in keys {
    let Ok(_typed) = pressed(&mut state, &rows, *key);
  }

  let Ok(_answered) = pressed(&mut state, &rows, Keysym::Return);
  let said = heard.try_recv()?;
  let Ok(now) = driving(&state);

  Ok((said, now))
}

#[test]
fn close_keeps_a_pending_name_until_discard_is_confirmed() -> Result<(), Failure> {
  use surface::effects::{Source, dispatch};
  use surface::request_close;

  let Ok(page) = Page::new("Files", Rows::Fixed(Vec::new()));
  let Ok(files) = page.searching("Search", |_, _| {});
  let mut state = state_of(vec![files])?;
  state.framing = surface::Framing::Window;
  let Ok(query) = TextField::holding("search only");
  state.typed = query;
  assert_eq!(request_close(&mut state), Ok(ActionOutcome::Close));
  let Ok(answer) = empty_answer();
  let Ok(()) = dispatch(&mut state, &[], Source::Page, |showing, _| {
    showing.ask_aloud("New Folder", crate::page::Initial(""), answer);
  });
  let Ok(_) = pressed(&mut state, &[], Keysym::a);

  for cancel in [Keysym::Escape, Keysym::Return] {
    assert_eq!(request_close(&mut state), Ok(ActionOutcome::Stay));
    assert_eq!(request_close(&mut state), Ok(ActionOutcome::Stay));
    assert_eq!(driving(&state), Ok(Driving::Sure));
    assert_eq!(pressed(&mut state, &[], cancel), Ok(ActionOutcome::Stay));
    let restored = state.asking.as_ref().ok_or("lost pending name")?;
    assert_eq!(restored.typed.text(), Ok("a"));
  }

  let Ok(card) = card();
  let shut = landing(&state, &card, Lands::Back)?;
  let Ok(result) = surface::tapped(&mut state, Some(shut.lands), shut.panel.at, &card);
  assert_eq!(result, ActionOutcome::Stay);
  assert_eq!(driving(&state), Ok(Driving::Sure));
  let Ok(_) = pressed(&mut state, &[], Keysym::Right);
  assert_eq!(
    pressed(&mut state, &[], Keysym::Return),
    Ok(ActionOutcome::Close)
  );
  Ok(())
}

#[test]
fn only_changed_plain_prompts_need_confirmation() -> Result<(), Failure> {
  use crate::window::Edits;
  use surface::effects::{Source, dispatch};

  let Ok(page) = Page::new("Files", Rows::Fixed(Vec::new()));
  let mut state = state_of(vec![page])?;
  let Ok(answer) = empty_answer();
  let Ok(()) = dispatch(&mut state, &[], Source::Page, |showing, _| {
    showing.ask_aloud("Rename", crate::page::Initial("old"), answer);
  });
  let prompt = state.asking.as_mut().ok_or("missing prompt")?;
  assert_eq!(prompt.edits(), Ok(Edits::Saved));
  let Ok(new) = TextField::holding("new");
  prompt.typed = new;
  assert_eq!(prompt.edits(), Ok(Edits::Unsaved));
  let Ok(original) = TextField::holding("old");
  prompt.typed = original;
  assert_eq!(prompt.edits(), Ok(Edits::Saved));
  let Ok(other) = empty_answer();
  let Ok(()) = dispatch(&mut state, &[], Source::Page, |showing, _| {
    showing.ask("Password", other);
  });
  let password = state.asking.as_mut().ok_or("missing password field")?;
  let Ok(secret) = TextField::holding("secret");
  password.typed = secret;
  assert_eq!(password.edits(), Ok(Edits::Saved));
  password.secret = surface::Secret::Shown;
  assert_eq!(password.edits(), Ok(Edits::Saved));
  Ok(())
}

#[test]
fn a_row_that_asks_a_question_is_typed_into_and_answered_by_return() -> Result<(), Failure> {
  let (said, now) = answered("", &[Keysym::h, Keysym::i])?;

  assert_eq!(said, "hi", "what was typed is what the row was told");
  assert_eq!(now, Driving::Panel, "and the question is gone");

  Ok(())
}

#[test]
fn a_rejected_answer_keeps_the_field_open_for_correction() -> Result<(), Failure> {
  let (report, heard) = mpsc::sync_channel(1);
  let Ok(asks) = Handler::and_stay(move |showing| {
    let reporting = report.clone();
    let Ok(answer) = crate::page::validated_answer(move |_, typed| match typed {
      "" | "1" => Err(crate::page::AnswerError("Enter two digits".to_string())),
      _ => {
        let _test_checks_the_answer = reporting.try_send(typed.to_string());

        Ok(())
      }
    });

    showing.ask_with_validation("PIN", answer);
  });
  let Ok(row) = Row::new("Pair", Aside(""), asks);
  let rows = vec![row];
  let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
  let Ok(_) = pressed(&mut state, &rows, Keysym::Return);
  let prompt = state
    .asking
    .as_ref()
    .ok_or("the prompt closed on an empty answer")?;
  assert_eq!(prompt.question, "Enter two digits");

  let Ok(_) = pressed(&mut state, &rows, Keysym::_1);
  let Ok(_) = pressed(&mut state, &rows, Keysym::Return);
  let short = state
    .asking
    .as_ref()
    .ok_or("the prompt closed on a short answer")?;
  assert_eq!(short.typed.text(), Ok("1"));
  assert_eq!(heard.try_recv(), Err(mpsc::TryRecvError::Empty));

  let Ok(_) = pressed(&mut state, &rows, Keysym::_2);
  let Ok(_) = pressed(&mut state, &rows, Keysym::Return);
  assert_eq!(heard.try_recv(), Ok("12".to_string()));
  assert_eq!(driving(&state), Ok(Driving::Panel));

  Ok(())
}

#[test]
fn the_arrows_step_back_into_what_was_typed() -> Result<(), Failure> {
  let (said, _now) = answered(
    "",
    &[
      Keysym::parenleft,
      Keysym::parenright,
      Keysym::Left,
      Keysym::x,
    ],
  )?;

  assert_eq!(said, "(x)");

  Ok(())
}

#[test]
fn a_question_can_start_out_holding_what_is_there_already() -> Result<(), Failure> {
  let (said, _now) = answered(
    "milk",
    &[Keysym::Home, Keysym::space, Keysym::End, Keysym::BackSpace],
  )?;

  assert_eq!(said, " mil", "the caret starts after what the line holds");

  Ok(())
}

fn asked(
  ask: impl Fn(&dyn crate::page::Showing) + Send + Sync + 'static,
) -> Result<(State, Vec<Row>), Failure> {
  let Ok(does) = Handler::and_stay(ask);
  let Ok(row) = Row::new("Home", Aside(""), does);
  let rows = vec![row];
  let Ok(page) = Page::new("Wi-Fi", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_up) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

  for key in [Keysym::a, Keysym::b] {
    let Ok(_typed) = pressed(&mut state, &rows, key);
  }

  Ok((state, rows))
}

fn line(state: &State) -> Result<String, Never> {
  let Ok((said, _before, _filled)) = surface::in_the_line(state);

  Ok(said)
}

#[test]
fn a_password_shows_its_letters_when_asked_and_hides_them_again() -> Result<(), Failure> {
  let (mut state, rows) = asked(|showing| {
    let Ok(answer) = empty_answer();
    showing.ask("Password for Home", answer);
  })?;
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let dots = crate::marks::HIDDEN.repeat(2);

  assert_eq!(
    line(&state),
    Ok(dots.clone()),
    "a password is drawn as dots"
  );

  let Ok(_shown) = pressed(&mut state, &rows, Keysym::F18);

  assert_eq!(line(&state), Ok("ab".to_string()), "y shows what was typed");

  let reveal = landing(&state, &card, Lands::Reveal)?;
  let Ok(_hidden) = surface::tapped(&mut state, Some(Lands::Reveal), reveal.panel.at, &card);

  assert_eq!(
    line(&state),
    Ok(dots),
    "a thumb on the button hides it again"
  );

  let Ok(panelled) = drawn(&state, &card, &wearing);

  assert_eq!(
    driving(&state),
    Ok(Driving::Question),
    "showing it does not answer the question"
  );
  assert!(
    panelled
      .touching
      .iter()
      .any(|touching| touching.lands == Lands::Reveal),
    "the button is still there to show it again"
  );

  Ok(())
}

#[test]
fn password_masks_and_the_caret_count_graphemes() -> Result<(), Failure> {
  let (mut state, _rows) = asked(|showing| {
    let Ok(answer) = empty_answer();
    showing.ask("Password", answer);
  })?;
  let Ok(mut typed) = TextField::holding("e\u{301}👩‍👩‍👧‍👦");
  let Ok(_moved) = typed.moved_to(1);
  let prompt = state
    .asking
    .as_mut()
    .ok_or_else(|| std::io::Error::other("question missing"))?;
  prompt.typed = typed;

  let Ok((said, before, _filled)) = surface::in_the_line(&state);

  assert_eq!(said, crate::marks::HIDDEN.repeat(2));
  assert_eq!(before, crate::marks::HIDDEN);

  Ok(())
}

#[test]
fn a_question_that_is_not_a_password_has_nothing_to_show() -> Result<(), Failure> {
  let (mut state, rows) = asked(|showing| {
    let Ok(answer) = empty_answer();
    showing.ask_aloud("What should it be called", crate::page::Initial(""), answer)
  })?;
  let wearing = sample_palette()?;
  let Ok(card) = card();

  let Ok(_pressed) = pressed(&mut state, &rows, Keysym::F18);
  let Ok(panelled) = drawn(&state, &card, &wearing);

  assert_eq!(line(&state), Ok("ab".to_string()), "y does not hide a name");
  assert!(
    !panelled
      .touching
      .iter()
      .any(|touching| touching.lands == Lands::Reveal),
    "no button offers to"
  );

  Ok(())
}

#[test]
fn a_question_standing_over_the_list_is_what_is_drawn() -> Result<(), Failure> {
  let Ok(ferry) = said_row("Ferry.jpg");
  let Ok(page) = Page::new("Files", Rows::Fixed(vec![ferry]));
  let wearing = sample_palette()?;
  let Ok(card) = card();
  let mut state = state_of(vec![page])?;

  state.sure = Some(surface::Sure {
    question: "Throw away".to_string(),
    about: "Ferry.jpg".to_string(),
    answers: vec![crate::marks::CANCEL.to_string(), "Throw Away".to_string()],
    at: 1,
    then: surface::Confirmed::Run(Box::new(|_showing, _which| {})),
  });

  let Ok(panelled) = drawn(&state, &card, &wearing);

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
    said.contains(&"Throw away".to_string()),
    "the question: {said:?}"
  );
  assert!(
    said.contains(&"Ferry.jpg".to_string()),
    "what it is about: {said:?}"
  );
  assert!(
    said.contains(&crate::marks::CANCEL.to_string()),
    "the way out: {said:?}"
  );
  assert!(
    !said.contains(&"Ferry.jpg".to_string().repeat(2)),
    "the rows under it are not drawn as well"
  );
  assert_eq!(
    panelled
      .touching
      .iter()
      .reject(|touching| !matches!(touching.lands, Lands::Answer(_)))
      .count(),
    2,
    "both answers can be pressed by a thumb"
  );

  Ok(())
}
