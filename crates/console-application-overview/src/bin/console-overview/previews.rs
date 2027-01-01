//! One ordered capture, one reply and at most one follow-up. Every successful
//! opening requests a refresh, even if the new desktop is empty. Publish::Latest
//! then suppresses the previous opening's reply. Closing never waits for it.
use console_core_iteration::reject::*;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

use console_application_overview::{
  CachedMetrics, Choosing, Overview, PlaceId, Scene, compose, pictures,
};
use console_core_color::palette::Wearing;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_state_machine::refresh::{
  Effect, Policy, Publish, ReadId, ReadIds, Refresh, Request, State,
};
use console_core_state_machine::{MultiEffectMachine, Service};
use console_operating_system::{latch, run_shared};
use console_operating_system_workers::{HostWorkers, LatestValue, WorkerStopped};
use console_panel_user_interface::ui::painting::Frame;
use console_panel_user_interface::ui::shapes::Pixels;
use console_panel_user_interface::ui::surface::{Surface, standing::PreparedFrame};

use super::{Showing, Touch};

const WIDEST: u32 = 480;
type Reader = Refresh<Answer>;

const POLICY: Policy = Policy {
  publish: Publish::Latest,
  reading: &[Service::Compositor, Service::Compute],
  publishing: &[Service::Display],
};

struct Task {
  laid: Box<Overview>,
  front: Option<PlaceId>,
  frame: Frame,
}

enum Answer {
  Unavailable,
  Ready {
    task: Task,
    pictures: BTreeMap<String, Pixels>,
    painted: PreparedFrame,
  },
}

fn geometry(surface: &Surface) -> Result<Option<Frame>, Never> {
  let Ok(logical) = surface.logical();
  let Ok(scale) = surface.scale();
  Ok(logical.map(|points| {
    let Ok(device) = scale.device(points);
    Frame { points, device }
  }))
}

impl Task {
  fn requested(showing: &Showing, surface: &Surface) -> Result<Option<Self>, Never> {
    let Ok(current) = geometry(surface);
    Ok(match (showing, current) {
      (Showing::Open { laid, front, .. }, Some(frame)) => laid
        .cards
        .iter()
        .any(|card| !card.tiles.is_empty())
        .then(|| Self {
          laid: laid.clone(),
          front: *front,
          frame,
        }),
      (Showing::Edge { .. }, _) | (_, None) => None,
    })
  }

  fn prepare(self, wearing: &Wearing, metrics: &CachedMetrics) -> Result<Answer, Never> {
    let taken = match pictures::take(WIDEST) {
      Ok(taken) => taken,
      Err(fault) => {
        console_core_logging::warn!("overview capture: {fault}");
        return Ok(Answer::Unavailable);
      }
    };
    let pictures: BTreeMap<_, _> = taken
      .into_iter()
      .reject(|one| {
        !self
          .laid
          .cards
          .iter()
          .flat_map(|card| &card.tiles)
          .any(|tile| tile.address == one.address)
      })
      .map(|one| (one.address, one.pixels))
      .collect();

    match Equality::from(pictures.is_empty()) {
      Equality::Equal => return Ok(Answer::Unavailable),
      Equality::Unequal => {}
    }

    self.paint(wearing, metrics, pictures)
  }

  fn paint(
    self,
    wearing: &Wearing,
    metrics: &CachedMetrics,
    pictures: BTreeMap<String, Pixels>,
  ) -> Result<Answer, Never> {
    let scene = Scene {
      overview: &self.laid,
      front: self.front,
      pictures: &pictures,
      wearing,
      held: None,
      landing: None,
      resizing: None,
      chosen: None,
    };
    let Ok(shapes) = compose(&scene, metrics);
    let prepared = PreparedFrame::try_paint(self.frame.device, |target| {
      shapes
        .paint(target, self.frame, console_core_geometry::Point::default())
        .map_err(io::Error::other)
    });

    match prepared {
      Ok(painted) => Ok(Answer::Ready {
        task: self,
        pictures,
        painted,
      }),
      Err(fault) => {
        console_core_logging::warn!("painting previews: {fault}");
        Ok(Answer::Unavailable)
      }
    }
  }
}

