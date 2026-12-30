//! An admission is durable and is not an attempt. A wake coalesces and does
//! not start work. Resume starts an attempt or joins the one already running.
//! Interrupt withdraws the running attempt and leaves every admission.
//! Restoring a process fails a running or stopping attempt and does not run
//! it again. A later wake cannot retry that attempt.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use core::cmp::Ordering;
use core::marker::PhantomData;

use console_core_number_conversion::index;

use crate::identity::Operation;
use crate::{EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admitted<T> {
  pub operation: Operation,
  pub body: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
  Asleep,
  Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity<T> {
  Idle,
  Running(Admitted<T>),
  Stopping(Admitted<T>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice<T> {
  Quiet,
  Accepted(Admitted<T>),
  Repeated(Admitted<T>),
  Mismatched(Admitted<T>),
  Full(Admitted<T>),
  Awake,
  Coalesced,
  Interrupted(Admitted<T>),
  Started(Admitted<T>),
  Joined(Admitted<T>),
  Finished(Operation),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event<T> {
  Admit(Admitted<T>),
  Wake,
  Interrupt,
  Resume,
  Finished(Operation),
  Stopped(Operation),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<T> {
  Run(Admitted<T>),
  Stop(Admitted<T>),
}

#[derive(Clone, Copy)]
pub struct State<T, const N: usize> {
  waiting: [Option<Admitted<T>>; N],
  occupied: u32,
  wake: Wake,
  activity: Activity<T>,
  notice: Notice<T>,
}

impl<T: Copy, const N: usize> State<T, N> {
  pub fn notice(&self) -> Result<Notice<T>, Never> {
    Ok(self.notice)
  }

  pub fn wake(&self) -> Result<Wake, Never> {
    Ok(self.wake)
  }

  pub fn activity(&self) -> Result<Activity<T>, Never> {
    Ok(self.activity)
  }

  pub fn next_admission(&self) -> Result<Option<Admitted<T>>, Never> {
    Ok(match self.waiting.first() {
      Some(record) => *record,
      None => None,
    })
  }
}

pub struct Inbox<T, const N: usize>(PhantomData<T>);

type Turn<T, const N: usize> = SingleTransition<State<T, N>, Action<T>>;

impl<T> EffectDependencies for Action<T> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Action::Run(_) | Action::Stop(_) => &[Service::WorkQueue],
    })
  }
}

#[doc = "Owner = Inbox retains the fixed admission queue and the worker owns the active attempt."]
#[doc = "Lifetime = 1 attempt from resume until completion, stop acknowledgement or process loss"]
#[doc = "Cost = 1 queue scan and at most one worker command per event, bounded by N entries"]
#[doc = "Failure = Full and conflicting admissions preserve existing records."]
#[doc = "Recovery = Restoration retains queued work and reports an interrupted attempt without replay."]
#[doc = "Late events = Only the matching operation in the expected activity can finish or stop."]
#[doc = "Authorize Initialize by inbox owner -> none"]
#[doc = "Authorize Admit by producer -> none"]
#[doc = "Authorize Wake by notifier -> none"]
#[doc = "Authorize Resume by scheduler -> Run"]
#[doc = "Authorize Interrupt by scheduler -> Stop"]
#[doc = "Authorize Finished by running worker -> none"]
#[doc = "Authorize Stopped by stopping worker -> none"]
impl<T: Copy + Eq, const N: usize> SingleEffectMachine for Inbox<T, N> {
  type Input = ();
  type State = State<T, N>;
  type Request = Event<T>;
  type Effect = Action<T>;

  fn initialize((): &(), previous: Option<Self::State>) -> Result<Turn<T, N>, Never> {
    match previous {
      None => {
        let Ok(state) = empty();

        stay(state)
      }
      Some(saved) => restore(saved),
    }
  }

  fn handle(state: Self::State, event: Self::Request) -> Result<Turn<T, N>, Never> {
    let Ok(class) = classify(event);

    match class {
      Class::Open(open) => apply_open(state, open),
      Class::End(end) => apply_end(state, end),
    }
  }
}

fn empty<T: Copy, const N: usize>() -> Result<State<T, N>, Never> {
  Ok(State {
    waiting: [None; N],
    occupied: 0,
    wake: Wake::Asleep,
    activity: Activity::Idle,
    notice: Notice::Quiet,
  })
}

fn stay<T, const N: usize>(state: State<T, N>) -> Result<Turn<T, N>, Never> {
  Ok(Turn {
    state,
    effect: None,
  })
}

fn restore<T: Copy, const N: usize>(mut state: State<T, N>) -> Result<Turn<T, N>, Never> {
  state.wake = Wake::Asleep;

  match state.activity {
    Activity::Idle => {
      state.notice = Notice::Quiet;
      stay(state)
    }
    Activity::Running(record) | Activity::Stopping(record) => {
      state.activity = Activity::Idle;
      state.notice = Notice::Interrupted(record);
      stay(state)
    }
  }
}

fn admit<T: Copy + Eq, const N: usize>(
  mut state: State<T, N>,
  record: Admitted<T>,
) -> Result<Turn<T, N>, Never> {
  let Ok(seen) = find(&state, record);

  match seen {
    Seen::Same => {
      state.notice = Notice::Repeated(record);
      stay(state)
    }
    Seen::Different => {
      state.notice = Notice::Mismatched(record);
      stay(state)
    }
    Seen::Absent => {
      let Ok(room) = enqueue(&mut state.waiting, state.occupied, record);

      match room {
        Room::Stored => {
          state.occupied = state.occupied.within_limits_add(1);
          state.notice = Notice::Accepted(record);
          stay(state)
        }
        Room::Full => {
          state.notice = Notice::Full(record);
          stay(state)
        }
      }
    }
  }
}

fn wake<T: Copy, const N: usize>(mut state: State<T, N>) -> Result<Turn<T, N>, Never> {
  match state.wake {
    Wake::Pending => state.notice = Notice::Coalesced,
    Wake::Asleep => {
      state.wake = Wake::Pending;
      state.notice = Notice::Awake;
    }
  }

  stay(state)
}

fn interrupt<T: Copy, const N: usize>(mut state: State<T, N>) -> Result<Turn<T, N>, Never> {
  state.wake = Wake::Asleep;

  match state.activity {
    Activity::Idle => {
      state.notice = Notice::Quiet;
      stay(state)
    }
    Activity::Stopping(record) => {
      state.notice = Notice::Interrupted(record);
      stay(state)
    }
    Activity::Running(record) => {
      state.activity = Activity::Stopping(record);
      state.notice = Notice::Interrupted(record);
      Ok(Turn {
        state,
        effect: Some(Action::Stop(record)),
      })
    }
  }
}

fn resume<T: Copy, const N: usize>(mut state: State<T, N>) -> Result<Turn<T, N>, Never> {
  match state.activity {
    Activity::Running(record) => {
      state.notice = Notice::Joined(record);
      stay(state)
    }
    Activity::Stopping(record) => {
      state.notice = Notice::Interrupted(record);
      stay(state)
    }
    Activity::Idle => {
      state.wake = Wake::Asleep;
      start(state)
    }
  }
}

fn start<T: Copy, const N: usize>(mut state: State<T, N>) -> Result<Turn<T, N>, Never> {
  let Ok((next, occupied)) = dequeue(&mut state.waiting, state.occupied);
  state.occupied = occupied;

  match next {
    None => {
      state.notice = Notice::Quiet;
      stay(state)
    }
    Some(record) => {
      state.activity = Activity::Running(record);
      state.notice = Notice::Started(record);
      Ok(Turn {
        state,
        effect: Some(Action::Run(record)),
      })
    }
  }
}

fn finished<T: Copy, const N: usize>(
  mut state: State<T, N>,
  operation: Operation,
) -> Result<Turn<T, N>, Never> {
  match state.activity {
    Activity::Running(record) => match Fit::from(record.operation == operation) {
      Fit::Same => {
        state.activity = Activity::Idle;
        state.notice = Notice::Finished(operation);
        stay(state)
      }
      Fit::Other => stay(state),
    },
    Activity::Idle | Activity::Stopping(_) => stay(state),
  }
}

fn stopped<T: Copy, const N: usize>(
  state: State<T, N>,
  operation: Operation,
) -> Result<Turn<T, N>, Never> {
  match state.activity {
    Activity::Stopping(record) => match Fit::from(record.operation == operation) {
      Fit::Same => keep_admission(state, record),
      Fit::Other => stay(state),
    },
    Activity::Idle | Activity::Running(_) => stay(state),
  }
}

fn keep_admission<T: Copy, const N: usize>(
  mut state: State<T, N>,
  record: Admitted<T>,
) -> Result<Turn<T, N>, Never> {
  let Ok(kept) = prepend(&mut state.waiting, state.occupied, record);
  state.activity = Activity::Idle;

  match kept {
    Room::Stored => {
      state.occupied = state.occupied.within_limits_add(1);
      state.notice = Notice::Interrupted(record);
      stay(state)
    }
    Room::Full => {
      state.notice = Notice::Full(record);
      stay(state)
    }
  }
}

#[derive(Clone, Copy)]
enum Seen {
  Absent,
  Same,
  Different,
}

#[derive(Clone, Copy)]
enum Room {
  Stored,
  Full,
}

#[derive(Clone, Copy)]
enum Fit {
  Same,
  Other,
}

impl From<bool> for Fit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Other,
    }
  }
}

