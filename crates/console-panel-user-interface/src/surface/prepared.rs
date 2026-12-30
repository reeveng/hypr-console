//! Retain an opening's pixels only when a later opening can validate the same
//! shapes and geometry. The compositor can attach the retained storage directly.

use console_core_arithmetic::WithinLimitsMultiply;
use console_core_iteration::reject::*;
use std::sync::mpsc::{SyncSender, TrySendError};

use console_core_color::palette::Wearing;
use console_core_geometry::Size;
use console_core_never::Never;
use console_draw_surface::LayerSupport;
use console_draw_surface::standing::{DrawingSender, PreparedFrame, SurfaceError};

use super::{Configuring, Panelled, Part, Shape, Surface, Visible, paint_region};
use crate::page::{self, Row};

pub type FixedCard = (
  &'static str,
  fn(&[String]) -> Result<crate::card::Card, Never>,
);

const MAX_FRAME_BYTES: u64 = 16 * 1024 * 1024;

const MAX_SHAPES: u32 = 256;

pub struct PreparedCard {
  part: Part,
  shapes: Vec<Shape>,
  pixels: PreparedFrame,
  fixed: Option<Fixed>,
}

impl PreparedCard {
  pub(super) fn matching_rows(
    &self,
    appearance: &Appearance,
    scale: console_draw_surface::Scale,
  ) -> Result<Option<u64>, Never> {
    let Ok(device) = scale.device(self.part.size);
    let Ok(stored) = self.pixels.size();
    Ok(
      self
        .fixed
        .as_ref()
        .reject(|known| (&(&known.appearance), &stored) != (&appearance, &device))
        .map(|fixed| fixed.rows),
    )
  }

  pub fn pixel_bytes(&self) -> Result<u64, Never> {
    let Ok(size) = self.pixels.size();
    Ok(
      u64::from(size.width)
        .within_limits_multiply(u64::from(size.height))
        .within_limits_multiply(4),
    )
  }
}

