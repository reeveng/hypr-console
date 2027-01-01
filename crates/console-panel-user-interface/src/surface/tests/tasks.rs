use console_device_external_programs::ExternalCommand as _;
use super::listing::TestReader;
use super::*;
use crate::surface;

#[test]
fn touching_a_command_row_carries_its_words_out_of_the_panel() -> Result<(), Failure> {
  let words = vec![String::from("viewer"), String::from("a file")];
  let Ok(row) = Row::new("Open", Aside(""), Handler::Run(words.clone()));
  let Ok(page) = Page::new("Files", Rows::Fixed(vec![row]));
  let mut state = state_of(vec![page])?;
  let Ok(card) = card();

  let Ok(outcome) = surface::tapped(
    &mut state,
    Some(Lands::Row(0)),
    surface::Point::default(),
    &card,
  );
  assert_eq!(outcome, ActionOutcome::Close);
  let mut dependency = ();
  let Ok(work) = state.model.dismiss(&mut dependency, |_| Ok(()));
  assert!(matches!(work, Some(surface::AfterClose::Command(arguments)) if arguments == words));

  Ok(())
}

#[test]
#[ignore = "opt-in Criterion benchmark of panel launch acceptance"]
fn benchmark_panel_launch_acceptance() -> Result<(), Failure> {
  use std::hint::black_box;

  let Ok(handler) = Handler::run(&["viewer", "a file"]);
  let Ok(row) = Row::new("Open", Aside(""), handler);
  let rows = vec![row];
  let Ok(page) = Page::new("Files", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;
  state.at = Some(0);
  let mut dependency = ();
  let mut criterion = criterion::Criterion::default().without_plots();
  let _elapsed = criterion.bench_function("panel_launch_acceptance", |bench| {
    bench.iter(|| {
      let Ok(outcome) = pressed(black_box(&mut state), &rows, Keysym::Return);
      let Ok(work) = state.model.dismiss(&mut dependency, |_| Ok(()));
      black_box((outcome, work))
    });
  });

  Ok(())
}

pub(super) struct Door {
  path: PathBuf,
  room: console_operating_system_atomic_writes::filesystem::TemporaryPath,
}

pub(super) fn fixture_room(
  directory: PathBuf,
) -> Result<console_operating_system_atomic_writes::filesystem::TemporaryPath, Never> {
  console_operating_system_atomic_writes::filesystem::TemporaryPath::directory(directory, |room, fault| {
    console_core_logging::warn!("could not remove panel fixture {}: {fault}", room.display())
  })
}

fn wait_for_tasks(
  tasks: &console_core_concurrency_actors::Actor<crate::tasks::Tasks>,
) -> Result<console_operating_system_waiting::Outcome, Never> {
  let Ok(patience) = console_operating_system_waiting::Schedule::of(Duration::from_secs(10));
  let Ok(ended) =
    console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until(patience, || {
      let Ok(running) = crate::tasks::running_now(tasks);

      Ok(match running.started.len() {
        0 => console_operating_system_waiting::Ready::Yes,
        1.. => console_operating_system_waiting::Ready::NotYet,
      })
    }));
  Ok(ended)
}

fn wait_for_exit_notification(
  waking: &crate::frames::WakeReceiver,
) -> Result<console_operating_system_waiting::Outcome, Never> {
  let Ok(patience) = console_operating_system_waiting::Schedule::of(Duration::from_secs(10));
  let Ok(told) = console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until(patience, || {
    let Ok(woken) = waking.state();

    Ok(match woken.rows {
      crate::frames::FrameReceived::Yes => console_operating_system_waiting::Ready::Yes,
      crate::frames::FrameReceived::No => console_operating_system_waiting::Ready::NotYet,
    })
  }));

  Ok(told)
}

pub(super) fn ended_quietly(
  door: Door,
  tasks: &console_core_concurrency_actors::Actor<crate::tasks::Tasks>,
  waking: &crate::frames::WakeReceiver,
) -> Result<(), Failure> {
  let Ok(mut launch) = console_device_external_programs::Program::Sh.command();
  launch.args(["-c", ": > \"$1\"", "sh"]).arg(&door.path);
  let opening = console_operating_system::Effect::run(
    console_operating_system::program_lifetime::alongside(),
    &mut launch,
  )?;
  let Ok(ended) = wait_for_tasks(tasks);
  drop(opening);

  match ended {
    console_operating_system_waiting::Outcome::Happened => {}
    console_operating_system_waiting::Outcome::RanOut => {
      return Err(Failure::from("the panel task stayed at the fixture FIFO"));
    }
  }

  let Ok(told) = wait_for_exit_notification(waking);
  let Ok(()) = LocalFiles::run(door.room.cleanup());

  match told {
    console_operating_system_waiting::Outcome::Happened => Ok(()),
    console_operating_system_waiting::Outcome::RanOut => Err(Failure::from(
      "the panel was not notified when the fixture task exited",
    )),
  }
}

