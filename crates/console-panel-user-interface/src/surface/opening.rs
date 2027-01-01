//! Configure the surface and present the first frame or a matching preview.

use super::listing::{InFront, RowReader};
use super::measurement::{MeasuredMarks, measure_marks};
use super::refresh::RowRefresh;
use super::{
  CloseWatch, Configuring, Dirty, FirstFrame, Framing, Opened, Panelled, Reported, Stale, State,
  Still, StopRequest, Turning, accessibility, built, covering, nth, opened_on, prepared, turned,
  windowed,
};
use crate::frame_target;
use crate::page::{Page, Row};
use crate::tasks::Tasks;
use console_core_concurrency_actors::Actor;
use console_core_color::palette::Wearing;
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_core_time::Duration;
use console_draw_surface::standing::DrawingStatus;
use console_draw_surface::{Hover, Keyboard, Surface};
use console_panel_user_interface_theme::theme;
use console_panel_user_interface_theme::theme::LocalPalette;
use std::cell::RefCell;
use std::collections::BTreeMap;

pub(super) fn serving(
  (who, start): (&str, Option<&str>),
  (build, tasks): (crate::card::Build, Actor<Tasks>),
  framing: Framing,
  (shut, waking): (CloseWatch, &crate::frames::WakeReceiver),
  reported: &mut Reported,
) -> Result<(), Never> {
  let Ok(()) = crate::whose::set_owner(who);

  let Ok(opening) = open_panel(build, tasks, start, framing, reported);
  let (mut surface, mut state, palette) = match opening {
    Some(ready) => ready,
    None => return Ok(()),
  };

  let Ok(launch) = crate::opening::launch();
  match launch {
    Some(stamp) => {
      let Ok(()) = surface.opening_from(stamp);
    }
    None => {}
  }

  let Ok(shortcuts) = crate::keys::for_application(who);
  state.shortcuts = Some(shortcuts);
  let Ok(()) = crate::opening::mark("surface");
  let preview = present_preview(
    &mut surface,
    &state,
    palette.colors,
    reported,
    (&shut, waking),
  );
  let OpeningPreview {
    submitted,
    panelled,
    preview_rows,
  } = match preview {
    Ok(Some(ready)) => ready,
    Ok(None) => return Ok(()),
    Err(fault) => {
      console_core_logging::warn!("console-panel: presenting the prepared opening: {fault}");
      return Ok(());
    }
  };

  let Ok(()) = crate::arrivals::follow();
  let Ok(marks_measured) = serving_marks_measured(reported);
  let Ok(()) = crate::opening::mark("fonts");
  let Ok(none) = InFront::none();
  let Ok(accessibility) = accessibility::Bridge::new(who);
  let Ok(frame) = frame_target::Frame::initialize(&submitted, None);
  let Ok(reads) = RowRefresh::new();
  let turning = Turning {
    surface,
    palette,
    accessibility,
    state,
    frame: frame.state,
    front: none,
    rows_of: None,
    preview_rows,
    reads,
    row_reader: RowReader::default(),
    stale: Stale::No,
    dirty: Dirty::Yes,
    sized_for: None,
    measured_tabs: Vec::new(),
    measured_rows: RefCell::new(BTreeMap::new()),
    fits: 1,
    panelled,
    hover: Hover::default(),
    pending_animation: crate::frames::FrameReceived::No,
    finger: None,
    reported,
  };
  let still = Still {
    shut: &shut,
    marks_measured,
    waking,
  };

  run_surface(turning, still)
}

fn open_panel(
  build: crate::card::Build,
  tasks: Actor<Tasks>,
  start: Option<&str>,
  framing: Framing,
  reported: &mut Reported,
) -> Result<Option<(Surface, State, theme::Snapshot)>, Never> {
  let pending = match request_surface(framing, reported) {
    Ok(surface) => surface,
    Err(fault) => {
      console_core_logging::warn!("console-panel: no surface: {fault}");

      return Ok(None);
    }
  };

  let Ok(pages) = built(build);
  let Ok(chosen_framing) = serving_chosen_framing(framing, &pages);
  let palette = match LocalPalette::run(theme::Snapshot::load()) {
    Ok(loaded) => loaded,
    Err(why) => {
      console_core_logging::warn!("console-panel: no palette: {why}");

      return Ok(None);
    }
  };

  let Ok(state) = opened_on(pages, start, chosen_framing, tasks.clone());
  configured_panel(pending, chosen_framing, state, palette)
}

