use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use console_concurrency::{LatestValue, WorkerStopped};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_draw_painting::text::FontCatalog;
use console_draw_surface::{
  Hover, PointerCursor, RepaintHover, Scale, Surface, SurfaceError, Visible,
};
use console_operating_system_linux::latch;
use console_status_bar::arrangement::Widget;
use console_status_bar::preferences::Preferences;
use console_status_bar::reading::StatusItem;
use console_status_bar::retained::{HoverFrame, Scene, Volume, VolumeTiles};
use console_status_bar::settings::SettingsTab;
use console_status_bar::showing::{
  BarAction, Filling, Fitting, HitRegion, Rendered, Slot, Wearing,
};
use console_status_bar::state::BarState;

use super::{Membership, host::WorkerServices, waking};

#[derive(Clone)]
struct Snapshot {
  held: BarState,
  preferences: Preferences,
  slots: Vec<(Widget, Slot)>,
  wearing: Wearing,
  fitting: Fitting,
  filling: Filling,
  room: Size<u32>,
  focus: Option<BarAction>,
  scale: Scale,
}

impl Snapshot {
  fn of(scene: Scene<'_>, scale: Scale) -> Result<Self, Never> {
    Ok(Self {
      held: scene.held.clone(),
      preferences: scene.preferences.clone(),
      slots: scene.slots.to_vec(),
      wearing: scene.wearing,
      fitting: scene.fitting,
      filling: scene.filling,
      room: scene.room,
      focus: scene.focus,
      scale,
    })
  }

  fn scene(&self) -> Result<Scene<'_>, Never> {
    Ok(Scene {
      held: &self.held,
      preferences: &self.preferences,
      slots: &self.slots,
      wearing: self.wearing,
      fitting: self.fitting,
      filling: self.filling,
      room: self.room,
      focus: self.focus,
    })
  }

  fn compare(&self, scene: Scene<'_>, scale: Scale) -> Result<SceneChange, Never> {
    let Ok(model) = compare_model(&self.held, scene.held);

    Ok(SceneChange::from(
      self.scale == scale
        && self.wearing == scene.wearing
        && self.room == scene.room
        && self.fitting == scene.fitting
        && self.filling == scene.filling
        && self.focus == scene.focus
        && &self.preferences == scene.preferences
        && self.slots == scene.slots
        && model == SceneChange::Same,
    ))
  }
}

#[derive(PartialEq, Eq)]
enum SceneChange {
  Same,
  Modified,
}

impl From<bool> for SceneChange {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Same,
      false => Self::Modified,
    }
  }
}

fn compare_model(before: &BarState, after: &BarState) -> Result<SceneChange, Never> {
  let readings = |(item, _): &&(StatusItem, _)| *item != StatusItem::Sound;
  let same = before.clock == after.clock
    && before.front == after.front
    && before.panels == after.panels
    && before.bell == after.bell
    && before.music == after.music
    && before.resources == after.resources
    && before.workspaces == after.workspaces
    && before
      .readings
      .iter()
      .filter(readings)
      .eq(after.readings.iter().filter(readings));

  Ok(SceneChange::from(same))
}

struct Task {
  generation: u64,
  scene: Box<Snapshot>,
  device: Size<u32>,
}

struct Preparation {
  job: Task,
  fonts: Option<FontCatalog>,
}

struct Answer {
  generation: u64,
  tiles: io::Result<Option<VolumeTiles>>,
}

enum State {
  BeforeFirstPreparation,
  Idle,
  Preparing { current: u64, pending: Option<Task> },
  Stopped,
}

enum Request {
  Invalidate(Task),
  Finished(Answer),
  Stopped,
}

enum Effect {
  Prepare { job: Task, fonts: WorkerFonts },
  Install(Answer),
}

enum WorkerFonts {
  Share,
  Reuse,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Prepare { .. } => &[Service::Compute],
      Self::Install(_) => &[],
    })
  }
}