#[derive(PartialEq)]
pub(super) enum Identity {
  Fixed(&'static str),
  Loading {
    tabs: Vec<String>,
    selected: u32,
  },
  Preview {
    tabs: Vec<String>,
    selected: u32,
    rows: Vec<PreviewRow>,
  },
}

#[doc = "Keep only visual data. A Row can own the previous panel's actors,"]
#[doc = "subscriptions and commands through its handlers."]
#[derive(PartialEq)]
pub(super) struct PreviewRow {
  says: String,
  aside: String,
  ends: Option<(String, String)>,
  actions: [bool; 4],
  layout: [bool; 8],
  picture: page::Picture,
  tail: Option<page::Picture>,
  cells: Vec<page::Cell>,
  headline: Option<page::Headline>,
  control: Option<page::Control>,
  choices: Option<(Vec<String>, u32)>,
  buttons: Option<PreviewButtons>,
}

#[derive(PartialEq)]
struct PreviewButtons {
  at: u32,
  presses: Vec<(
    page::Face,
    page::Active,
    bool,
    page::Placed,
    page::ButtonStyle,
  )>,
}

impl From<&page::Across> for PreviewButtons {
  fn from(across: &page::Across) -> Self {
    Self {
      at: across.at,
      presses: across
        .presses
        .iter()
        .map(|button| {
          (
            button.face,
            button.now,
            button.chief,
            button.placed,
            button.style,
          )
        })
        .collect(),
    }
  }
}

impl PreviewRow {
  #[doc = "Exclude file-backed pictures, selection and live progress that change independently."]
  fn capture(row: &Row) -> Result<Option<Self>, Never> {
    let Row {
      says,
      aside,
      does,
      level,
      ends,
      more,
      picture,
      tail,
      opens,
      typing,
      naming,
      nothing,
      seek,
      middle,
      stacked,
      space_above,
      buttons,
      cells,
      chief,
      headline,
      key,
      while_running,
      control,
      choices,
    } = row;

    match (picture, tail, key, while_running) {
      (
        page::Picture::None
        | page::Picture::Space
        | page::Picture::Named(_)
        | page::Picture::Written(_)
        | page::Picture::Bar(_),
        None
        | Some(
          page::Picture::None
          | page::Picture::Space
          | page::Picture::Named(_)
          | page::Picture::Written(_)
          | page::Picture::Bar(_),
        ),
        None,
        None,
      ) => {}
      _ => return Ok(None),
    }

    Ok(Some(Self {
      says: says.clone(),
      aside: aside.clone(),
      ends: ends.clone(),
      actions: [
        does.is_some(),
        level.is_some(),
        more.is_some(),
        seek.is_some(),
      ],
      layout: [
        *opens,
        *typing,
        *naming,
        *nothing,
        *middle,
        *stacked,
        *space_above,
        *chief,
      ],
      picture: picture.clone(),
      tail: tail.clone(),
      cells: cells.clone(),
      headline: headline.clone(),
      control: *control,
      choices: choices
        .as_ref()
        .map(|options| (options.said.clone(), options.chosen)),
      buttons: buttons.as_ref().map(PreviewButtons::from),
    }))
  }
}

pub(super) fn preview_identity(
  state: &super::State,
  rows: &[Row],
) -> Result<Option<Identity>, Never> {
  let Ok(first) = super::nth(&state.pages, state.here);

  let page = match first {
    Some(current) => current,
    None => return Ok(None),
  };

  match (
    &page.rows,
    &page.meanwhile,
    &page.entered,
    &page.sought,
    &page.opening,
    &page.back,
    rows.len(),
  ) {
    (page::Rows::Computed(_), Some(_), None, None, None, None, 1..=32) => {}
    _ => return Ok(None),
  }

  preview_identity_with_capacity(state, rows)
}

fn preview_identity_with_capacity(
  state: &super::State,
  rows: &[Row],
) -> Result<Option<Identity>, Never> {
  match state.pages.iter().find_map(|tab| tab.tab_updates.as_ref()) {
    Some(_updates) => return Ok(None),
    None => {}
  }

  let mut visible = Vec::with_capacity(rows.len());

  for row in rows {
    let Ok(captured) = PreviewRow::capture(row);

    match captured {
      Some(item) => visible.push(item),
      None => return Ok(None),
    }
  }

  Ok(Some(Identity::Preview {
    tabs: state.pages.iter().map(|tab| tab.title.clone()).collect(),
    selected: state.here,
    rows: visible,
  }))
}

#[derive(PartialEq)]
pub(super) struct Appearance {
  pub identity: Identity,
  pub framing: super::Framing,
  pub logical: Size<u32>,
  pub wearing: Wearing,
}

pub(super) struct Fixed {
  pub appearance: Appearance,
  pub rows: u64,
}

pub(super) struct Preview {
  pub panel: Panelled,
  pub rows: u64,
  pub painted: Rendered,
}

pub struct Preparing {
  pub previous: Option<PreparedCard>,
  pub remember: SyncSender<PreparedCard>,
  pub connected: Option<Configuring>,
}

enum DrawingMode {
  Prepared,
  Backdrop,
}

impl From<bool> for DrawingMode {
  fn from(reusable: bool) -> Self {
    match reusable {
      true => Self::Prepared,
      false => Self::Backdrop,
    }
  }
}

fn drawing_mode(panel: &Panelled, device: Size<u32>) -> Result<DrawingMode, Never> {
  let Ok(shape_limit) = console_core_number_conversion::index(MAX_SHAPES);

  let bytes = u64::from(device.width)
    .within_limits_multiply(u64::from(device.height))
    .within_limits_multiply(4);

  match (bytes, panel.shapes.len() <= shape_limit, &panel.moving) {
    (..=MAX_FRAME_BYTES, true, None) => {}
    _ => return Ok(DrawingMode::Backdrop),
  }

  Ok(DrawingMode::from(panel.shapes.iter().all(|shape| {
    !matches!(shape, Shape::Picture(_) | Shape::Cropped(_))
  })))
}

impl super::Connected {
  #[doc = "Only fixed, single-page openings can be painted without a live panel."]
  #[doc = "The normal preview path checks the actual configuration again on use."]
  pub fn prepare_fixed(
    &mut self,
    fonts: super::FontCatalogue,
    tasks: crate::tasks::InProgress,
    cards: &[FixedCard],
  ) -> Result<Vec<(&'static str, PreparedCard)>, SurfaceError> {
    let Ok(mut wanted) = super::covering(String::from("console-panels"));
    wanted.keyboard = super::Keyboard::Declines;
    let available = self.0.perform(Surface::layer_geometry(&wanted))?;
    let geometry = match available {
      Some(measured) => measured,
      None => return Ok(Vec::new()),
    };
    let wearing = match super::LocalPalette::run(super::theme::current()) {
      Ok(wearing) => wearing,
      Err(fault) => {
        console_core_logging::debug!("preparing panel colors: {fault}");
        return Ok(Vec::new());
      }
    };
    let Ok(frames) = fixed_cards(cards, geometry, wearing, fonts, tasks);
    Ok(frames)
  }
}

fn fixed_cards(
  cards: &[FixedCard],
  geometry: (Size<u32>, console_draw_surface::Scale),
  wearing: Wearing,
  fonts: super::FontCatalogue,
  tasks: crate::tasks::InProgress,
) -> Result<Vec<(&'static str, PreparedCard)>, Never> {
  let Ok(()) = fonts.fonts.use_on_draw_thread();
  let mut frames = Vec::new();

  for &(who, make) in cards {
    let Ok(card) = make(&[]);
    let pages = (card.build)();
    let Ok(state) = super::opened_on(
      pages,
      card.start.as_deref(),
      super::Framing::Card,
      tasks.clone(),
    );
    let painted = initial_frame(state, geometry, wearing, fonts.marks);
    let Ok(()) = (card.done)();

    match painted {
      Ok(Some(frame)) => frames.push((who, frame)),
      Ok(None) => {}
      Err(fault) => console_core_logging::debug!("preparing {who}: {fault}"),
    }
  }

  Ok(frames)
}

pub(super) fn initial_frame(
  mut state: super::State,
  (logical, scale): (Size<u32>, console_draw_surface::Scale),
  wearing: Wearing,
  marks: super::MeasuredMarks,
) -> std::io::Result<Option<PreparedCard>> {
  let Ok(candidate) = super::fixed_appearance(&state, logical, wearing);
  let appearance = match candidate {
    Some(
      key @ Appearance {
        identity: Identity::Fixed(_),
        ..
      },
    ) => key,
    Some(_) | None => return Ok(None),
  };
  let Ok(initial) = super::meanwhile(state.pages.first());
  let Ok(()) = state.install_rows(initial);
  let Ok(focus) = super::first_selectable_row(&state.rows);
  state.at = focus;

  let Ok(size) = super::sized(logical);
  let Ok(card) = super::card_on(&size, state.opened, state.framing);
  let Ok(part) = super::card_region(&card);
  let Ok((tabs, fits)) = super::tab_layout(&state.pages, &card, part.size.width);
  let Ok(()) = state.measure_rows(&card, marks);
  let Ok(room) = super::scroll_room(&state, &card);
  let Ok(scroll) = state.visible_scroll(super::Viewport {
    room,
    y: state.scroll,
  });
  state.scroll = scroll;
  let cache = super::RowMeasurements::default();
  let Ok(measured) = super::measured_now(&state, &tabs, &cache, marks);
  let Ok(panel) = super::shapes(&state, &card, fits, &measured, &wearing);
  let Ok(device) = scale.device(part.size);
  let Ok(mode) = drawing_mode(&panel, device);

  match mode {
    DrawingMode::Backdrop => return Ok(None),
    DrawingMode::Prepared => {}
  }

  let pixels = PreparedFrame::paint(device, |pixels| {
    paint_region(pixels, device, (part, &panel.shapes))
  })?;
  let Ok(rows) = super::fitted::<_, u64>(state.rows.len());
  Ok(Some(PreparedCard {
    part,
    shapes: panel.shapes,
    pixels,
    fixed: Some(Fixed { appearance, rows }),
  }))
}

impl Preview {
  pub(super) fn record(&self) -> Result<(), Never> {
    match self.painted {
      Rendered::No => {
        let Ok(()) = crate::opening::counted("prepared_frame", 1);
      }
      Rendered::Yes => {}
    }

    let Ok(()) = crate::opening::counted("early_frame", 1);
    super::first_drawn(self.rows)
  }
}

fn first_frame(
  submitted: Option<Preview>,
  finished: Option<DrawingSender>,
) -> Result<super::FirstFrame, Never> {
  let first_frame = match submitted {
    Some(preview) => {
      let Ok(()) = crate::opening::counted("prepared_connection", 1);
      let Ok(()) = preview.record();
      super::FirstFrame::Submitted(preview.panel.shapes)
    }
    None => finished.map_or(super::FirstFrame::Reported, super::FirstFrame::Hosted),
  };
  Ok(first_frame)
}

impl Preparing {
  #[doc = "Read the current preview once, before text measurement. If the pixels"]
  #[doc = "no longer match, the live page still uses this same read for layout."]
  pub(super) fn read_preview(&self, state: &super::State) -> Result<Option<Vec<Row>>, Never> {
    let Ok(identity) = self.previous_identity();

    match identity {
      Some(Identity::Preview { .. }) => {}
      Some(Identity::Fixed(_) | Identity::Loading { .. }) | None => return Ok(None),
    }

    let Ok(current) = super::nth(&state.pages, state.here);
    let eligible = current
      .reject(|page| !matches!((&page.entered, &page.sought), (None, None)))
      .reject(|_| state.pages.iter().any(|tab| tab.tab_updates.is_some()));

    Ok(
      eligible
        .and_then(|page| page.meanwhile.as_ref())
        .map(|read| read()),
    )
  }