fn a_door_held_shut(named: &str) -> Result<Door, Box<dyn std::error::Error>> {
  let room = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(named),
  )?;
  let Ok(owner) = fixture_room(room);
  let door = Door {
    path: owner.join("held"),
    room: owner,
  };
  let Ok(mut making) = console_device_external_programs::Program::Sh.command();
  let made = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    making.args(["-c", "mkfifo \"$1\"", "sh"]).arg(&door.path),
  )?;

  match (made).code() {
    ::core::option::Option::Some(0) => Ok(door),
    ::core::option::Option::Some(_) | ::core::option::Option::None => {
      Err(Failure::from(format!("no fifo at {}", door.path.display())))
    }
  }
}

fn waiting_at(
  door: &std::path::Path,
  word: &str,
) -> Result<console_program_contract::Command, Failure> {
  let at = door.to_str().ok_or("the fixture door path must be UTF-8")?;

  let Ok(command) = console_program_contract::Command::external(
    console_device_external_programs::Program::Sh,
    &["-c", "cat \"$1\" >/dev/null", "sh", at, word],
  );

  Ok(command)
}

fn pairing_row(
  names: &console_program_contract::Command,
  runs: &console_program_contract::Command,
) -> Result<Row, Never> {
  let running = runs.clone();
  let Ok(does) = Handler::and_stay(move |showing| {
    let Ok(task) = crate::tasks::Task::of(running.clone());

    showing.run(task);
  });
  let Ok(row) = Row::new("Pair", Aside(""), does);

  row.while_running(names, "Pairing")
}

fn pairing_fixture() -> Result<(crate::frames::WakeReceiver, Door, State), Failure> {
  let waking = crate::frames::WakeReceiver::open()?;
  let door = a_door_held_shut("progress-during-row-read")?;
  let named = waiting_at(&door.path, "row")?;
  let pairing = waiting_at(&door.path, "process")?;
  let Ok(row) = pairing_row(&named, &pairing);
  let catalogue = vec![row.clone()];
  let Ok(computed) = Rows::computed(move || catalogue.clone());
  let Ok(page) = Page::new("Bluetooth", computed);
  let state = state_of(vec![page])?;
  Ok((waking, door, state))
}

#[test]
fn an_active_task_row_updates_while_a_new_listing_is_still_pending() -> Result<(), Failure> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let (waking, door, mut state) = pairing_fixture()?;
  let Ok(mut reads) = surface::RowRefresh::new();
  let mut reader = TestReader::default();
  let mut dirty = surface::Dirty::No;
  let Ok(()) = reads.update(
    &mut state,
    &mut reader,
    &mut surface::Stale::Yes,
    &mut dirty,
  );
  let Ok(card) = card();
  let Ok(marks) = surface::measure_marks();
  let Ok(()) = state.measure_rows(&card, marks);
  let Ok(outcome) = surface::tapped(
    &mut state,
    Some(Lands::Row(0)),
    surface::Point::default(),
    &card,
  );
  assert_eq!(outcome, ActionOutcome::Stay);

  let Ok(started) = waking.state();
  assert_eq!(started.rows, crate::frames::FrameReceived::Yes);
  let Ok(()) = reads.update(&mut state, &mut reader, &mut surface::Stale::No, &mut dirty);
  assert_eq!(dirty, surface::Dirty::No);
  let Ok(pending) = reads.pending();
  assert!(pending.is_some());
  assert_eq!(state.refresh_task_rows(), Ok(surface::Dirty::Yes));
  assert!(matches!(
    state.row_layout,
    surface::LayoutCache::Measured { .. }
  ));
  let active_row = state.rows.first().ok_or("missing pairing row")?;
  assert_eq!(active_row.says, "Pairing");
  assert!(active_row.does.is_none());
  assert!(active_row.more.is_some());
  let wearing = sample_palette()?;
  let Ok(active) = drawn(&state, &card, &wearing);
  let Ok(words) = visible_words(&active.shapes);
  assert!(words.contains(&"Pairing"));
  assert_eq!(state.refresh_task_rows(), Ok(surface::Dirty::No));

  ended_quietly(door, &state.tasks, &waking)?;
  assert_eq!(state.refresh_task_rows(), Ok(surface::Dirty::Yes));
  let ended_row = state.rows.first().ok_or("missing completed row")?;
  assert_eq!(ended_row.says, "Pair");
  assert!(ended_row.does.is_some());
  assert!(ended_row.more.is_none());
  let Ok(still_pending) = reads.pending();
  assert!(still_pending.is_some());

  Ok(())
}

#[test]
fn a_row_pressed_again_while_what_it_started_runs_starts_nothing()
-> Result<(), Box<dyn std::error::Error>> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let waking = crate::frames::WakeReceiver::open()?;
  check_waking(&waking)
}