fn configured_panel(
  pending: PendingSurface,
  chosen_framing: Framing,
  state: State,
  palette: theme::Snapshot,
) -> Result<Option<(Surface, State, theme::Snapshot)>, Never> {
  let surface = match pending.configured(chosen_framing) {
    Ok(surface) => surface,
    Err(fault) => {
      console_core_logging::warn!("console-panel: configuring the surface: {fault}");
      return Ok(None);
    }
  };

  Ok(Some((surface, state, palette)))
}

struct OpeningPreview {
  submitted: Option<frame_target::Target>,
  panelled: Panelled,
  preview_rows: Option<Vec<Row>>,
}

fn present_preview(
  surface: &mut Surface,
  state: &State,
  colors: Wearing,
  reported: &mut Reported,
  (shut, waking): (&CloseWatch, &crate::frames::WakeReceiver),
) -> Result<Option<OpeningPreview>, console_draw_surface::SurfaceError> {
  let Ok(initial_target) = frame_target::Target::current(surface);
  let Ok(preview_rows) = serving_preview_rows(reported, state);
  let initial = prepared_opening(surface, state, colors, reported, preview_rows.as_deref())?;
  let ready = finish_preview(surface, initial, initial_target, (shut, waking))?;
  Ok(ready.map(|(submitted, panelled)| OpeningPreview {
    submitted,
    panelled,
    preview_rows,
  }))
}

fn finish_preview(
  surface: &mut Surface,
  initial: Option<Panelled>,
  initial_target: Option<frame_target::Target>,
  (shut, waking): (&CloseWatch, &crate::frames::WakeReceiver),
) -> Result<Option<(Option<frame_target::Target>, Panelled)>, console_draw_surface::SurfaceError>
{
  let (submitted, panelled) = match initial {
    Some(preview) => {
      let Ok(clock) = console_operating_system_waiting::clock::LiveClock::started();

      let stop = dispatch_opening(surface, shut, waking, &clock)?;

      match stop {
        StopRequest::Open => {}
        StopRequest::Requested => return Ok(None),
      }

      (initial_target, preview)
    }
    None => (
      None,
      Panelled {
        shapes: Vec::new(),
        touching: Vec::new(),
        moving: None,
        scrollbar: None,
      },
    ),
  };

  Ok(Some((submitted, panelled)))
}

fn serving_chosen_framing(framing: Framing, pages: &Vec<Page>) -> Result<Framing, Never> {
  Ok(match (framing, pages.as_slice()) {
    (Framing::Card, [page]) => match page.extent {
      crate::page::Extent::Standard => Framing::Card,
      crate::page::Extent::Compact => Framing::Compact,
    },
    (mode, _) => mode,
  })
}

fn serving_preview_rows(
  reported: &mut Reported,
  state: &State,
) -> Result<Option<Vec<Row>>, Never> {
  match &reported.preparation {
    Some(preparation) => preparation.read_preview(state),
    None => Ok(None),
  }
}

fn serving_marks_measured(reported: &mut Reported) -> Result<MeasuredMarks, Never> {
  Ok(match reported.marks {
    Some(prepared) => prepared,
    None => measure_marks()?,
  })
}

fn run_surface(turning: Turning<'_>, still: Still<'_>) -> Result<(), Never> {
  match console_core_iteration::iterate(turning, |turning_2| turned(turning_2, still)) {
    Ok(Some(work)) => {
      let Ok(()) = work.run();
    }
    Ok(None) => {}
    Err(fault) => console_core_logging::warn!("console-panel: the event loop stopped: {fault:?}"),
  }

  Ok(())
}

#[doc = "Dispatch first-presentation feedback ahead of layout within one bounded wait."]
fn dispatch_opening(
  surface: &mut Surface,
  shut: &CloseWatch,
  waking: &crate::frames::WakeReceiver,
  clock: &impl console_operating_system_waiting::clock::Clock,
) -> Result<StopRequest, console_draw_surface::SurfaceError> {
  const FEEDBACK_BUDGET: Duration = Duration::from_millis(17);

  let stopped = console_core_iteration::iterate(surface, |drawing_surface| {
    let Ok(stop) = shut.stop();
    let Ok(drawing) = drawing_surface.drawing_status();
    let Ok(elapsed) = clock.elapsed();
    let remaining = FEEDBACK_BUDGET
      .checked_sub(elapsed)
      .reject(|delay| delay.is_zero());

    match (stop, drawing, remaining) {
      (StopRequest::Requested, _, _)
      | (StopRequest::Open, DrawingStatus::Ready, _)
      | (StopRequest::Open, DrawingStatus::AwaitingFeedback, None) => {
        Ok(console_core_iteration::Step::Halt(Ok(stop)))
      }
      (StopRequest::Open, DrawingStatus::AwaitingFeedback, Some(delay)) => {
        await_frame(drawing_surface, waking, delay)
      }
    }
  });

  match stopped {
    Ok(outcome) => outcome,
    Err(_endless) => Ok(StopRequest::Open),
  }
}