  fn previous_identity(&self) -> Result<Option<&Identity>, Never> {
    Ok(
      self
        .previous
        .as_ref()
        .and_then(|frame| frame.fixed.as_ref())
        .map(|fixed| &fixed.appearance.identity),
    )
  }

  #[doc = "Only a fixed opening known before building the card can be submitted"]
  #[doc = "here. The drawing worker owns feedback and all live content either way."]
  pub fn opening(
    mut self,
    fixed: Option<&'static str>,
  ) -> Result<
    (
      super::HostedOpening,
      std::sync::mpsc::Receiver<super::Drawing>,
    ),
    Never,
  > {
    let Ok((sender, mut drawn)) = super::drawing_notifications();
    let mut finished = Some(sender);
    let submitted = match (fixed, self.connected.take()) {
      (Some(key), Some(Configuring(mut surface))) => {
        match self.submit_fixed(&mut surface, key, &mut finished) {
          Ok(preview) => {
            self.connected = Some(Configuring(surface));
            preview
          }
          Err(fault) => {
            console_core_logging::debug!("restarting a prepared opening: {fault}");
            let Ok((replacement, receiver)) = super::drawing_notifications();
            finished = Some(replacement);
            drawn = receiver;
            None
          }
        }
      }
      (_, pending) => {
        self.connected = pending;
        None
      }
    };
    let Ok(first_frame) = first_frame(submitted, finished);
    Ok((
      super::HostedOpening {
        first_frame,
        preparation: self,
      },
      drawn,
    ))
  }

