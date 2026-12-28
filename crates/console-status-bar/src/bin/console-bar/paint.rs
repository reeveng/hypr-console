use console_core_iteration::reject::*;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use console_concurrency::{LatestValue, WorkerStopped};
use console_core_computer_concepts::Equality;
use console_core_geometry::{Point, Size};
use console_core_state_machine::identity::Tagged;
use console_core_state_machine::latest::{Effect, Latest, Request, State};
use console_core_state_machine::{EffectDependencies, Never, Service, SingleEffectMachine};
use console_draw_painting::text::FontCatalog;
use console_draw_surface::{
  Hover, PointerCursor, RepaintHover, Scale, Surface, SurfaceError, Visible,
};
use console_operating_system::latch;
use console_panel_user_interface::settings::SettingsTab;
use console_status_bar::arrangement::Widget;
use console_status_bar::preferences::Preferences;
use console_status_bar::reading::StatusItem;
use console_status_bar::retained::{HoverFrame, Scene, Volume, VolumeTiles};
use console_status_bar::showing::{
  BarAction, Filling, Fitting, HitRegion, Rendered, Slot, Wearing,
};
use console_status_bar::state::BarState;

use super::{host::WorkerServices, waking};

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

    let previous = (
      self.scale,
      self.wearing,
      self.room,
      self.fitting,
      self.filling,
      self.focus,
      &self.preferences,
      self.slots.as_slice(),
      model,
    );
    let current = (
      scale,
      scene.wearing,
      scene.room,
      scene.fitting,
      scene.filling,
      scene.focus,
      scene.preferences,
      scene.slots,
      SceneChange::Same,
    );

    Ok(SceneChange::from(previous == current))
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
  let same_model = (
    &before.clock,
    &before.front,
    &before.panels,
    &before.bell,
    &before.music,
    &before.resources,
    &before.workspaces,
  ) == (
    &after.clock,
    &after.front,
    &after.panels,
    &after.bell,
    &after.music,
    &after.resources,
    &after.workspaces,
  );

  match SceneChange::from(same_model) {
    SceneChange::Modified => return Ok(SceneChange::Modified),
    SceneChange::Same => {}
  }

  let same = before
    .readings
    .iter()
    .reject(|item| !readings(item))
    .eq(after.readings.iter().reject(|item| !readings(item)));

  Ok(SceneChange::from(same))
}

struct Task {
  scene: Box<Snapshot>,
  device: Size<u32>,
}

impl EffectDependencies for Task {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Compute])
  }
}

type Tiles = io::Result<Option<VolumeTiles>>;
type Painting = Latest<u64, Task, Tiles>;

struct Preparation {
  job: Tagged<u64, Task>,
  fonts: Option<FontCatalog>,
}

enum WorkerFonts {
  Share,
  Reuse,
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
    let tiles = match target.map(|hit| hit.action) {
      Some(BarAction::Settings(SettingsTab::Sound)) => None,
      Some(_) | None => self.tiles.as_ref(),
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

  present_volume_frame_visibility(surface, tiles, volume)
}

fn present_volume_frame_visibility(
  surface: &mut Surface,
  tiles: &VolumeTiles,
  volume: Volume,
) -> Result<Presentation, SurfaceError> {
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
  state: State<u64, Task>,
  fonts: WorkerFonts,
  worker: LatestValue<Preparation>,
  answers: Receiver<Tagged<u64, Tiles>>,
  wake: OwnedFd,
}

impl Painter {
  pub(super) fn start(services: &mut impl WorkerServices) -> io::Result<Self> {
    let pipe = console_operating_system::Effect::run(latch::pipe(), services.wakeups())?;
    let (send, answers) = sync_channel(1);
    let painting = LatestValue::start("bar device pixels".to_owned(), move |work| {
      prepare(work, &send, &pipe.saying)
    });
    let worker = console_operating_system::Effect::run(painting, services.workers())?;

    Ok(Self {
      last: None,
      generation: 0,
      state: State::Idle,
      fonts: WorkerFonts::Share,
      worker,
      answers,
      wake: pipe.waiting,
    })
  }