impl Answer {
  fn publish(
    self,
    showing: &mut Showing,
    frame: Option<Frame>,
  ) -> Result<Option<PreparedFrame>, Never> {
    let (task, ready, painted) = match self {
      Answer::Unavailable => return Ok(None),
      Answer::Ready {
        task,
        pictures,
        painted,
      } => (task, pictures, painted),
    };

    task.apply(showing, frame, ready, painted)
  }
}

impl Task {
  fn apply(
    self,
    showing: &mut Showing,
    frame: Option<Frame>,
    ready: BTreeMap<String, Pixels>,
    painted: PreparedFrame,
  ) -> Result<Option<PreparedFrame>, Never> {
    match showing {
      Showing::Edge { .. } => Ok(None),
      Showing::Open {
        laid,
        front,
        pictures,
        touch,
        choosing,
      } => {
        let same = (&(*laid), &(*front), &frame) == (&self.laid, &self.front, &Some(self.frame));

        match Equality::from(same) {
          Equality::Unequal => return Ok(None),
          Equality::Equal => *pictures = ready,
        }

        Self::publish_for_open(painted, touch, choosing)
      }
    }
  }

  fn publish_for_open(
    painted: PreparedFrame,
    touch: &mut Touch,
    choosing: &mut Box<Choosing>,
  ) -> Result<Option<PreparedFrame>, Never> {
    Ok(match (touch, choosing.as_ref()) {
      (Touch::Lifted | Touch::Pressed { .. }, Choosing::Untouched) => Some(painted),
      (Touch::Dragging(_) | Touch::Resizing { .. }, _)
      | (_, Choosing::Window(_) | Choosing::Carrying(_)) => None,
    })
  }
}

pub(super) struct Previews {
  reader: State,
  ids: ReadIds,
  worker: LatestValue<(ReadId, Task)>,
  replies: Receiver<(ReadId, Answer)>,
  pub(super) wake: OwnedFd,
}

fn signal_ready(wake: &std::fs::File) -> Result<(), Never> {
  match run_shared(latch::signal(), wake) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("waking overview: {fault}"),
  }

  Ok(())
}

impl Previews {
  pub(super) fn start(wearing: Wearing) -> io::Result<Self> {
    let pipe = latch::LocalWakeups::run(latch::pipe())?;
    let (send, replies) = sync_channel(1);
    let metrics = CachedMetrics::default();
    let worker = HostWorkers::run(LatestValue::start(
      "overview previews".to_owned(),
      move |(id, task): (ReadId, Task)| {
        let Ok(result) = task.prepare(&wearing, &metrics);

        match send.try_send((id, result)) {
          Ok(()) => {
            let Ok(()) = signal_ready(&pipe.saying);
          }
          Err(fault) => console_core_logging::debug!("delivering previews: {fault}"),
        }

        Ok(())
      },
    ))?;
    let Ok(initial) = Reader::initial_transition(&POLICY, None);
    Ok(Self {
      reader: initial.state,
      ids: ReadIds::default(),
      worker,
      replies,
      wake: pipe.waiting,
    })
  }

  pub(super) fn opened(&mut self, showing: &mut Showing, surface: &Surface) -> Result<(), Never> {
    let Ok(request) = self.ids.request();
    let Ok(_read) = self.advance(request, showing, surface);
    Ok(())
  }

  pub(super) fn receive(
    &mut self,
    showing: &mut Showing,
    surface: &Surface,
  ) -> Result<Option<PreparedFrame>, WorkerStopped> {
    let Ok(()) = latch::LocalWakeups::run(latch::drain(&self.wake));

    match self.replies.try_recv() {
      Ok((id, answer)) => {
        let Ok(frame) = self.advance(Request::Completed(id, answer), showing, surface);
        Ok(frame)
      }
      Err(TryRecvError::Empty) => Ok(None),
      Err(TryRecvError::Disconnected) => Err(WorkerStopped),
    }
  }