fn find<T: Copy + Eq, const N: usize>(
  state: &State<T, N>,
  record: Admitted<T>,
) -> Result<Seen, Never> {
  let mut seen = match state.activity {
    Activity::Idle => Seen::Absent,
    Activity::Running(saved) | Activity::Stopping(saved) => {
      let Ok(compared) = compare(saved, record);

      compared
    }
  };

  for place in 0..state.occupied {
    let Ok(at) = index(place);
    let next = match state.waiting.get(at) {
      Some(Some(saved)) => {
        let Ok(compared) = compare(*saved, record);

        compared
      }
      Some(None) | None => Seen::Absent,
    };
    let Ok(combined) = combine(seen, next);
    seen = combined;
  }

  Ok(seen)
}

fn compare<T: Eq>(saved: Admitted<T>, record: Admitted<T>) -> Result<Seen, Never> {
  Ok(match Fit::from(saved.operation == record.operation) {
    Fit::Other => Seen::Absent,
    Fit::Same => match Fit::from(saved.body == record.body) {
      Fit::Same => Seen::Same,
      Fit::Other => Seen::Different,
    },
  })
}

fn combine(current: Seen, next: Seen) -> Result<Seen, Never> {
  Ok(match (current, next) {
    (Seen::Same, Seen::Absent | Seen::Same | Seen::Different)
    | (Seen::Absent | Seen::Different, Seen::Same) => Seen::Same,
    (Seen::Different, Seen::Absent | Seen::Different) | (Seen::Absent, Seen::Different) => {
      Seen::Different
    }
    (Seen::Absent, Seen::Absent) => Seen::Absent,
  })
}