fn await_frame<'a>(
  surface: &'a mut Surface,
  waking: &crate::frames::WakeReceiver,
  delay: Duration,
) -> Result<
  console_core_iteration::Step<
    &'a mut Surface,
    Result<StopRequest, console_draw_surface::SurfaceError>,
  >,
  Never,
> {
  let Ok(descriptor) = waking.descriptor();

  match surface.perform(Surface::wait(&[descriptor], Some(delay))) {
    Ok(()) => {
      let Ok(_opening_can_only_be_woken_to_close) = waking.state();
      Ok(console_core_iteration::Step::Again(surface))
    }
    Err(fault) => Ok(console_core_iteration::Step::Halt(Err(fault))),
  }
}

#[doc = "Only replay the tab strip and loading message for a computed page without a preview."]
pub(super) fn opening_identity(state: &State) -> Result<Option<prepared::Identity>, Never> {
  match (state.framing, state.opened) {
    (Framing::Window, _) | (_, Opened::Expanded) => return Ok(None),
    (Framing::Card | Framing::Compact, Opened::No) => {}
  }

  let Ok(current) = nth(&state.pages, state.here);
  let page = match current {
    Some(page) => page,
    None => return Ok(None),
  };

  page_identity(state, page)
}

fn page_identity(state: &State, page: &Page) -> Result<Option<prepared::Identity>, Never> {
  use crate::page::{OpeningRead, Rows};

  match (state.pages.as_slice(), page.opening) {
    ([_], Some(identity)) => return Ok(Some(prepared::Identity::Fixed(identity))),
    (_, _) => {}
  }

  match (
    state.framing,
    &page.rows,
    page.opening_read,
    &page.meanwhile,
    &page.entered,
    &page.sought,
    state.rows.as_slice(),
  ) {
    (Framing::Card, Rows::Computed(_), OpeningRead::Immediate, None, None, None, []) => {}
    _ => return Ok(None),
  }

  let loading = state
    .pages
    .iter()
    .all(|tab| matches!((&tab.tab_updates, &tab.adjacent), (None, None)));

  Ok(loading.then(|| prepared::Identity::Loading {
    tabs: state.pages.iter().map(|tab| tab.title.clone()).collect(),
    selected: state.here,
  }))
}

pub(super) fn fixed_appearance(
  state: &State,
  logical: Size<u32>,
  wearing: Wearing,
) -> Result<Option<prepared::Appearance>, Never> {
  let Ok(opening) = opening_identity(state);
  let Ok(candidate) = match (opening, state.opened, state.framing) {
    (None, Opened::No, Framing::Card | Framing::Compact) => {
      prepared::preview_identity(state, &state.rows)
    }
    (identity, _, _) => Ok(identity),
  };
  Ok(candidate.map(|identity| prepared::Appearance {
    identity,
    framing: state.framing,
    logical,
    wearing,
  }))
}

fn prepared_opening(
  surface: &mut Surface,
  state: &State,
  wearing: Wearing,
  reported: &mut Reported,
  preview_rows: Option<&[Row]>,
) -> Result<Option<Panelled>, console_draw_surface::SurfaceError> {
  match &mut reported.first_frame {
    FirstFrame::Submitted(shapes) => {
      let panel = Panelled {
        shapes: std::mem::take(shapes),
        touching: Vec::new(),
        moving: None,
        scrollbar: None,
      };
      reported.first_frame = FirstFrame::Reported;
      reported.preparation = None;
      return Ok(Some(panel));
    }
    FirstFrame::Hosted(_) => {}
    FirstFrame::Reported | FirstFrame::Modal | FirstFrame::LocalPicker => return Ok(None),
  }

  let Ok(logical) = surface.logical();
  let Ok(candidate) = prepared_appearance(logical, state, wearing, preview_rows);

  match candidate {
    Some(key) => reported.present_opening(surface, key),
    None => Ok(None),
  }
}

