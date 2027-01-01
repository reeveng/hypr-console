//! Debounce a slider, serialize display writes and skip already applied levels.
//! The parent routes decisions inline. Only the final write reaches the driver.

use console_core_state_machine::confirmed::{self, Confirmed, Outcome};
use console_core_state_machine::deadline::{self, Deadline};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::latest::{self, Latest};
use console_core_state_machine::{Never, SingleEffectMachine, effect_services};

#[derive(Debug, PartialEq, Eq)]
struct Level(u8);

effect_services! {
  Level {
    Self(_) => [Display],
  }
}

type Write = Tagged<u32, Level>;
type Worker = Latest<u32, Level, Outcome>;
type Display = Confirmed<u32, u8, Level>;

#[derive(Default)]
struct Slider {
  timer: Deadline<u64, Write>,
  worker: latest::State<u32, Level>,
  display: confirmed::State<u32, u8>,
}

impl Slider {
  fn edit(&mut self, id: u32, at: u64, level: u8) -> Result<Option<Write>, Never> {
    let work = Tagged {
      id,
      value: Level(level),
    };
    Deadline::apply_to(&mut self.timer, deadline::Request::Arm { at, work })
  }

  fn poll(&mut self, now: u64) -> Result<Option<Write>, Never> {
    let Ok(due) = Deadline::apply_to(&mut self.timer, deadline::Request::Poll(now));

    match due {
      Some(work) => self.dispatch(latest::Request::Submit(work)),
      None => Ok(None),
    }
  }

  fn finished(&mut self, id: u32, outcome: Outcome) -> Result<Option<Write>, Never> {
    let Ok(_acknowledged) = Display::apply_to(
      &mut self.display,
      confirmed::Request::Finished { id, outcome },
    );
    self.dispatch(latest::Request::Completed(Tagged { id, value: outcome }))
  }

  fn dispatch(
    &mut self,
    request: latest::Request<u32, Level, Outcome>,
  ) -> Result<Option<Write>, Never> {
    let Ok(next) = Worker::apply_to(&mut self.worker, request);
    let work = match next {
      Some(latest::Effect::Start(work)) => work,
      Some(latest::Effect::Ready(_)) | None => return Ok(None),
    };
    let id = work.id;
    let offer = confirmed::Request::Offer {
      key: work.value.0,
      work,
    };
    let Ok(write) = Display::apply_to(&mut self.display, offer);

    match write {
      Some(job) => Ok(Some(job)),
      None => {
        let Ok(_released) = Worker::apply_to(&mut self.worker, latest::Request::Rejected(id));
        Ok(None)
      }
    }
  }
}

#[test]
fn a_burst_during_a_write_rechecks_the_new_baseline() {
  let mut slider = Slider::default();
  let write = |id, level| {
    Ok(Some(Tagged {
      id,
      value: Level(level),
    }))
  };
  assert_eq!(slider.edit(1, 10, 20), Ok(None));
  assert_eq!(slider.edit(2, 15, 30), Ok(None));
  assert_eq!(slider.poll(10), Ok(None));
  assert_eq!(slider.poll(15), write(2, 30));
  assert_eq!(slider.edit(3, 25, 40), Ok(None));
  assert_eq!(slider.poll(25), Ok(None));
  assert_eq!(slider.edit(4, 35, 30), Ok(None));
  assert_eq!(slider.poll(35), Ok(None));
  assert_eq!(slider.finished(2, Outcome::Applied), Ok(None));
  assert_eq!(slider.worker, latest::State::Idle);
  assert_eq!(slider.display, confirmed::State::Current(30));

  assert_eq!(slider.edit(5, 50, 40), Ok(None));
  assert_eq!(slider.poll(50), write(5, 40));
  assert_eq!(slider.edit(6, 60, 40), Ok(None));
  assert_eq!(slider.poll(60), Ok(None));
  assert_eq!(slider.finished(5, Outcome::Rejected), write(6, 40));
  assert_eq!(slider.finished(5, Outcome::Applied), Ok(None));
  assert_eq!(slider.finished(6, Outcome::Applied), Ok(None));
  assert_eq!(slider.display, confirmed::State::Current(40));
}