impl SingleEffectMachine for State {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    _previous: Option<Self>,
  ) -> Result<SingleTransition<Self, Effect>, Never> {
    Ok(SingleTransition {
      state: Self::BeforeFirstPreparation,
      effect: None,
    })
  }

  fn handle(state: Self, request: Request) -> Result<SingleTransition<Self, Effect>, Never> {
    let (next, effect) = match (state, request) {
      (Self::BeforeFirstPreparation, Request::Invalidate(job)) => {
        let Ok(started) = starting(job, WorkerFonts::Share);
        started
      }
      (Self::Idle, Request::Invalidate(job)) => {
        let Ok(started) = starting(job, WorkerFonts::Reuse);
        started
      }
      (Self::Preparing { current, .. }, Request::Invalidate(job)) => (
        Self::Preparing {
          current,
          pending: Some(job),
        },
        None,
      ),
      (Self::Preparing { current, pending }, Request::Finished(answer)) => {
        match ((current == answer.generation).then_some(()), pending) {
          (Some(()), Some(job)) => {
            let Ok(started) = starting(job, WorkerFonts::Reuse);
            started
          }
          (Some(()), None) => (Self::Idle, Some(Effect::Install(answer))),
          (None, queued) => (
            Self::Preparing {
              current,
              pending: queued,
            },
            None,
          ),
        }
      }
      (Self::BeforeFirstPreparation, Request::Finished(_)) => {
        (Self::BeforeFirstPreparation, None)
      }
      (Self::Idle, Request::Finished(_)) => (Self::Idle, None),
      (Self::Stopped, _) | (_, Request::Stopped) => (Self::Stopped, None),
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

fn starting(job: Task, fonts: WorkerFonts) -> Result<(State, Option<Effect>), Never> {
  let state = State::Preparing {
    current: job.generation,
    pending: None,
  };

  Ok((state, Some(Effect::Prepare { job, fonts })))
}

struct Last {
  scene: Snapshot,
  drawn: Rendered,
  actions: Vec<BarAction>,
  hover: Hover<HitRegion>,
  hover_frame: Option<HoverFrame>,
  volume: Option<Volume>,
  tiles: Option<VolumeTiles>,
  path: Presentation,
}

#[derive(Clone, Copy)]
enum Presentation {
  Frame,
  WaitingForFrame,
  Tile,
}

impl Last {
  fn draw(
    &mut self,
    surface: &mut Surface,
    scene: Scene<'_>,
    volume: Option<Volume>,
  ) -> Result<(), SurfaceError> {
    let unchanged = match (self.volume, volume) {
      (Some(before), Some(after)) => (before == after).then_some(()),
      (None, None) => (self.scene.held.readings == scene.held.readings).then_some(()),
      (Some(_), None) | (None, Some(_)) => None,
    };
    let Ok(pointer) = surface.pointer_pixel();
    let Ok(target) = self.drawn.hit_at(pointer);
    let Ok(feedback) = self.hover.observe(target.copied());
    let over_sound = Membership::from(
      target.is_some_and(|hit| hit.action == BarAction::Settings(SettingsTab::Sound)),
    );
    let tiles = match over_sound {
      Membership::Included => None,
      Membership::Excluded => self.tiles.as_ref(),
    };

    match (feedback, unchanged, tiles, self.volume, volume) {
      (None, Some(()), _, _, _) => self.restart(surface)?,
      (Some(RepaintHover), Some(()), _, _, _) => match self.hover_frame.as_ref() {
        Some(frame) => {
          let visible = surface.perform(Surface::draw_retained(|retained, _| {
            frame.show(target.copied(), scene.wearing, retained)
          }))?;
          let Ok(path) = frame_visibility(surface, visible);
          self.path = path;
        }
        None => self.repaint(surface, scene, pointer)?,
      },
      (None, None, Some(volume_tiles), Some(_), Some(after)) => {
        let presented = present_volume(surface, self.path, volume_tiles, after)?;
        self.path = presented;
        self.hover_frame = None;
      }
      (Some(RepaintHover) | None, None, _, _, _) => {
        self.repaint(surface, scene, pointer)?;
      }
    }

    self.volume = volume;
    Ok(())
  }

  fn repaint(
    &mut self,
    surface: &mut Surface,
    scene: Scene<'_>,
    pointer: Option<Point<i32>>,
  ) -> Result<(), SurfaceError> {
    let Ok(drawn) = rendered(scene, pointer, &mut self.hover);
    let Ok(target) = self.hover.target();
    let (path, frame) = redraw(surface, &drawn, target, scene.wearing)?;
    self.path = path;
    self.hover_frame = frame;
    self.actions = drawn.touching.iter().map(|region| region.action).collect();
    self.drawn = drawn;
    self.scene.held.readings.clone_from(&scene.held.readings);

    Ok(())
  }

  fn restart(&mut self, surface: &mut Surface) -> Result<(), SurfaceError> {
    match self.path {
      Presentation::Tile | Presentation::Frame => {}
      Presentation::WaitingForFrame => {
        let visible = surface.perform(Surface::draw_retained(|_, _| Ok(())))?;
        let Ok(path) = frame_visibility(surface, visible);
        self.path = path;
      }
    }

    Ok(())
  }
}

fn rendered(
  scene: Scene<'_>,
  pointer: Option<Point<i32>>,
  hover: &mut Hover<HitRegion>,
) -> Result<Rendered, Never> {
  let Ok(drawn) = scene.render();
  let Ok(target) = drawn.hit_at(pointer);
  let Ok(_painted_in_this_frame) = hover.observe(target.copied());

  Ok(drawn)
}

fn present_volume(
  surface: &mut Surface,
  presentation: Presentation,
  tiles: &VolumeTiles,
  volume: Volume,
) -> Result<Presentation, SurfaceError> {
  let Ok(tile) = tiles.tile(volume);

  match (presentation, tile) {
    (Presentation::Frame | Presentation::Tile, Some((part, pixels))) => {
      let visible = surface.perform(Surface::draw_packed_layer(part, pixels))?;

      match visible {
        Visible::Yes => return Ok(Presentation::Tile),
        Visible::NotYet => {}
      }
    }
    (Presentation::WaitingForFrame, _) | (_, None) => {}
  }

  let visible = surface.perform(Surface::draw_retained(|retained, _| {
    tiles.update(volume, retained)
  }))?;
  let Ok(path) = frame_visibility(surface, visible);

  Ok(path)
}

fn frame_visibility(surface: &mut Surface, visible: Visible) -> Result<Presentation, Never> {
  Ok(match visible {
    Visible::Yes => {
      let Ok(()) = surface.perform(Surface::clear_layer());
      Presentation::Frame
    }
    Visible::NotYet => Presentation::WaitingForFrame,
  })
}

fn redraw(
  surface: &mut Surface,
  drawn: &Rendered,
  target: Option<HitRegion>,
  wearing: Wearing,
) -> Result<(Presentation, Option<HoverFrame>), SurfaceError> {
  let mut cached = None;
  let draw = Surface::draw_retained_with(|retained, size, cache: &mut Option<HoverFrame>| {
    let frame = HoverFrame::new(drawn, size)?;
    frame.show(target, wearing, retained)?;
    *cache = Some(frame);

    Ok(())
  });
  let visible = console_draw_surface::Effect::run(draw, &mut (surface, &mut cached))?;
  let Ok(path) = frame_visibility(surface, visible);

  Ok((path, cached))
}

pub(super) struct Painter {
  last: Option<Last>,
  generation: u64,
  state: State,
  worker: LatestValue<Preparation>,
  answers: Receiver<Answer>,
  wake: OwnedFd,
}

impl Painter {
  pub(super) fn start(services: &mut impl WorkerServices) -> io::Result<Self> {
    let pipe = console_operating_system_linux::Effect::run(latch::pipe(), services.wakeups())?;
    let (send, answers) = sync_channel(1);
    let painting = LatestValue::start("bar device pixels".to_owned(), move |work| {
      prepare(work, &send, &pipe.saying)
    });
    let worker = console_operating_system_linux::Effect::run(painting, services.workers())?;
    let Ok(initial) = State::initialize(&(), None);

    Ok(Self {
      last: None,
      generation: 0,
      state: initial.state,
      worker,
      answers,
      wake: pipe.waiting,
    })
  }

  pub(super) fn wake(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    Ok(match self.state {
      State::Stopped => None,
      State::BeforeFirstPreparation | State::Idle | State::Preparing { .. } => {
        Some(self.wake.as_fd())
      }
    })
  }

  pub(super) fn clear(&mut self) -> Result<(), Never> {
    self.last = None;
    self.generation = self.generation.wrapping_add(1);

    Ok(())
  }

  pub(super) fn picture(&self) -> Result<Option<(&Rendered, &[BarAction])>, Never> {
    Ok(
      self
        .last
        .as_ref()
        .map(|last| (&last.drawn, last.actions.as_slice())),
    )
  }

  pub(super) fn pointer_change(&self, surface: &Surface) -> Result<Equality, Never> {
    let change = match &self.last {
      Some(last) => {
        let Ok(at) = surface.pointer_pixel();
        let Ok(target) = last.drawn.hit_at(at);
        let Ok(previous) = last.hover.target();

        Equality::from(target == previous.as_ref())
      }
      None => Equality::Equal,
    };

    Ok(change)
  }

  pub(super) fn draw(
    &mut self,
    surface: &mut Surface,
    scene: Scene<'_>,
    services: &mut impl WorkerServices,
  ) -> Result<(), SurfaceError> {
    self.draw_scene(surface, scene, services)?;
    let hovered = self.last.as_ref().and_then(|last| {
      let Ok(target) = last.hover.target();

      target
    });
    let cursor = hovered
      .as_ref()
      .map_or(PointerCursor::Default, |_| PointerCursor::Hand);
    let Ok(()) = surface.set_pointer_cursor(cursor);

    Ok(())
  }

  fn draw_scene(
    &mut self,
    surface: &mut Surface,
    scene: Scene<'_>,
    services: &mut impl WorkerServices,
  ) -> Result<(), SurfaceError> {
    let Ok(scale) = surface.scale();
    let Ok(volume) = Volume::observed(scene.held);

    let change = match self.last.as_ref() {
      Some(last) => {
        let Ok(change) = last.scene.compare(scene, scale);
        change
      }
      None => SceneChange::Modified,
    };

    match change {
      SceneChange::Same => {
        let Ok(()) = self.finished(services);

        match self.last.as_mut() {
          Some(last) => return last.draw(surface, scene, volume),
          None => {}
        }
      }
      SceneChange::Modified => {}
    }

    self.rebuild(surface, scene, scale, volume, services)
  }

  fn rebuild(
    &mut self,
    surface: &mut Surface,
    scene: Scene<'_>,
    scale: Scale,
    volume: Option<Volume>,
    services: &mut impl WorkerServices,
  ) -> Result<(), SurfaceError> {
    let Ok(configured) = surface.logical();
    let logical = match configured {
      Some(size) => size,
      None => return Ok(()),
    };
    let Ok(device) = scale.device(logical);
    let Ok(pointer) = surface.pointer_pixel();
    let mut hover = Hover::default();
    let Ok(drawn) = rendered(scene, pointer, &mut hover);
    let actions = drawn.touching.iter().map(|region| region.action).collect();
    let Ok(target) = hover.target();
    let (path, hover_frame) = redraw(surface, &drawn, target, scene.wearing)?;

    let Ok(snapshot) = Snapshot::of(scene, scale);
    self.generation = self.generation.wrapping_add(1);
    let generation = self.generation;
    let job = Task {
      generation,
      scene: Box::new(snapshot.clone()),
      device,
    };
    self.last = Some(Last {
      scene: snapshot,
      drawn,
      actions,
      hover,
      hover_frame,
      volume,
      tiles: None,
      path,
    });
    let Ok(()) = self.request(Request::Invalidate(job), services);
    let Ok(()) = self.finished(services);

    Ok(())
  }

  fn finished(&mut self, services: &mut impl WorkerServices) -> Result<(), Never> {
    let Ok(()) =
      console_operating_system_linux::Effect::run(latch::drain(&self.wake), services.wakeups());

    match self.answers.try_recv() {
      Ok(answer) => self.request(Request::Finished(answer), services),
      Err(TryRecvError::Empty) => Ok(()),
      Err(TryRecvError::Disconnected) => self.request(Request::Stopped, services),
    }
  }

  fn request(
    &mut self,
    request: Request,
    services: &mut impl WorkerServices,
  ) -> Result<(), Never> {
    let Ok(next) = State::handle(std::mem::replace(&mut self.state, State::Idle), request);
    self.state = next.state;

    match next.effect {
      Some(Effect::Prepare { job, fonts }) => {
        let Ok(()) = self.schedule(job, fonts, services);
      }
      Some(Effect::Install(answer)) => match (
        self.last.as_mut(),
        answer.tiles,
        (answer.generation == self.generation).then_some(()),
      ) {
        (Some(last), Ok(tiles), Some(())) => last.tiles = tiles,
        (Some(_), Ok(_), None) | (None, Ok(_), _) => {}
        (_, Err(fault), _) => {
          console_core_logging::warn!("console-bar: preparing device assets: {fault}")
        }
      },
      None => {}
    }

    Ok(())
  }

  fn schedule(
    &mut self,
    job: Task,
    font_request: WorkerFonts,
    services: &mut impl WorkerServices,
  ) -> Result<(), Never> {
    let fonts = match font_request {
      WorkerFonts::Share => {
        let Ok(catalog) = services.fonts();

        Some(catalog)
      }
      WorkerFonts::Reuse => None,
    };

    match self.worker.submit(Preparation { job, fonts }) {
      Ok(()) => {}
      Err(WorkerStopped) => {
        console_core_logging::warn!("console-bar: device asset worker stopped");
        self.state = State::Stopped;
      }
    }

    Ok(())
  }
}

fn prepare(
  Preparation { job, fonts }: Preparation,
  send: &SyncSender<Answer>,
  wake: &std::fs::File,
) -> Result<(), Never> {
  match fonts {
    Some(catalog) => {
      let Ok(()) = catalog.use_on_draw_thread();
    }
    None => {}
  }

  let Ok(scene) = job.scene.scene();
  let answer = Answer {
    generation: job.generation,
    tiles: VolumeTiles::prepare(scene, job.device),
  };

  match send.try_send(answer) {
    Ok(()) => match waking::pulse(wake) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::debug!("console-bar: waking after preparing device assets: {fault}")
      }
    },
    Err(fault) => console_core_logging::debug!("console-bar: delivering device assets: {fault}"),
  }

  Ok(())
}
