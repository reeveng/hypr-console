//! Debounce a slider, serialize display writes and skip already applied levels.
//! The parent routes decisions inline. Only the final write reaches the driver.

use console_core_state_machine::confirmed::{self, Confirmed, Outcome};
use console_core_state_machine::deadline::{self, Deadline};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::latest::{self, Latest};
use console_core_state_machine::{EffectDependencies, Never, Service, SingleEffectMachine};

#[derive(Debug, PartialEq, Eq)]
struct Level(u8);

impl EffectDependencies for Level {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Display])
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
    Some(Tagged {
      id,
      value: Level(level),
    })
  };

  let Ok(first) = slider.edit(1, 10, 20);
  assert_eq!(first, None);
  let Ok(replacement) = slider.edit(2, 15, 30);
  assert_eq!(replacement, None);
  let Ok(early) = slider.poll(10);
  assert_eq!(early, None);
  let Ok(due) = slider.poll(15);
  assert_eq!(due, write(2, 30));

  for (id, at, level) in [(3, 25, 40), (4, 35, 30)] {
    let Ok(armed) = slider.edit(id, at, level);
    assert_eq!(armed, None);
    let Ok(queued) = slider.poll(at);
    assert_eq!(queued, None);
  }

  let Ok(applied) = slider.finished(2, Outcome::Applied);
  assert_eq!(applied, None);
  assert_eq!(slider.worker, latest::State::Idle);
  assert_eq!(slider.display, confirmed::State::Current(30));

  let Ok(changed) = slider.edit(5, 50, 40);
  assert_eq!(changed, None);
  let Ok(next) = slider.poll(50);
  assert_eq!(next, write(5, 40));
  let Ok(repeated) = slider.edit(6, 60, 40);
  assert_eq!(repeated, None);
  let Ok(pending) = slider.poll(60);
  assert_eq!(pending, None);
  let Ok(retry) = slider.finished(5, Outcome::Rejected);
  assert_eq!(retry, write(6, 40));
  let Ok(late) = slider.finished(5, Outcome::Applied);
  assert_eq!(late, None);
  let Ok(finished) = slider.finished(6, Outcome::Applied);
  assert_eq!(finished, None);
  assert_eq!(slider.display, confirmed::State::Current(40));
}