fn prepared_appearance(
  logical: Option<Size<u32>>,
  state: &State,
  wearing: Wearing,
  preview_rows: Option<&[Row]>,
) -> Result<Option<prepared::Appearance>, Never> {
  let size = match logical {
    Some(size) => size,
    None => return Ok(None),
  };

  match preview_rows {
    Some(rows) => {
      let Ok(preview) = prepared::preview_identity(state, rows);
      Ok(preview.map(|identity| prepared::Appearance {
        identity,
        logical: size,
        wearing,
        framing: state.framing,
      }))
    }
    None => fixed_appearance(state, size, wearing),
  }
}

impl Reported {
  fn present_opening(
    &mut self,
    surface: &mut Surface,
    key: prepared::Appearance,
  ) -> Result<Option<Panelled>, console_draw_surface::SurfaceError> {
    let preparation = match self.preparation.as_mut() {
      Some(preparation) => preparation,
      None => return Ok(None),
    };
    let previous = std::mem::replace(&mut self.first_frame, FirstFrame::Reported);
    let mut finished = match previous {
      FirstFrame::Hosted(sender) => Some(sender),
      other @ (FirstFrame::LocalPicker
      | FirstFrame::Modal
      | FirstFrame::Reported
      | FirstFrame::Submitted(_)) => {
        self.first_frame = other;
        return Ok(None);
      }
    };
    let ready = preparation.preview(surface, key, &mut finished)?;
    self.first_frame = finished.map_or(FirstFrame::Reported, FirstFrame::Hosted);

    self.finish_opening(ready)
  }

  fn finish_opening(
    &mut self,
    ready: Option<prepared::Preview>,
  ) -> Result<Option<Panelled>, console_draw_surface::SurfaceError> {
    match ready {
      Some(opening) => {
        self.preparation = None;

        let Ok(()) = opening.record();

        Ok(Some(opening.panel))
      }
      None => Ok(None),
    }
  }
}

enum PendingSurface {
  Spare(Configuring),
  New(Surface),
}

impl PendingSurface {
  fn configured(self, framing: Framing) -> Result<Surface, console_draw_surface::SurfaceError> {
    match self {
      Self::Spare(Configuring(mut surface)) => match surface.perform(Surface::configured()) {
        Ok(()) => {
          let Ok(()) = crate::opening::counted("prepared_connection", 1);
          Ok(surface)
        }
        Err(fault) => {
          console_core_logging::debug!("reconnecting the panel to Wayland: {fault}");
          let replacement = new_surface(framing, Keyboard::OnDemand)?;
          Self::configure_new(replacement)
        }
      },
      Self::New(surface) => Self::configure_new(surface),
    }
  }

  fn configure_new(mut surface: Surface) -> Result<Surface, console_draw_surface::SurfaceError> {
    surface.perform(Surface::configured())?;
    Ok(surface)
  }
}

fn request_surface(
  framing: Framing,
  reported: &mut Reported,
) -> Result<PendingSurface, console_draw_surface::SurfaceError> {
  let connected = reported
    .preparation
    .as_mut()
    .and_then(|preparation| preparation.connected.take());
  let keyboard = match reported.first_frame {
    FirstFrame::Modal => Keyboard::Takes,
    FirstFrame::Hosted(_)
    | FirstFrame::Submitted(_)
    | FirstFrame::LocalPicker
    | FirstFrame::Reported => Keyboard::OnDemand,
  };

  match connected {
    Some(pending) => Ok(PendingSurface::Spare(pending)),
    None => new_surface(framing, keyboard).map(PendingSurface::New),
  }
}

fn new_surface(
  framing: Framing,
  keyboard: Keyboard,
) -> Result<Surface, console_draw_surface::SurfaceError> {
  let mut surface = Surface::run(Surface::connect())?;
  let Ok(()) = surface.accept_context_presses();

  match framing {
    Framing::Card | Framing::Compact => {
      let Ok(whose) = crate::whose::name();
      let Ok(wanted) = covering(whose, keyboard);
      surface.perform(Surface::request_layer(&wanted))?;
    }
    Framing::Window => {
      let Ok(window) = windowed();
      surface.perform(Surface::request_window(&window))?;
    }
  }

  Ok(surface)
}