fn prepend<T: Copy, const N: usize>(
  waiting: &mut [Option<Admitted<T>>; N],
  occupied: u32,
  record: Admitted<T>,
) -> Result<Room, Never> {
  let Ok(width) = width_of::<N>();

  match occupied.cmp(&width) {
    Ordering::Equal | Ordering::Greater => Ok(Room::Full),
    Ordering::Less => place_front(waiting, occupied, record),
  }
}

fn place_front<T: Copy, const N: usize>(
  waiting: &mut [Option<Admitted<T>>; N],
  occupied: u32,
  record: Admitted<T>,
) -> Result<Room, Never> {
  let Ok(()) = slide_back(waiting, occupied);

  match waiting.first_mut() {
    Some(slot) => {
      *slot = Some(record);
      Ok(Room::Stored)
    }
    None => Ok(Room::Full),
  }
}

fn width_of<const N: usize>() -> Result<u32, Never> {
  Ok(match u32::try_from(N) {
    Ok(width) => width,
    Err(_past_u32) => u32::MAX,
  })
}

fn slide_back<T: Copy, const N: usize>(
  waiting: &mut [Option<Admitted<T>>; N],
  occupied: u32,
) -> Result<(), Never> {
  for offset in 0..occupied {
    let place = occupied.within_limits_subtract(offset);
    let Ok(at) = index(place);
    let Ok(before) = index(place.within_limits_subtract(1));
    let moved = match waiting.get(before) {
      Some(slot) => *slot,
      None => None,
    };

    match waiting.get_mut(at) {
      Some(slot) => *slot = moved,
      None => {}
    }
  }

  Ok(())
}