#[cfg(test)]
fn check_waking(waking: &crate::frames::WakeReceiver) -> Result<(), Box<dyn std::error::Error>> {
  let door = a_door_held_shut("pressed-twice")?;
  let pairing = waiting_at(&door.path, "")?;
  let Ok(row) = pairing_row(&pairing, &pairing);
  let rows = vec![row];
  let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;
  let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
  let Ok(_again) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
  let Ok(running) = crate::tasks::running_now(&state.tasks);
  let started: Vec<_> = running
    .started
    .iter()
    .map(|started| (&started.command, &started.row))
    .collect();

  assert_eq!(
    started,
    vec![(&pairing, &pairing)],
    "a second press started a second pairing"
  );

  let Ok(shown) = crate::tasks::shown(rows, &running);
  let lit = shown.first().ok_or("no row")?;

  assert_eq!(
    (lit.says.as_str(), lit.aside.as_str(), lit.does.is_none()),
    ("Pairing", crate::page::YET, true)
  );

  ended_quietly(door, &state.tasks, waking)?;

  Ok(())
}

#[test]
fn a_row_in_progress_asks_whether_to_stop_and_stopping_ends_what_it_started()
-> Result<(), Box<dyn std::error::Error>> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let (waking, door, pairing) = task_fixture(("stopped-from-its-row", ""))?;
  let Ok(row) = pairing_row(&pairing, &pairing);
  let rows = vec![row];
  let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));
  let Ok(running) = crate::tasks::running_now(&state.tasks);
  let Ok(lit) = crate::tasks::shown(rows, &running);
  let Ok(_asked) = carried_out(&mut state, &lit, Outcome::Activate(0, Selection::Else));
  let asked = state
    .sure
    .as_ref()
    .map(|sure| (sure.question.clone(), sure.answers.clone()));

  assert_eq!(
    asked,
    Some((
      "Stop Pairing?".to_string(),
      vec![
        crate::marks::CANCEL.to_string(),
        crate::tasks::STOP.to_string()
      ]
    )),
    "the row in progress did not ask whether to stop"
  );

  let Ok(_outcome) = took(&mut state.model, &state.rows, 1);
  let Ok(stopped) = wait_for_tasks(&state.tasks);

  assert_eq!(
    stopped,
    console_operating_system_waiting::Outcome::Happened,
    "the pairing ran on behind a door nobody opened"
  );

  ended_quietly(door, &state.tasks, &waking)?;

  Ok(())
}

pub(super) fn task_fixture(
  (name, argument): (&str, &str),
) -> Result<
  (
    crate::frames::WakeReceiver,
    Door,
    console_program_contract::Command,
  ),
  Failure,
> {
  let waking = crate::frames::WakeReceiver::open()?;
  let door = a_door_held_shut(name)?;
  let command = waiting_at(&door.path, argument)?;
  Ok((waking, door, command))
}

#[test]
fn what_a_question_from_a_row_starts_is_that_row_in_progress()
-> Result<(), Box<dyn std::error::Error>> {
  let Ok(_turn) = crate::frames::serial_fixture();
  let (waking, door, plain) = task_fixture(("asked-from-a-row", ""))?;
  let typed = waiting_at(&door.path, "1234")?;
  let answering = typed.clone();
  let Ok(asks) = Handler::and_stay(move |showing| {
    let answering_2 = answering.clone();

    let Ok(answer) =
      crate::page::retained(move |confirmed: &dyn crate::page::Showing, _: &str| {
        let Ok(task) = crate::tasks::Task::of(answering_2.clone());
        confirmed.run(task);
      });

    showing.ask("PIN", answer);
  });
  let Ok(question) = Row::new("Pair", Aside(""), asks);
  let Ok(row) = question.while_running(&plain, "Pairing");
  let rows = vec![row];
  let Ok(page) = Page::new("Bluetooth", Rows::Fixed(rows.clone()));
  let mut state = state_of(vec![page])?;

  let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

  state.at = Some(0);

  let Ok(()) = submit_answer(&mut state.model, &state.rows);
  let Ok(running) = crate::tasks::running_now(&state.tasks);
  let Ok(shown) = crate::tasks::shown(rows, &running);
  let lit = shown.first().ok_or("no row")?;

  let started: Vec<_> = running
    .started
    .iter()
    .map(|started| (&started.command, &started.row))
    .collect();

  assert_eq!(started, vec![(&typed, &plain)]);
  assert_eq!(
    lit.progress(),
    Ok(crate::page::Progress::Running),
    "the row the PIN was typed for is not in progress"
  );

  ended_quietly(door, &state.tasks, &waking)?;

  Ok(())
}

#[test]
fn what_a_row_asks_for_while_it_runs_is_what_the_panel_does_next() -> Result<(), Failure> {
  let Ok(does) = Handler::and_stay(|showing| {
    showing.turn_to(1);
  });
  let Ok(row) = Row::new("Copy", Aside(""), does);
  let rows = vec![row];
  let Ok(here) = Page::new("Files", Rows::Fixed(rows.clone()));
  let Ok(there) = Page::new("Places", Rows::Fixed(Vec::new()));
  let mut state = state_of(vec![here, there])?;

  let Ok(_gone) = carried_out(&mut state, &rows, Outcome::Activate(0, Selection::Chose));

  assert_eq!(state.here, 1, "the row asked for the tab beside it");

  Ok(())
}
