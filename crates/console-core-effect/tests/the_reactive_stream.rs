//! One search, one bounded queue and a UI that can suspend between frames.

use console_core_effect::{
  portable::{Effect, Never},
  pull::{Pull, Take},
  queue::Refused,
  reactivity::{Derived, Generation, Rejection, Results, Stale, Tagged},
  sink::Demand,
  stream::{Failure, Stop, pump},
};

type Search = Results<u8, 2, &'static str>;
const FIRST: Generation = Generation(1);
const SECOND: Generation = Generation(2);

fn append(row: u8, view: &mut Vec<u8>) -> Result<Demand, Never> {
  view.push(row);
  Ok(Demand::More)
}

#[test]
fn the_next_frame_resumes_after_backpressure_and_reads_the_failure_once() {
  let Ok(mut source) = Search::new(FIRST);
  let mut view = Vec::new();
  let send = |value| Search::push(Tagged { id: FIRST, value });

  drop(send(0));
  assert_eq!(source.pull().run(&mut ()), Ok(Take::Pending));
  assert_eq!(send(1).zip(send(2)).run(&mut source), Ok(((), ())));
  assert_eq!(
    send(3).run(&mut source),
    Err(Rejection::Queue(Refused::Full(3)))
  );
  assert_eq!(
    pump(&mut source, &mut append, 1).run(&mut view),
    Ok(Stop::Budget)
  );
  assert_eq!(view, [1]);
  assert_eq!(send(3).run(&mut source), Ok(()));
  let offline = Tagged {
    id: FIRST,
    value: "offline",
  };
  assert_eq!(Search::fail(offline).run(&mut source), Ok(()));
  assert_eq!(Search::finish(FIRST).run(&mut source), Err(Stale));
  assert_eq!(
    send(4).run(&mut source),
    Err(Rejection::Queue(Refused::Closed(4)))
  );
  assert_eq!(
    pump(&mut source, &mut append, 4).run(&mut view),
    Err(Failure::Read("offline"))
  );
  assert_eq!(view, [1, 2, 3]);
  assert_eq!(
    pump(&mut source, &mut append, 1).run(&mut view),
    Ok(Stop::End)
  );
}

#[test]
fn replacement_and_revocation_retire_rows_and_ignore_late_replies() {
  let Ok(mut source) = Search::new(FIRST);
  let row = Tagged {
    id: FIRST,
    value: 1,
  };
  assert_eq!(Search::push(row).run(&mut source), Ok(()));
  assert_eq!(Search::replace(SECOND).run(&mut source), Ok(()));
  assert_eq!(Search::replace(FIRST).run(&mut source), Err(Stale));
  assert_eq!(Search::push(row).run(&mut source), Err(Rejection::Stale(1)));
  assert_eq!(Search::finish(FIRST).run(&mut source), Err(Stale));
  assert_eq!(Search::cancel(FIRST).run(&mut source), Err(Stale));
  assert_eq!(source.pull().run(&mut ()), Ok(Take::Pending));
  let next = Tagged {
    id: SECOND,
    value: 2,
  };
  assert_eq!(Search::push(next).run(&mut source), Ok(()));
  let failure = Tagged {
    id: SECOND,
    value: "unavailable",
  };
  assert_eq!(Search::fail(failure).run(&mut source), Ok(()));
  assert_eq!(Search::cancel(SECOND).run(&mut source), Ok(()));
  assert_eq!(Search::fail(failure).run(&mut source), Err(Stale));
  assert_eq!(source.pull().run(&mut ()), Ok(Take::End));
  assert_eq!(
    Search::push(next).run(&mut source),
    Err(Rejection::Queue(Refused::Closed(2)))
  );
  let third = Generation(3);
  assert_eq!(Search::replace(third).run(&mut source), Ok(()));
  assert_eq!(
    Search::push(Tagged {
      id: third,
      value: 3
    })
    .run(&mut source),
    Ok(())
  );
  assert_eq!(Search::finish(third).run(&mut source), Ok(()));
  assert_eq!(source.pull().run(&mut ()), Ok(Take::Item(3)));
  assert_eq!(source.pull().run(&mut ()), Ok(Take::End));
}

#[test]
fn derived_changes_survive_failed_writes_and_recheck_authority_on_equal_rows() {
  struct View {
    permission: Result<(), &'static str>,
    writable: Result<(), &'static str>,
    drawn: Vec<u8>,
  }

  let project = |(group, _row): (u8, u8), view: &mut View| {
    view.permission?;
    Ok(group)
  };
  let paint = |group, view: &mut View| {
    view.writable?;
    view.drawn.push(group);
    Ok(Demand::More)
  };
  let Ok(mut headings) = Derived::new(project, paint);
  let mut view = View {
    permission: Ok(()),
    writable: Err("busy"),
    drawn: Vec::new(),
  };
  let Ok(mut source) = Results::<(u8, u8), 6>::new(FIRST);

  for value in [(1, 1), (1, 2), (1, 3), (2, 4), (2, 5), (2, 6)] {
    assert_eq!(
      Results::push(Tagged { id: FIRST, value }).run(&mut source),
      Ok(())
    );
  }

  assert_eq!(
    pump(&mut source, &mut headings, 6).run(&mut view),
    Err(Failure::Write("busy"))
  );
  view.writable = Ok(());
  assert_eq!(
    pump(&mut source, &mut headings, 3).run(&mut view),
    Ok(Stop::Budget)
  );
  assert_eq!(view.drawn, [1, 2]);
  view.permission = Err("denied");
  assert_eq!(
    pump(&mut source, &mut headings, 1).run(&mut view),
    Err(Failure::Write("denied"))
  );
  let Ok(()) = Derived::invalidate().run(&mut headings);
  view.permission = Ok(());
  assert_eq!(
    pump(&mut source, &mut headings, 2).run(&mut view),
    Ok(Stop::Pending)
  );
  assert_eq!(view.drawn, [1, 2, 2]);
}