  fn advance(
    &mut self,
    request: Request<Answer>,
    showing: &mut Showing,
    surface: &Surface,
  ) -> Result<Option<PreparedFrame>, Never> {
    let Ok(turn) = Reader::transition(self.reader, request);
    self.reader = turn.state;

    for effect in turn.effects {
      match effect {
        Effect::Read(id, _) => {
          let Ok(()) = self.advance_for_effect(id, showing, surface);
        }
        Effect::Publish(_, answer) => {
          let Ok(frame) = geometry(surface);
          return answer.publish(showing, frame);
        }
      }
    }

    Ok(None)
  }

  fn advance_for_effect(
    &mut self,
    id: ReadId,
    showing: &mut Showing,
    surface: &Surface,
  ) -> Result<(), Never> {
    let Ok(task) = Task::requested(showing, surface);
    let submitted = match task {
      Some(work) => self.worker.submit((id, work)),
      None => Err(WorkerStopped),
    };

    match submitted {
      Ok(()) => {}
      Err(WorkerStopped) => {
        let Ok(rejected) = Reader::transition(self.reader, Request::Rejected(id));
        self.reader = rejected.state;
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::{Point, Size};
  use console_application_overview::{Dragged, Stroke, overview};

  #[test]
  fn reopening_discards_the_in_flight_answer_and_coalesces_new_reads() {
    let Ok(start) = Reader::initial_transition(&POLICY, None);
    let Ok(first) = Reader::transition(start.state, Request::Refresh(ReadId(1)));
    assert!(matches!(
      first.effects.as_slice(),
      [Effect::Read(ReadId(1), _)]
    ));
    let Ok(second) = Reader::transition(first.state, Request::Refresh(ReadId(2)));
    let Ok(third) = Reader::transition(second.state, Request::Refresh(ReadId(3)));
    assert!(matches!(
      (second.effects.len(), third.effects.len()),
      (0, 0)
    ));
    let Ok(old) = Reader::transition(
      third.state,
      Request::Completed(ReadId(1), Answer::Unavailable),
    );
    assert!(matches!(
      old.effects.as_slice(),
      [Effect::Read(ReadId(3), _)]
    ));
    let Ok(rejected) = Reader::transition(old.state, Request::Rejected(ReadId(3)));
    let Ok(retry) = Reader::transition(rejected.state, Request::Refresh(ReadId(4)));
    assert!(matches!(
      retry.effects.as_slice(),
      [Effect::Read(ReadId(4), _)]
    ));
  }

  #[test]
  fn a_completed_frame_cannot_cover_a_drag_or_a_different_surface() -> io::Result<()> {
    let size = Size {
      width: 800,
      height: 480,
    };
    let frame = Frame {
      device: size,
      points: size,
    };
    let Ok(laid) = overview(&[], size);
    let answer = || -> io::Result<Answer> {
      let painted = PreparedFrame::paint(size, |_| Ok(()))?;
      Ok(Answer::Ready {
        task: Task {
          laid: Box::new(laid.clone()),
          front: None,
          frame,
        },
        pictures: BTreeMap::new(),
        painted,
      })
    };
    let opened = |touch| Showing::Open {
      laid: Box::new(laid.clone()),
      front: None,
      touch,
      choosing: Box::new(Choosing::Untouched),
      pictures: BTreeMap::new(),
    };
    let finger = Point { x: 100.0, y: 120.0 };
    let held = Dragged {
      address: "held".to_owned(),
      frame: laid.close,
      stroke: Stroke {
        from: finger,
        at: finger,
      },
    };
    let dragging_answer = answer()?;
    let Ok(dragging) = dragging_answer.publish(&mut opened(Touch::Dragging(held)), Some(frame));
    let resized_answer = answer()?;
    let Ok(resized) = resized_answer.publish(&mut opened(Touch::Lifted), None);
    let hidden_answer = answer()?;
    let Ok(hidden) = hidden_answer.publish(&mut Showing::default(), Some(frame));
    let idle_answer = answer()?;
    let Ok(idle) = idle_answer.publish(&mut opened(Touch::Lifted), Some(frame));
    assert!(matches!((&dragging, &resized, &hidden), (None, None, None)));
    assert!(idle.is_some());
    Ok(())
  }
}