  fn submit_fixed(
    &mut self,
    surface: &mut Surface,
    key: &'static str,
    finished: &mut Option<DrawingSender>,
  ) -> Result<Option<Preview>, SurfaceError> {
    let Ok(identity) = self.previous_identity();

    match DrawingMode::from(identity == Some(&Identity::Fixed(key))) {
      DrawingMode::Prepared => {}
      DrawingMode::Backdrop => return Ok(None),
    }

    let wearing = match super::LocalPalette::run(super::theme::local_colors()) {
      Ok(Some(wearing)) => wearing,
      Ok(None) => return Ok(None),
      Err(fault) => {
        console_core_logging::debug!("reading the local panel palette: {fault}");
        return Ok(None);
      }
    };
    self.submit_fixed_with_wearing(surface, key, finished, wearing)
  }

  fn submit_fixed_with_wearing(
    &mut self,
    surface: &mut Surface,
    key: &'static str,
    finished: &mut Option<DrawingSender>,
    wearing: Wearing,
  ) -> Result<Option<Preview>, SurfaceError> {
    surface.perform(Surface::wait(&[], Some(super::Duration::from_micros(100))))?;
    let Ok(configured) = surface.logical();

    match configured {
      Some(logical) => self.preview(
        surface,
        Appearance {
          identity: Identity::Fixed(key),
          framing: super::Framing::Card,
          logical,
          wearing,
        },
        finished,
      ),
      None => Ok(None),
    }
  }

  fn matching_preview(
    &mut self,
    surface: &Surface,
    appearance: &Appearance,
  ) -> Result<Option<(PreparedCard, u64)>, Never> {
    let Ok(scale) = surface.scale();
    let cached = match (&self.previous, surface.layer_support()) {
      (Some(frame), Ok(LayerSupport::Available)) => frame,
      (None, _) | (_, Ok(LayerSupport::Unavailable)) => return Ok(None),
    };
    let Ok(matched) = cached.matching_rows(appearance, scale);
    Ok(match matched {
      Some(rows) => self.previous.take().map(|frame| (frame, rows)),
      None => None,
    })
  }

  pub(super) fn preview(
    &mut self,
    surface: &mut Surface,
    appearance: Appearance,
    finished: &mut Option<DrawingSender>,
  ) -> Result<Option<Preview>, SurfaceError> {
    let Ok(candidate) = self.matching_preview(surface, &appearance);
    let (frame, rows) = match candidate {
      Some(matched) => matched,
      None => return Ok(None),
    };
    self.present_preview(surface, finished, frame, rows)
  }