fn enqueue<T: Copy, const N: usize>(
  waiting: &mut [Option<Admitted<T>>; N],
  occupied: u32,
  record: Admitted<T>,
) -> Result<Room, Never> {
  let Ok(at) = index(occupied);

  match waiting.get_mut(at) {
    Some(slot) => {
      *slot = Some(record);
      Ok(Room::Stored)
    }
    None => Ok(Room::Full),
  }
}

fn dequeue<T: Copy, const N: usize>(
  waiting: &mut [Option<Admitted<T>>; N],
  occupied: u32,
) -> Result<(Option<Admitted<T>>, u32), Never> {
  match occupied {
    0 => Ok((None, 0)),
    _ => shift(waiting, occupied),
  }
}

fn shift<T: Copy, const N: usize>(
  waiting: &mut [Option<Admitted<T>>; N],
  occupied: u32,
) -> Result<(Option<Admitted<T>>, u32), Never> {
  let taken = match waiting.first_mut() {
    Some(slot) => slot.take(),
    None => None,
  };
  let Ok(()) = slide(waiting, occupied);

  Ok((taken, occupied.within_limits_subtract(1)))
}

fn slide<T: Copy, const N: usize>(
  waiting: &mut [Option<Admitted<T>>; N],
  occupied: u32,
) -> Result<(), Never> {
  for place in 1..occupied {
    let Ok(at) = index(place);
    let moved = match waiting.get_mut(at) {
      Some(slot) => slot.take(),
      None => None,
    };
    let Ok(before) = index(place.within_limits_subtract(1));

    match waiting.get_mut(before) {
      Some(slot) => *slot = moved,
      None => {}
    }
  }

  Ok(())
}

enum Opening<T> {
  Admit(Admitted<T>),
  Wake,
  Interrupt,
  Resume,
}

enum End {
  Finished(Operation),
  Stopped(Operation),
}

enum Class<T> {
  Open(Opening<T>),
  End(End),
}

enum Closing {
  Finished,
  Stopped,
}

impl From<bool> for Closing {
  fn from(finished: bool) -> Self {
    match finished {
      true => Self::Finished,
      false => Self::Stopped,
    }
  }
}

fn classify<T: Copy>(event: Event<T>) -> Result<Class<T>, Never> {
  Ok(match event {
    Event::Admit(record) => Class::Open(Opening::Admit(record)),
    Event::Wake => Class::Open(Opening::Wake),
    Event::Interrupt => Class::Open(Opening::Interrupt),
    Event::Resume => Class::Open(Opening::Resume),
    Event::Finished(operation) | Event::Stopped(operation) => {
      let Ok(end) = ended(
        operation,
        Closing::from(matches!(event, Event::Finished(_))),
      );

      Class::End(end)
    }
  })
}

fn ended(operation: Operation, closing: Closing) -> Result<End, Never> {
  Ok(match closing {
    Closing::Finished => End::Finished(operation),
    Closing::Stopped => End::Stopped(operation),
  })
}

fn apply_open<T: Copy + Eq, const N: usize>(
  state: State<T, N>,
  open: Opening<T>,
) -> Result<Turn<T, N>, Never> {
  match open {
    Opening::Admit(record) => admit(state, record),
    Opening::Wake => wake(state),
    Opening::Interrupt => interrupt(state),
    Opening::Resume => resume(state),
  }
}