  pub(super) fn wake(&self) -> Result<Option<BorrowedFd<'_>>, Never> {
    Ok(match self.state {
      State::Stopped => None,
      State::Idle | State::Running { .. } => Some(self.wake.as_fd()),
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
    let Ok(change) = self
      .last
      .as_ref()
      .map_or(Ok(SceneChange::Modified), |last| {
        last.scene.compare(scene, scale)
      });

    match change {
      SceneChange::Same => {
        let Ok(()) = self.finished(services);

        match self.last.as_mut() {
          Some(last) => {
            let Ok(volume) = Volume::observed(scene.held);
            return last.draw(surface, scene, volume);
          }
          None => {}
        }
      }
      SceneChange::Modified => {}
    }

    self.rebuild(surface, scene, scale, services)
  }

  fn rebuild(
    &mut self,
    surface: &mut Surface,
    scene: Scene<'_>,
    scale: Scale,
    services: &mut impl WorkerServices,
  ) -> Result<(), SurfaceError> {
    let Ok(volume) = Volume::observed(scene.held);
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
    let job = Task {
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
    let Ok(()) = self.request(
      Request::Submit(Tagged {
        id: self.generation,
        value: job,
      }),
      services,
    );
    let Ok(()) = self.finished(services);

    Ok(())
  }

  fn finished(&mut self, services: &mut impl WorkerServices) -> Result<(), Never> {
    let Ok(()) =
      console_operating_system::Effect::run(latch::drain(&self.wake), services.wakeups());

    match self.answers.try_recv() {
      Ok(answer) => self.request(Request::Completed(answer), services),
      Err(TryRecvError::Empty) => Ok(()),
      Err(TryRecvError::Disconnected) => self.request(Request::Stop, services),
    }
  }

  fn request(
    &mut self,
    request: Request<u64, Task, Tiles>,
    services: &mut impl WorkerServices,
  ) -> Result<(), Never> {
    let Ok(effect) = Painting::apply_to(&mut self.state, request);

    match effect {
      Some(Effect::Start(job)) => self.schedule(job, services),
      Some(Effect::Ready(answer)) => self.install(answer),
      None => Ok(()),
    }
  }

  fn install(&mut self, answer: Tagged<u64, Tiles>) -> Result<(), Never> {
    match (
      self.last.as_mut(),
      answer.value,
      (answer.id == self.generation).then_some(()),
    ) {
      (Some(last), Ok(tiles), Some(())) => last.tiles = tiles,
      (Some(_), Ok(_), None) | (None, Ok(_), _) => {}
      (_, Err(fault), _) => {
        console_core_logging::warn!("console-bar: preparing device assets: {fault}")
      }
    }

    Ok(())
  }

  fn schedule(
    &mut self,
    job: Tagged<u64, Task>,
    services: &mut impl WorkerServices,
  ) -> Result<(), Never> {
    let fonts = match std::mem::replace(&mut self.fonts, WorkerFonts::Reuse) {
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
        let Ok(_) = Painting::apply_to(&mut self.state, Request::Stop);
      }
    }

    Ok(())
  }
}

fn prepare(
  Preparation { job, fonts }: Preparation,
  send: &SyncSender<Tagged<u64, Tiles>>,
  wake: &std::fs::File,
) -> Result<(), Never> {
  match fonts {
    Some(catalog) => {
      let Ok(()) = catalog.use_on_draw_thread();
    }
    None => {}
  }

  let Ok(scene) = job.value.scene.scene();
  let answer = Tagged {
    id: job.id,
    value: VolumeTiles::prepare(scene, job.value.device),
  };

  deliver_tiles(answer, send, wake)
}

fn deliver_tiles(
  answer: Tagged<u64, Tiles>,
  send: &SyncSender<Tagged<u64, Tiles>>,
  wake: &std::fs::File,
) -> Result<(), Never> {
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