  fn present_preview(
    &mut self,
    surface: &mut Surface,
    finished: &mut Option<DrawingSender>,
    frame: PreparedCard,
    rows: u64,
  ) -> Result<Option<Preview>, SurfaceError> {
    let PreparedCard {
      part,
      shapes,
      pixels: stored,
      fixed,
    } = frame;
    let mut prepared = Some(stored);
    let mut painted = Rendered::No;
    let visible = surface.perform(Surface::draw_prepared_layer(
      part,
      finished,
      (&mut prepared, &mut painted),
      |used, pixels, raster_size, _scale| {
        *used = Rendered::Yes;

        paint_region(pixels, raster_size, (part, &shapes))
      },
    ))?;

    match visible {
      Visible::Yes => {
        let panel = Panelled {
          shapes: shapes.clone(),
          touching: Vec::new(),
          moving: None,
          scrollbar: None,
        };

        match prepared {
          Some(pixels) => {
            let Ok(()) = published(
              &self.remember,
              PreparedCard {
                part,
                shapes,
                pixels,
                fixed,
              },
            );
          }
          None => {}
        }

        Ok(Some(Preview {
          panel,
          rows,
          painted,
        }))
      }
      Visible::NotYet => {
        self.previous = prepared.map(|pixels| PreparedCard {
          part,
          shapes,
          pixels,
          fixed,
        });

        Ok(None)
      }
    }
  }

  pub(super) fn draw(
    self,
    surface: &mut Surface,
    (part, panel, fixed): (Part, &Panelled, Option<Fixed>),
    finished: &mut Option<DrawingSender>,
  ) -> Result<Visible, SurfaceError> {
    let mut painted = Rendered::No;
    let paint =
      |pixels: &mut [u8], device, _scale| paint_region(pixels, device, (part, &panel.shapes));
    let Ok(scale) = surface.scale();
    let Ok(device) = scale.device(part.size);
    let Ok(mode) = drawing_mode(panel, device);

    match mode {
      DrawingMode::Backdrop => {
        return surface.perform(Surface::draw_layer_on_backdrop(part, finished, paint));
      }
      DrawingMode::Prepared => {}
    }

    let matching = self
      .previous
      .reject(|held| (&held.part, &held.shapes) != (&part, &panel.shapes))
      .reject(|held| held.pixels.size() != Ok(device));
    let Ok(mut saved) = Reusable::from_previous(matching);
    let visible = surface.perform(Surface::draw_prepared_layer(
      part,
      finished,
      (&mut saved.pixels, &mut painted),
      |state, pixels, raster_size, raster_scale| {
        *state = Rendered::Yes;

        paint(pixels, raster_size, raster_scale)
      },
    ))?;

    match (visible, painted) {
      (Visible::Yes, Rendered::No) => {
        let Ok(()) = crate::opening::counted("prepared_frame", 1);
      }
      (Visible::Yes, Rendered::Yes) | (Visible::NotYet, _) => {}
    }

    let Ok(()) = saved.publish((part, panel, fixed), visible, self.remember);

    Ok(visible)
  }
}

pub(super) enum Rendered {
  Yes,
  No,
}

struct Reusable {
  previous_shapes: Option<Vec<Shape>>,
  pixels: Option<PreparedFrame>,
}

impl Reusable {
  fn from_previous(previous: Option<PreparedCard>) -> Result<Self, Never> {
    Ok(match previous {
      Some(held) => Self {
        previous_shapes: Some(held.shapes),
        pixels: Some(held.pixels),
      },
      None => Self {
        previous_shapes: None,
        pixels: None,
      },
    })
  }

  fn publish(
    self,
    (part, panel, fixed): (Part, &Panelled, Option<Fixed>),
    visible: Visible,
    remember: SyncSender<PreparedCard>,
  ) -> Result<(), Never> {
    let pixels = match (visible, self.pixels) {
      (Visible::Yes, Some(pixels)) => pixels,
      (Visible::NotYet, _) | (Visible::Yes, None) => return Ok(()),
    };
    let shapes = match self.previous_shapes {
      Some(shapes) => shapes,
      None => panel.shapes.clone(),
    };

    published(
      &remember,
      PreparedCard {
        part,
        shapes,
        pixels,
        fixed,
      },
    )
  }
}

fn published(remember: &SyncSender<PreparedCard>, frame: PreparedCard) -> Result<(), Never> {
  match remember.try_send(frame) {
    Ok(()) => {}
    Err(TrySendError::Disconnected(returned) | TrySendError::Full(returned)) => drop(returned),
  }

  Ok(())
}