fn apply_end<T: Copy, const N: usize>(state: State<T, N>, end: End) -> Result<Turn<T, N>, Never> {
  match end {
    End::Finished(operation) => finished(state, operation),
    End::Stopped(operation) => stopped(state, operation),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const FIRST: Admitted<u8> = Admitted {
    operation: Operation(1),
    body: 4,
  };
  const OTHER_BODY: Admitted<u8> = Admitted {
    operation: Operation(1),
    body: 9,
  };
  const SECOND: Admitted<u8> = Admitted {
    operation: Operation(2),
    body: 5,
  };

  fn open<const N: usize>() -> Result<State<u8, N>, Never> {
    let Ok(turn) = Inbox::<u8, N>::initialize(&(), None);

    Ok(turn.state)
  }

  #[test]
  fn the_same_admission_is_not_a_second_record() {
    let Ok(accepted) = Inbox::<u8, 2>::handle(
      {
        let Ok(opened) = open();
        opened
      },
      Event::Admit(FIRST),
    );
    assert_eq!(accepted.effect, None);
    assert_eq!(accepted.state.notice(), Ok(Notice::Accepted(FIRST)));
    let Ok(repeated) = Inbox::<u8, 2>::handle(accepted.state, Event::Admit(FIRST));
    assert_eq!(repeated.state.notice(), Ok(Notice::Repeated(FIRST)));
    assert_eq!(repeated.state.next_admission(), Ok(Some(FIRST)));
    let Ok(mismatched) = Inbox::<u8, 2>::handle(repeated.state, Event::Admit(OTHER_BODY));
    assert_eq!(
      mismatched.state.notice(),
      Ok(Notice::Mismatched(OTHER_BODY))
    );
    assert_eq!(mismatched.state.next_admission(), Ok(Some(FIRST)));
    let Ok(second) = Inbox::<u8, 2>::handle(mismatched.state, Event::Admit(SECOND));
    let Ok(full) = Inbox::<u8, 2>::handle(
      second.state,
      Event::Admit(Admitted {
        operation: Operation(3),
        body: 1,
      }),
    );
    assert_eq!(
      full.state.notice(),
      Ok(Notice::Full(Admitted {
        operation: Operation(3),
        body: 1
      }))
    );
    assert_eq!(full.state.next_admission(), Ok(Some(FIRST)));
  }

  #[test]
  fn a_wake_coalesces_and_resume_is_what_runs() {
    let Ok(accepted) = Inbox::<u8, 2>::handle(
      {
        let Ok(opened) = open();
        opened
      },
      Event::Admit(FIRST),
    );
    let Ok(awake) = Inbox::<u8, 2>::handle(accepted.state, Event::Wake);
    assert_eq!(awake.effect, None);
    assert_eq!(awake.state.wake(), Ok(Wake::Pending));
    assert_eq!(awake.state.activity(), Ok(Activity::Idle));
    let Ok(again) = Inbox::<u8, 2>::handle(awake.state, Event::Wake);
    assert_eq!(again.state.notice(), Ok(Notice::Coalesced));
    assert_eq!(again.state.activity(), Ok(Activity::Idle));
    let Ok(started) = Inbox::<u8, 2>::handle(again.state, Event::Resume);
    assert_eq!(started.effect, Some(Action::Run(FIRST)));
    assert_eq!(started.state.activity(), Ok(Activity::Running(FIRST)));
    assert_eq!(started.state.wake(), Ok(Wake::Asleep));
    assert_eq!(started.state.next_admission(), Ok(None));
  }

  #[test]
  fn interrupt_keeps_the_admission() {
    let Ok(accepted) = Inbox::<u8, 2>::handle(
      {
        let Ok(opened) = open();
        opened
      },
      Event::Admit(FIRST),
    );
    let Ok(awake) = Inbox::<u8, 2>::handle(accepted.state, Event::Wake);
    let Ok(stopped) = Inbox::<u8, 2>::handle(awake.state, Event::Interrupt);
    assert_eq!(stopped.effect, None);
    assert_eq!(stopped.state.wake(), Ok(Wake::Asleep));
    assert_eq!(stopped.state.next_admission(), Ok(Some(FIRST)));
    let Ok(started) = Inbox::<u8, 2>::handle(stopped.state, Event::Resume);
    assert_eq!(started.effect, Some(Action::Run(FIRST)));
  }

  #[test]
  fn resume_joins_a_running_attempt_and_a_late_finish_loses_to_withdrawal() {
    let Ok(accepted) = Inbox::<u8, 2>::handle(
      {
        let Ok(opened) = open();
        opened
      },
      Event::Admit(FIRST),
    );
    let Ok(queued) = Inbox::<u8, 2>::handle(accepted.state, Event::Admit(SECOND));
    let Ok(started) = Inbox::<u8, 2>::handle(queued.state, Event::Resume);
    let Ok(joined) = Inbox::<u8, 2>::handle(started.state, Event::Resume);
    assert_eq!(joined.effect, None);
    assert_eq!(joined.state.notice(), Ok(Notice::Joined(FIRST)));
    assert_eq!(joined.state.activity(), Ok(Activity::Running(FIRST)));
    let Ok(withdrawing) = Inbox::<u8, 2>::handle(joined.state, Event::Interrupt);
    assert_eq!(withdrawing.effect, Some(Action::Stop(FIRST)));
    assert_eq!(withdrawing.state.activity(), Ok(Activity::Stopping(FIRST)));
    assert_eq!(withdrawing.state.next_admission(), Ok(Some(SECOND)));
    let Ok(late) = Inbox::<u8, 2>::handle(withdrawing.state, Event::Finished(FIRST.operation));
    assert_eq!(late.state.activity(), Ok(Activity::Stopping(FIRST)));
    assert_eq!(late.effect, None);
    let Ok(withdrawn) = Inbox::<u8, 2>::handle(late.state, Event::Stopped(FIRST.operation));
    assert_eq!(withdrawn.state.activity(), Ok(Activity::Idle));
    assert_eq!(withdrawn.state.notice(), Ok(Notice::Interrupted(FIRST)));
    let Ok(kept) = Inbox::<u8, 2>::handle(withdrawn.state, Event::Resume);
    assert_eq!(kept.effect, Some(Action::Run(FIRST)));
    let Ok(finished) = Inbox::<u8, 2>::handle(kept.state, Event::Finished(FIRST.operation));
    let Ok(next) = Inbox::<u8, 2>::handle(finished.state, Event::Resume);
    assert_eq!(next.effect, Some(Action::Run(SECOND)));
  }

  #[test]
  fn restoring_a_running_attempt_does_not_run_it_again() {
    let Ok(accepted) = Inbox::<u8, 2>::handle(
      {
        let Ok(opened) = open();
        opened
      },
      Event::Admit(FIRST),
    );
    let Ok(queued) = Inbox::<u8, 2>::handle(accepted.state, Event::Admit(SECOND));
    let Ok(started) = Inbox::<u8, 2>::handle(queued.state, Event::Resume);
    let Ok(restored) = Inbox::<u8, 2>::initialize(&(), Some(started.state));
    assert_eq!(restored.effect, None);
    assert_eq!(restored.state.activity(), Ok(Activity::Idle));
    assert_eq!(restored.state.notice(), Ok(Notice::Interrupted(FIRST)));
    assert_eq!(restored.state.wake(), Ok(Wake::Asleep));
    assert_eq!(restored.state.next_admission(), Ok(Some(SECOND)));
    let Ok(woken) = Inbox::<u8, 2>::handle(restored.state, Event::Wake);
    assert_eq!(woken.effect, None);
    assert_eq!(woken.state.activity(), Ok(Activity::Idle));
    let Ok(continued) = Inbox::<u8, 2>::handle(woken.state, Event::Resume);
    assert_eq!(continued.effect, Some(Action::Run(SECOND)));
  }
}
