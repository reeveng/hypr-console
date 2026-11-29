//! Draw an activity dashboard and its pointer targets from the same layout.

mod browsing;
mod data;
mod theme;

use std::cmp::Ordering;
use std::num::NonZeroI32;

use console_core_color::Oklch;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, whole_i32};
use console_core_shapes::{Clip, Shape};
use console_draw_surface::Keysym;

use console_panel_user_interface_canvas::canvas::{
  Align, Area, AreaLayout, Canvas, Face, FocusDirection, Interaction, ROW_RADIUS, RowTone, Style,
};
use console_panel_user_interface_icons::marks;
use console_panel_user_interface_list::list::{self, Label};
use console_panel_user_interface_strip::strip;

pub use data::{
  Action, BrowserHistory, Coverage, Day, Kind, Lane, LaneView, Page, Period, Recorder, Refresh,
  Scope, Source, View, VisitedPage, duration,
};
pub use theme::Theme;

const FOOTER: i32 = 36;
const ROW: i32 = strip::HEIGHT;
const FILTER_WIDTH: i32 = 86;
const FILTER_STRIDE: i32 = FILTER_WIDTH.saturating_add(strip::GAP);
const SCOPE_WIDTH: i32 = FILTER_STRIDE.saturating_mul(3);

pub const WINDOW_SIZE: Size<u32> = Size {
  width: 1080,
  height: 760,
};

pub enum Press {
  Activate(Action),
  MoveWindow,
  Ignore,
}

pub fn press(frame: &Frame, at: Point<f64>) -> std::result::Result<Press, Never> {
  let Ok(action) = frame.targets.action(at);
  Ok(match action {
    Some(requested) => Press::Activate(requested),
    None => match (0.0..f64::from(strip::CONTENT_TOP))
      .contains(&at.y)
      .then_some(())
    {
      Some(()) => Press::MoveWindow,
      None => Press::Ignore,
    },
  })
}

pub enum KeyAction {
  Activate(Action),
  Focus(FocusDirection),
  Scroll(i32),
  Ignore,
}

pub fn keyboard(
  key: Keysym,
  page: Page,
  focus: Option<Action>,
) -> std::result::Result<KeyAction, Never> {
  use KeyAction::{Activate, Focus, Ignore, Scroll};

  Ok(match (key, page) {
    (Keysym::Escape | Keysym::q, _) => Activate(Action::Close),
    (Keysym::o, _) => Activate(Action::Page(Page::Overview)),
    (Keysym::t, _) => Activate(Action::Page(Page::Timeline)),
    (Keysym::b, _) => Activate(Action::Page(Page::BrowserHistory)),
    (Keysym::_1, _) => Activate(Action::Scope(Scope::Today)),
    (Keysym::_7, _) => Activate(Action::Scope(Scope::Week)),
    (Keysym::_3, _) => Activate(Action::Scope(Scope::Month)),
    (Keysym::Left, Page::Timeline) => Activate(Action::Step(-1)),
    (Keysym::Right, Page::Timeline) => Activate(Action::Step(1)),
    (Keysym::Return | Keysym::KP_Enter | Keysym::space, _) => match focus {
      Some(action) => Activate(action),
      None => Ignore,
    },
    (Keysym::Tab, _) => Focus(FocusDirection::Next),
    (Keysym::ISO_Left_Tab, _) => Focus(FocusDirection::Previous),
    (Keysym::Down, _) => Scroll(45),
    (Keysym::Up, _) => Scroll(-45),
    (Keysym::Page_Down, _) => Scroll(270),
    (Keysym::Page_Up, _) => Scroll(-270),
    _ => Ignore,
  })
}

pub type Frame = console_panel_user_interface_canvas::canvas::Frame<Action>;

struct Scene<'a> {
  canvas: Canvas<Action>,
  app: &'a View<'a>,
  palette: Theme,
  viewport: Area,
}

impl<'a> Scene<'a> {
  fn new(app: &'a View<'a>, window: Area, colors: Theme) -> std::result::Result<Self, Never> {
    let style = Style::from(&colors.chrome);
    let interaction = Interaction {
      focus: app.focus,
      hover: app.hover,
    };
    let Ok(mut canvas) = Canvas::new(window, style, interaction);
    let Ok(()) = canvas.panel(window, colors.ground, 0, None);
    Ok(Self {
      canvas,
      app,
      palette: colors,
      viewport: window,
    })
  }

  fn text(
    &mut self,
    area: Area,
    text: &str,
    style: TextStyle,
    ink: Oklch,
    align: Align,
  ) -> Result<(), Never> {
    let Ok(height) = style.height();
    let face = match style {
      TextStyle::Title | TextStyle::Headline => Face::Medium,
      TextStyle::Body | TextStyle::Callout | TextStyle::Footnote | TextStyle::Caption => {
        Face::Body
      }
    };

    self.canvas.text(area, text, height, face, ink, align)
  }

  fn rows_on_screen(
    &self,
    origin: Point<i32>,
    stride: i32,
  ) -> Result<std::ops::Range<u32>, Never> {
    let Ok(bottom) = self.viewport.bottom();
    let top = self.viewport.origin.y;
    let before = top.saturating_sub(origin.y).max(0).saturating_div(stride);
    let after = bottom
      .saturating_sub(origin.y)
      .max(0)
      .saturating_div(stride)
      .saturating_add(1);

    Ok(before.unsigned_abs()..after.unsigned_abs())
  }
}

#[must_use]
pub fn draw(
  app: &View<'_>,
  room: Size<u32>,
  colors: Theme,
) -> core::result::Result<Frame, console_core_never::Never> {
  let width = u32::cast_signed(room.width);
  let height = u32::cast_signed(room.height);
  let whole = Area {
    origin: Point { x: 0, y: 0 },
    size: Size { width, height },
  };
  let Ok(mut scene) = Scene::new(app, whole, colors);
  let Ok(chrome) = strip::window_area(width);
  let Ok(()) = header(&mut scene, chrome);

  match bool::then_some(width < 300 || height < 155, ()) {
    Some(()) => {
      let below_header = Area {
        origin: Point {
          x: 0,
          y: strip::CONTENT_TOP,
        },
        size: Size {
          width,
          height: height.saturating_sub(strip::CONTENT_TOP),
        },
      };
      let Ok(()) = scene.text(
        below_header,
        "Enlarge the window to see activity",
        TextStyle::Callout,
        colors.quiet,
        Align::Center,
      );
      return Ok(scene.canvas.frame);
    }
    None => {}
  }

  let padding = strip::WINDOW_INSET;
  let footer_height = match app.page {
    Page::Overview | Page::Timeline => FOOTER,
    Page::BrowserHistory => 0,
  };
  let content = i32::wrapping_sub(width, i32::wrapping_mul(2, padding)).min(1070);
  let x = i32::wrapping_div(i32::wrapping_sub(width, content), 2);
  let top = strip::CONTENT_TOP;
  let page = Area {
    origin: Point { x, y: top },
    size: Size {
      width: content,
      height: i32::wrapping_sub(i32::wrapping_sub(height, top), footer_height),
    },
  };
  let Ok(end) = draw_page(&mut scene, page, whole);
  let overflow = i32::wrapping_sub(i32::wrapping_add(i32::wrapping_add(end, app.scroll), 12), {
    let Ok(explicit_value) = page.bottom();
    explicit_value
  })
  .max(0);
  scene.canvas.frame.max_scroll = overflow;
  scene.canvas.frame.shapes.push(Shape::Clip(Clip::Lifted));

  match bool::then_some(overflow > 0, ()) {
    Some(()) => {
      let rail = page.size.height.max(1);
      let thumb = match rail
        .saturating_mul(rail)
        .checked_div(rail.saturating_add(overflow))
      {
        Some(length) => length.clamp(18.min(rail), rail),
        None => rail,
      };
      let travel = rail.saturating_sub(thumb);
      let scroll = travel.saturating_mul(app.scroll.min(overflow));
      let offset = match scroll.checked_div(overflow) {
        Some(offset) => offset,
        None => 0,
      };
      let y = page.origin.y.saturating_add(offset);
      let Ok(()) = scene.canvas.panel(
        Area {
          origin: Point {
            x: i32::wrapping_sub(width, 7),
            y,
          },
          size: Size {
            width: 2,
            height: thumb,
          },
        },
        colors.rule,
        1,
        None,
      );
    }
    None => {}
  }

  match app.page {
    Page::Overview | Page::Timeline => {
      let Ok(()) = footer(
        &mut scene,
        Area {
          origin: Point {
            x,
            y: height.saturating_sub(FOOTER),
          },
          size: Size {
            width: content,
            height: FOOTER,
          },
        },
      );
    }
    Page::BrowserHistory => {}
  }

  Ok(scene.canvas.frame)
}

fn draw_page(scene: &mut Scene<'_>, page: Area, window: Area) -> std::result::Result<i32, Never> {
  let Ok(()) = scene.canvas.clip(Area {
    origin: Point {
      x: window.origin.x,
      y: page.origin.y,
    },
    size: Size {
      width: window.size.width,
      height: page.size.height,
    },
  });
  scene.viewport = page;
  let lead = strip::GAP;
  let column = Area {
    origin: Point {
      y: i32::wrapping_sub(i32::wrapping_add(page.origin.y, lead), scene.app.scroll),
      ..page.origin
    },
    size: Size {
      height: i32::wrapping_sub(page.size.height, lead),
      ..page.size
    },
  };

  match scene.app.page {
    Page::Overview => overview(scene, column),
    Page::BrowserHistory => browsing::draw(scene, column),
    Page::Timeline => timeline(scene, column),
  }
}

fn header(scene: &mut Scene<'_>, area: Area) -> std::result::Result<(), Never> {
  let (selected, previous, next) = match scene.app.page {
    Page::Overview => (0, Page::Overview, Page::Timeline),
    Page::Timeline => (1, Page::Overview, Page::BrowserHistory),
    Page::BrowserHistory => (2, Page::Timeline, Page::BrowserHistory),
  };

  strip::header(
    &mut scene.canvas,
    area,
    &strip::Header {
      title: "",
      tabs: &["Overview", "Timeline", "History"],
      selected,
      select: |index| match index {
        0 => Action::Page(Page::Overview),
        1 => Action::Page(Page::Timeline),
        _ => Action::Page(Page::BrowserHistory),
      },
      previous: Action::PageArrow(previous),
      next: Action::PageArrow(next),
      close: Action::Close,
    },
    &scene.palette.chrome,
  )
}

fn footer(scene: &mut Scene<'_>, area: Area) -> std::result::Result<(), Never> {
  let colors = scene.palette;
  let Area {
    origin: Point { x, .. },
    size: Size { width, .. },
  } = area;
  let Ok(()) = scene.canvas.line(
    Point {
      x: area.origin.x,
      y: area.origin.y,
    },
    area.size.width,
  );
  let (status, interval) = match scene.app.recorder {
    Recorder::Stale { interval } => ("Recorder hasn’t updated", interval),
    Recorder::Current { status, interval } => {
      let message = match status {
        "No tracked window in focus" => "Paused while viewing",
        other => other,
      };
      (message, interval)
    }
    Recorder::Waiting { interval } => ("Waiting for recorder", interval),
  };
  let displayed_status = match scene.app.problem {
    Some(problem) => problem,
    None => status,
  };
  let label = match interval {
    60 => "Sampled every minute".to_owned(),
    seconds => {
      let Ok(minutes) = duration(seconds);
      format!("Sampled every {minutes}")
    }
  };
  let half = i32::wrapping_div(width, 2);
  let Ok(()) = scene.text(
    Area {
      origin: Point {
        x,
        y: area.origin.y,
      },
      size: Size {
        width: half,
        height: area.size.height,
      },
    },
    &label,
    TextStyle::Caption,
    colors.quiet,
    Align::Left,
  );
  let Ok(()) = scene.text(
    Area {
      origin: Point {
        x: i32::wrapping_add(x, half),
        y: area.origin.y,
      },
      size: Size {
        width: i32::wrapping_sub(width, half),
        height: area.size.height,
      },
    },
    displayed_status,
    TextStyle::Caption,
    colors.quiet,
    Align::Right,
  );
  Ok(())
}

fn kind_buttons(scene: &mut Scene<'_>, anchor: Point<i32>) -> Result<(), Never> {
  filters(
    scene,
    anchor,
    Kind::CHOICES
      .into_iter()
      .map(|(kind, label)| (Action::Kind(kind), label)),
    Action::Kind(scene.app.kind),
  )
}

fn filters(
  scene: &mut Scene<'_>,
  anchor: Point<i32>,
  choices: impl DoubleEndedIterator<Item = (Action, &'static str)>,
  selected: Action,
) -> Result<(), Never> {
  for (position, (action, label)) in (1_i32..).zip(choices.rev()) {
    let area = Area {
      origin: Point {
        x: anchor
          .x
          .saturating_add(strip::GAP)
          .saturating_sub(position.saturating_mul(FILTER_STRIDE)),
        y: anchor.y,
      },
      size: Size {
        width: FILTER_WIDTH,
        height: strip::HEIGHT,
      },
    };
    let button = match (action == selected).then_some(()) {
      Some(()) => strip::Button::Primary(action),
      None => strip::Button::Ready(action),
    };
    let Ok(()) = button.place(&mut scene.canvas, area, label, &scene.palette.chrome);
  }

  Ok(())
}

struct Bar {
  day: u32,
  seconds: u64,
  title: String,
  label: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChartDensity {
  Compact,
  Comfortable,
}

impl From<bool> for ChartDensity {
  fn from(compact: bool) -> Self {
    match compact {
      true => Self::Compact,
      false => Self::Comfortable,
    }
  }
}

#[must_use]
fn bars(
  app: &View<'_>,
  start: u32,
  density: ChartDensity,
) -> core::result::Result<Vec<Bar>, console_core_never::Never> {
  let Ok(today) = app.source.day(app.current_day);
  let last_day = match today {
    Some(day) => day,
    None => return Ok(Vec::new()),
  };

  match bool::then_some(app.scope == Scope::Today, ()) {
    Some(()) => {
      let ticks = app.today_ticks;
      return Ok(
        ticks
          .iter()
          .zip(
            ticks
              .iter()
              .skip(1)
              .map(|(seconds, _)| *seconds)
              .chain([last_day.period.end]),
          )
          .enumerate()
          .map(|(index, ((start_2, label), end))| {
            let Ok(position) = fitted::<_, u32>(index);
            let skip = density == ChartDensity::Compact && position.wrapping_rem(2) == 1;
            let label_2 = match skip.then_some(()) {
              Some(()) => String::new(),
              None => label.clone(),
            };
            let period = Period {
              start: *start_2,
              end,
            };
            let Ok(seconds) = app.source.total(period);
            Bar {
              day: app.current_day,
              seconds,
              title: label.clone(),
              label: label_2,
            }
          })
          .collect(),
      );
    }
    None => {}
  }

  Ok(
    (start..=app.current_day)
      .filter_map(|day_number| {
        let Ok(available) = app.source.day(day_number);
        let day = available?;
        let label = match app.scope {
          Scope::Week => day.weekday.to_owned(),
          Scope::Month => match day_number.wrapping_sub(start).wrapping_rem(7) {
            0 => {
              let Ok(label) = day.short();
              label
            }
            _ => String::new(),
          },
          Scope::Today => String::new(),
        };
        let Ok(seconds) = app.source.total(day.period);
        Some(Bar {
          day: day_number,
          seconds,
          title: day.title.to_owned(),
          label,
        })
      })
      .collect(),
  )
}

fn overview(
  scene: &mut Scene<'_>,
  column: Area,
) -> core::result::Result<i32, console_core_never::Never> {
  let app = scene.app;
  let Ok(day_count) = app.scope.days();
  let start = app.current_day.wrapping_add(1).saturating_sub(day_count);
  let Ok(earliest) = app.source.day(start);
  let Ok(latest) = app.source.day(app.current_day);
  let (first_day, today_day) = match (earliest, latest) {
    (Some(first), Some(today)) => (first, today),
    (None, _) | (Some(_), None) => return Ok(column.origin.y),
  };
  let range = Period {
    start: first_day.period.start,
    end: today_day.period.end,
  };
  let days = OverviewPeriod {
    start,
    first: first_day,
    last: today_day,
    range,
  };
  let Ok(ranked_area) = overview_summary(scene, column, &days);
  rank_summary(
    scene,
    ranked_area,
    range,
    ChartDensity::from(column.size.width < 640),
  )
}

struct OverviewPeriod<'a> {
  start: u32,
  first: Day<'a>,
  last: Day<'a>,
  range: Period,
}

fn overview_summary(
  scene: &mut Scene<'_>,
  column: Area,
  days: &OverviewPeriod<'_>,
) -> Result<Area, Never> {
  let Ok(top) = overview_heading(scene, column, days);
  let chart = Area {
    origin: Point {
      y: top,
      ..column.origin
    },
    size: Size {
      height: column.size.height.saturating_div(3).clamp(55, 140),
      ..column.size
    },
  };
  let Ok(series) = bars(
    scene.app,
    days.start,
    ChartDensity::from(column.size.width < 640),
  );
  let Ok(()) = trend(scene, chart, &series);
  let Ok(bottom) = chart.bottom();

  Ok(Area {
    origin: Point {
      y: bottom.saturating_add(36),
      ..column.origin
    },
    ..column
  })
}

fn overview_heading(
  scene: &mut Scene<'_>,
  column: Area,
  days: &OverviewPeriod<'_>,
) -> Result<i32, Never> {
  let Ok(right) = column.right();
  let (title_width, filters_top) = match (column.size.width < 470).then_some(()) {
    Some(()) => (column.size.width, column.origin.y.saturating_add(54)),
    None => (
      column.size.width.saturating_sub(SCOPE_WIDTH),
      column.origin.y,
    ),
  };
  let Ok(()) = scope_choices(
    scene,
    Point {
      x: right,
      y: filters_top,
    },
  );
  let Ok(seconds) = scene.app.source.total(days.range);
  let Ok(time_spent) = duration(seconds);
  let title = format!("{time_spent} in focus");
  let Ok(()) = scene.text(
    Area {
      size: Size {
        width: title_width,
        height: 28,
      },
      ..column
    },
    &title,
    TextStyle::Headline,
    scene.palette.ink,
    Align::Left,
  );
  let Ok(first) = days.first.short();
  let Ok(last) = days.last.short();
  let range = match (days.start == scene.app.current_day).then_some(()) {
    Some(()) => days.last.title.to_owned(),
    None => format!("{first} – {last}"),
  };
  let Ok(()) = scene.text(
    Area {
      origin: Point {
        y: column.origin.y.saturating_add(28),
        ..column.origin
      },
      size: Size {
        width: title_width,
        height: 23,
      },
    },
    &range,
    TextStyle::Footnote,
    scene.palette.quiet,
    Align::Left,
  );

  Ok(filters_top.saturating_add(strip::HEIGHT).saturating_add(32))
}

fn scope_choices(scene: &mut Scene<'_>, anchor: Point<i32>) -> Result<(), Never> {
  filters(
    scene,
    anchor,
    Scope::CHOICES
      .into_iter()
      .map(|(scope, label)| (Action::Scope(scope), label)),
    Action::Scope(scene.app.scope),
  )
}

fn rank_summary(
  scene: &mut Scene<'_>,
  area: Area,
  range: Period,
  density: ChartDensity,
) -> std::result::Result<i32, Never> {
  let Ok(first) = rank_heading(scene, area);
  let app = scene.app;
  let left = area.origin.x;
  let Ok(ranked) = app.source.lanes(range, app.kind, LaneView::Overview);

  let high = match ranked.first().map(|lane| lane.total) {
    Some(high) => high,
    None => {
      let Ok(()) = empty(
        scene,
        Area {
          origin: Point {
            x: left,
            y: i32::wrapping_add(first, 10),
          },
          size: Size {
            width: area.size.width,
            height: 48,
          },
        },
        app.kind,
        EmptyPeriod::Range,
      );
      return Ok(i32::wrapping_add(first, 67));
    }
  };

  let Ok(visible) = scene.rows_on_screen(Point { x: left, y: first }, ROW);
  let Ok(skip) = index(visible.start);
  let Ok(take) = index(visible.end.saturating_sub(visible.start));

  for (position, lane) in ranked.iter().enumerate().skip(skip).take(take) {
    let Ok(row) = fitted::<_, i32>(position);
    let y = first.saturating_add(row.saturating_mul(ROW));
    let strip = Area {
      origin: Point { x: left, y },
      size: Size {
        width: area.size.width,
        height: ROW.saturating_sub(strip::GAP),
      },
    };
    let Ok(()) = ranked_lane(scene, strip, lane, RankScale { high, density });
  }

  let Ok(count) = fitted::<_, i32>(ranked.len());
  Ok(first.saturating_add(count.saturating_mul(ROW)))
}

fn rank_heading(scene: &mut Scene<'_>, area: Area) -> Result<i32, Never> {
  let Ok(right) = area.right();
  let (title_width, filters_top) = match (area.size.width < 375).then_some(()) {
    Some(()) => (area.size.width, area.origin.y.saturating_add(32)),
    None => (
      area
        .size
        .width
        .saturating_sub(FILTER_STRIDE.saturating_mul(2)),
      area.origin.y,
    ),
  };
  let title = match scene.app.kind {
    Kind::Apps => "Most used apps",
    Kind::Websites => "Most time on websites",
  };
  let Ok(()) = scene.text(
    Area {
      size: Size {
        width: title_width,
        height: 32,
      },
      ..area
    },
    title,
    TextStyle::Headline,
    scene.palette.ink,
    Align::Left,
  );
  let Ok(()) = kind_buttons(
    scene,
    Point {
      x: right,
      y: filters_top,
    },
  );

  Ok(
    filters_top
      .saturating_add(strip::HEIGHT)
      .saturating_add(strip::GAP),
  )
}

struct RankScale {
  high: u64,
  density: ChartDensity,
}

fn ranked_lane(
  scene: &mut Scene<'_>,
  strip: Area,
  lane: &Lane<'_>,
  scale: RankScale,
) -> std::result::Result<(), Never> {
  let colors = scene.palette;
  let Ok(row_colors) = RowTone::Normal.colors(&colors.chrome);
  let Ok(()) = scene.canvas.panel(strip, row_colors.fill, ROW_RADIUS, None);
  let inset = strip::PAD.saturating_mul(2);
  let left = strip.origin.x.saturating_add(inset);
  let y = strip.origin.y;
  let Ok(edge) = strip.right();
  let right = edge.saturating_sub(inset);
  let RankScale { high, density } = scale;
  let label_width = i32::wrapping_div(
    i32::wrapping_mul(
      i32::wrapping_sub(i32::wrapping_sub(right, left), 72),
      match (density == ChartDensity::Compact).then_some(()) {
        Some(()) => 65,
        None => 45,
      },
    ),
    100,
  );
  let track = Area {
    origin: Point {
      x: i32::wrapping_add(i32::wrapping_add(left, label_width), 10),
      y: y.saturating_add(strip.size.height.saturating_sub(4).saturating_div(2)),
    },
    size: Size {
      width: i32::wrapping_sub(
        i32::wrapping_sub(i32::wrapping_sub(right, left), label_width),
        89,
      ),
      height: 4,
    },
  };
  let Ok(()) = list::label(
    &mut scene.canvas,
    Area {
      origin: Point { x: left, y },
      size: Size {
        width: label_width,
        height: strip.size.height,
      },
    },
    Label {
      title: lane.label,
      detail: "",
    },
    &row_colors,
  );
  let proportion = Proportion {
    value: lane.total,
    maximum: high,
  };
  let Ok(()) = rank_bar(scene, track, proportion);
  let Ok(time_spent) = duration(lane.total);
  let Ok(()) = scene.text(
    Area {
      origin: Point {
        x: i32::wrapping_sub(right, 69),
        y,
      },
      size: Size {
        width: 69,
        height: strip.size.height,
      },
    },
    &time_spent,
    TextStyle::Footnote,
    row_colors.quiet,
    Align::Right,
  );
  Ok(())
}

fn rank_bar(
  scene: &mut Scene<'_>,
  track: Area,
  proportion: Proportion,
) -> std::result::Result<(), Never> {
  let Ok(()) = scene.canvas.panel(track, scene.palette.lifted, 2, None);
  let Ok(width) = scaled(proportion, track.size.width);
  scene.canvas.panel(
    Area {
      size: Size {
        width: width.max(2),
        ..track.size
      },
      ..track
    },
    scene.palette.bars,
    2,
    None,
  )
}

struct Proportion {
  value: u64,
  maximum: u64,
}

#[must_use]
fn scaled(
  proportion: Proportion,
  pixels: i32,
) -> core::result::Result<i32, console_core_never::Never> {
  let Ok(amount) = proportion.value.float();
  let Ok(limit) = proportion.maximum.max(1).float();
  let Ok(scaled) = whole_i32(amount / limit * f64::from(pixels.max(0)));

  Ok(scaled)
}

fn trend(
  scene: &mut Scene<'_>,
  area: Area,
  bars: &[Bar],
) -> core::result::Result<(), console_core_never::Never> {
  let colors = scene.palette;
  let width = area.size.width.max(1);
  let Ok(bar_count) = fitted::<_, i32>(bars.len());
  let plateau = match bars.iter().map(|bar| bar.seconds).max() {
    Some(present) => present,
    None => 0,
  };
  let Ok(bottom) = area.bottom();
  let Ok(()) = scene.canvas.line(
    Point {
      x: area.origin.x,
      y: bottom,
    },
    width,
  );
  let filled = bars.iter().any(|bar| bar.seconds != 0);

  match bool::then_some(!filled, ()) {
    Some(()) => {
      let Ok(()) = scene.text(
        area,
        "Daily activity will appear as you use your apps",
        TextStyle::Footnote,
        colors.quiet,
        Align::Center,
      );
    }
    None => {}
  }

  let counts = match NonZeroI32::new(bar_count) {
    Some(count) => count,
    None => return Ok(()),
  };
  let chart = TrendChart {
    area,
    width,
    counts,
    plateau,
  };

  for (position, bar) in bars.iter().enumerate() {
    let Ok(number) = fitted::<_, u32>(position);
    let Ok(()) = trend_bar(scene, &chart, number, bar);
  }

  Ok(())
}

struct TrendChart {
  area: Area,
  width: i32,
  counts: NonZeroI32,
  plateau: u64,
}

fn trend_bar(
  scene: &mut Scene<'_>,
  chart: &TrendChart,
  number: u32,
  bar: &Bar,
) -> std::result::Result<(), Never> {
  let TrendChart {
    area,
    width,
    plateau,
    ..
  } = *chart;
  let colors = scene.palette;
  let Ok(hit) = trend_column(chart, number);
  let action = Action::Chart {
    day: bar.day,
    slot: number,
  };
  let hover = scene.app.hover == Some(action);
  let focus = scene.app.focus == Some(action);
  let is_today = bar.day == scene.app.current_day && scene.app.scope != Scope::Today;
  let ratio = Proportion {
    value: bar.seconds,
    maximum: plateau,
  };
  let Ok(scaled_height) = scaled(ratio, i32::wrapping_sub(area.size.height, 10));
  let height = scaled_height.max(2);
  let space = hit.size.width;
  let bar_width = i32::wrapping_div(i32::wrapping_mul(space, 54), 100).clamp(3, 69);
  let x = i32::wrapping_add(
    hit.origin.x,
    i32::wrapping_div(i32::wrapping_sub(space, bar_width), 2),
  );
  let ink = match (bar.seconds, hover || focus || is_today) {
    (0, _) => colors.rule,
    (_, true) => colors.accent,
    _ => colors.bars,
  };
  let Ok(bottom) = area.bottom();
  let Ok(()) = scene.canvas.panel(
    Area {
      origin: Point {
        x,
        y: i32::wrapping_sub(bottom, height),
      },
      size: Size {
        width: bar_width,
        height,
      },
    },
    ink,
    5,
    None,
  );

  match bool::then_some(focus, ()) {
    Some(()) => {
      let Ok(area_bottom) = area.bottom();
      let Ok(()) = scene.canvas.panel(
        Area {
          origin: Point {
            x,
            y: i32::wrapping_add(area_bottom, 3),
          },
          size: Size {
            width: bar_width,
            height: 1,
          },
        },
        colors.accent,
        0,
        None,
      );
    }
    None => {}
  }

  let Ok(()) = trend_bar_label(scene, chart, hit, &bar.label);
  let Ok(()) = scene.canvas.hit(hit, action);

  match ((hover || focus) && width >= 510).then_some(()) {
    Some(()) => {
      let Ok(time_spent) = duration(bar.seconds);
      let detail = format!("{}  ·  {time_spent}", bar.title);
      let Ok(()) = scene.text(
        Area {
          origin: Point {
            x: area.origin.x,
            y: i32::wrapping_sub(area.origin.y, 30),
          },
          size: Size { width, height: 22 },
        },
        &detail,
        TextStyle::Caption,
        colors.ink,
        Align::Right,
      );
    }
    None => {}
  }

  Ok(())
}

fn trend_column(chart: &TrendChart, number: u32) -> std::result::Result<Area, Never> {
  let TrendChart {
    area,
    width,
    counts,
    ..
  } = *chart;
  let Ok(bar_index) = fitted::<_, i32>(number);
  let x = area
    .origin
    .x
    .wrapping_add(bar_index.wrapping_mul(width).wrapping_div(counts.get()));
  let next = area.origin.x.wrapping_add(
    bar_index
      .wrapping_add(1)
      .wrapping_mul(width)
      .wrapping_div(counts.get()),
  );
  Ok(Area {
    origin: Point { x, ..area.origin },
    size: Size {
      width: i32::wrapping_sub(next, x),
      height: i32::wrapping_add(area.size.height, 27),
    },
  })
}

fn trend_bar_label(
  scene: &mut Scene<'_>,
  chart: &TrendChart,
  column: Area,
  label: &str,
) -> std::result::Result<(), Never> {
  let (x, w, align) = match chart.counts.get().cmp(&8) {
    Ordering::Greater => {
      let Ok(right) = chart.area.right();
      let width = 43.min(right.saturating_sub(column.origin.x));

      (i32::wrapping_add(column.origin.x, 3), width, Align::Left)
    }
    Ordering::Less | Ordering::Equal => (column.origin.x, column.size.width, Align::Center),
  };
  let Ok(bottom) = chart.area.bottom();
  scene.text(
    Area {
      origin: Point {
        x,
        y: i32::wrapping_add(bottom, 7),
      },
      size: Size {
        width: w,
        height: 22,
      },
    },
    label,
    TextStyle::Caption,
    scene.palette.quiet,
    align,
  )
}

enum EmptyPeriod {
  Day,
  Range,
}

fn empty(
  scene: &mut Scene<'_>,
  area: Area,
  kind: Kind,
  period: EmptyPeriod,
) -> std::result::Result<(), Never> {
  let title = match (kind, period) {
    (Kind::Apps, EmptyPeriod::Day) => "No foreground time on this day",
    (Kind::Apps, EmptyPeriod::Range) => "No foreground time in this range yet",
    (Kind::Websites, EmptyPeriod::Day) => "No websites tracked on this day",
    (Kind::Websites, EmptyPeriod::Range) => "No websites tracked in this range",
  };
  let Ok(()) = scene.text(
    Area {
      origin: area.origin,
      size: Size {
        width: area.size.width,
        height: 24,
      },
    },
    title,
    TextStyle::Callout,
    scene.palette.ink,
    Align::Left,
  );

  Ok(match bool::then_some(kind == Kind::Websites, ()) {
    Some(()) => {
      let Ok(()) = scene.text(
        Area {
          origin: Point {
            x: area.origin.x,
            y: i32::wrapping_add(area.origin.y, 24),
          },
          size: Size {
            width: area.size.width,
            height: 24,
          },
        },
        "Website time requires the browser companion.",
        TextStyle::Caption,
        scene.palette.quiet,
        Align::Left,
      );
    }
    None => {}
  })
}

fn timeline(
  scene: &mut Scene<'_>,
  column: Area,
) -> core::result::Result<i32, console_core_never::Never> {
  let app = scene.app;
  let Ok(selected) = app.source.day(app.day);
  let day = match selected {
    Some(day) => day,
    None => return Ok(column.origin.y),
  };
  let range = day.period;
  let Ok(panel_y) = timeline_heading(scene, column, &day, range);
  timeline_panel(
    scene,
    Area {
      origin: Point {
        y: panel_y,
        ..column.origin
      },
      size: column.size,
    },
    range,
  )
}

fn timeline_heading(
  scene: &mut Scene<'_>,
  column: Area,
  day: &Day<'_>,
  range: Period,
) -> std::result::Result<i32, Never> {
  let app = scene.app;
  let colors = scene.palette;
  let short = column.size.height < 370;
  let heading = Area {
    origin: Point {
      x: i32::wrapping_add(column.origin.x, 5),
      y: i32::wrapping_add(
        column.origin.y,
        match bool::then_some(short, ()) {
          Some(()) => 1,
          None => 10,
        },
      ),
    },
    size: Size {
      width: i32::wrapping_sub(column.size.width, 10),
      height: match bool::then_some(short, ()) {
        Some(()) => 35,
        None => 46,
      },
    },
  };
  let arrow_y = i32::wrapping_add(
    heading.origin.y,
    match bool::then_some(short, ()) {
      Some(()) => 1,
      None => 7,
    },
  );
  let area = Area {
    origin: heading.origin,
    size: Size {
      width: heading
        .size
        .width
        .saturating_sub(strip::HEIGHT.saturating_mul(2).saturating_add(strip::GAP)),
      height: heading.size.height,
    },
  };
  let Ok(()) = scene.text(area, day.title, TextStyle::Title, colors.ink, Align::Left);
  let Ok(seconds) = app.source.total(range);
  let Ok(time_spent) = duration(seconds);
  let total = format!("{time_spent} in focus");
  let Ok(bottom) = heading.bottom();
  let Ok(()) = scene.text(
    Area {
      origin: Point {
        y: bottom,
        ..heading.origin
      },
      size: Size {
        width: heading.size.width,
        height: 23,
      },
    },
    &total,
    TextStyle::Footnote,
    colors.quiet,
    Align::Left,
  );
  let Ok(()) = timeline_day_buttons(scene, heading, arrow_y);

  let panel_y = i32::wrapping_add(
    bottom,
    match bool::then_some(short, ()) {
      Some(()) => 27,
      None => 41,
    },
  );
  Ok(panel_y)
}

fn timeline_day_buttons(scene: &mut Scene<'_>, heading: Area, y: i32) -> Result<(), Never> {
  let Ok(right) = heading.right();
  let previous = (scene.app.day > 0).then_some(Action::Step(-1));
  let next = (scene.app.day < scene.app.current_day).then_some(Action::Step(1));
  let Ok(()) = strip::header_control(
    &mut scene.canvas,
    Point {
      x: right
        .saturating_sub(strip::HEIGHT.saturating_mul(2))
        .saturating_sub(strip::GAP),
      y,
    },
    marks::BEFORE,
    previous,
    &scene.palette.chrome,
  );

  strip::header_control(
    &mut scene.canvas,
    Point {
      x: right.saturating_sub(strip::HEIGHT),
      y,
    },
    marks::AFTER,
    next,
    &scene.palette.chrome,
  )
}

fn timeline_panel(
  scene: &mut Scene<'_>,
  column: Area,
  range: Period,
) -> std::result::Result<i32, Never> {
  let app = scene.app;
  let colors = scene.palette;
  let panel_y = column.origin.y;
  let short = column.size.height < 370;
  let left = i32::wrapping_add(column.origin.x, 22);
  let Ok(column_right) = column.right();
  let right = i32::wrapping_sub(column_right, 22);
  let Ok(lanes) = app.source.lanes(range, app.kind, LaneView::Timeline);
  let row_top = i32::wrapping_add(
    panel_y,
    match bool::then_some(short, ()) {
      Some(()) => 65,
      None => 86,
    },
  );
  let row_height = match bool::then_some(short, ()) {
    Some(()) => 30,
    None => 37,
  };
  let Ok(row_count) = fitted::<_, i32>(lanes.len());
  let plot_end = row_top.wrapping_add(row_count.wrapping_mul(row_height).max(38));
  let end = i32::wrapping_add(
    plot_end,
    match bool::then_some(short, ()) {
      Some(()) => 40,
      None => 51,
    },
  );
  let panel = Area {
    origin: Point {
      x: column.origin.x,
      y: panel_y,
    },
    size: Size {
      width: column.size.width,
      height: i32::wrapping_sub(end, panel_y),
    },
  };
  let Ok(()) = scene.canvas.panel(panel, colors.surface, ROW_RADIUS, None);
  let panel_header = i32::wrapping_add(
    panel_y,
    match bool::then_some(short, ()) {
      Some(()) => 6,
      None => 14,
    },
  );
  let rows = Area {
    origin: Point {
      x: left,
      y: row_top,
    },
    size: Size {
      width: i32::wrapping_sub(right, left),
      height: i32::wrapping_sub(plot_end, row_top),
    },
  };
  let Ok(()) = kind_buttons(
    scene,
    Point {
      x: right,
      y: panel_header,
    },
  );

  match bool::then_some(lanes.is_empty(), ()) {
    Some(()) => {
      let Ok(()) = empty(
        scene,
        Area {
          origin: Point {
            x: rows.origin.x,
            y: i32::wrapping_add(panel_header, 40),
          },
          size: Size {
            width: rows.size.width,
            height: 50,
          },
        },
        app.kind,
        EmptyPeriod::Day,
      );
      return Ok(end);
    }
    None => {}
  }

  let Ok(()) = timeline_tracks(
    scene,
    rows,
    row_height,
    range,
    &lanes,
    ChartDensity::from(column.size.width < 540),
  );
  Ok(end)
}

fn timeline_tracks(
  scene: &mut Scene<'_>,
  rows: Area,
  row_height: i32,
  range: Period,
  lanes: &[Lane<'_>],
  density: ChartDensity,
) -> std::result::Result<(), Never> {
  let left = rows.origin.x;
  let row_top = rows.origin.y;
  let label_width = i32::wrapping_div(i32::wrapping_mul(rows.size.width, 22), 100).clamp(77, 165);
  let plot = Area {
    origin: Point {
      x: i32::wrapping_add(i32::wrapping_add(left, label_width), 10),
      y: row_top,
    },
    size: Size {
      width: i32::wrapping_sub(i32::wrapping_sub(rows.size.width, label_width), 10),
      height: rows.size.height,
    },
  };
  let Ok(range_seconds) = range.seconds();
  let grid = TimelineGrid {
    plot,
    range,
    range_seconds,
  };
  let Ok(()) = timeline_ticks(scene, &grid, density);
  let mut detail = None;

  for (position, lane) in lanes.iter().enumerate() {
    let Ok(number) = fitted::<_, u32>(position);
    let Ok(row) = fitted::<_, i32>(position);
    let y = row_top.wrapping_add(row.wrapping_mul(row_height));
    let layout = TimelineLane {
      area: Area {
        origin: Point { x: left, y },
        size: Size {
          width: rows.size.width,
          height: row_height,
        },
      },
      label_width,
      number,
    };
    let Ok(selected) = timeline_lane(scene, &grid, layout, lane);

    match selected {
      Some(text) => detail = Some(text),
      None => {}
    }
  }

  timeline_footer(scene, rows, detail.as_deref())
}

fn timeline_footer(
  scene: &mut Scene<'_>,
  rows: Area,
  detail: Option<&str>,
) -> std::result::Result<(), Never> {
  let left = rows.origin.x;
  let Ok(plot_end) = rows.bottom();
  let Ok(()) = scene.canvas.line(
    Point {
      x: left,
      y: plot_end,
    },
    rows.size.width,
  );
  let (hint, ink) = match detail {
    Some(hint) => (hint, scene.palette.ink),
    None => (
      "Sampled switches are approximate. Select a segment for its time.",
      scene.palette.quiet,
    ),
  };
  scene.text(
    Area {
      origin: Point {
        x: left,
        y: i32::wrapping_add(plot_end, 10),
      },
      size: Size {
        width: rows.size.width,
        height: 30,
      },
    },
    hint,
    TextStyle::Caption,
    ink,
    Align::Left,
  )
}

struct TimelineGrid {
  plot: Area,
  range: Period,
  range_seconds: u64,
}

impl TimelineGrid {
  fn x(&self, time: u64) -> std::result::Result<i32, Never> {
    let amount = Proportion {
      value: time.saturating_sub(self.range.start),
      maximum: self.range_seconds,
    };
    let Ok(offset) = scaled(amount, self.plot.size.width);
    Ok(self.plot.origin.x.wrapping_add(offset))
  }
}

fn timeline_ticks(
  scene: &mut Scene<'_>,
  grid: &TimelineGrid,
  density: ChartDensity,
) -> std::result::Result<(), Never> {
  let plot = grid.plot;
  let row_top = plot.origin.y;
  let colors = scene.palette;

  for (position, (unix, label)) in scene.app.ticks.iter().enumerate() {
    let Ok(index) = fitted::<_, u32>(position);

    match bool::then_some(
      density == ChartDensity::Compact && index.wrapping_rem(2) == 1,
      (),
    ) {
      Some(()) => {
        continue;
      }
      None => {}
    }

    let Ok(x) = grid.x(*unix);
    let Ok(()) = scene.text(
      Area {
        origin: Point {
          x: i32::wrapping_sub(
            x,
            match index {
              0 => 0,
              _ => 16,
            },
          ),
          y: i32::wrapping_sub(row_top, 24),
        },
        size: Size {
          width: 42,
          height: 18,
        },
      },
      label,
      TextStyle::Caption,
      colors.quiet,
      Align::Left,
    );

    match bool::then_some(index > 0, ()) {
      Some(()) => {
        let Ok(()) = scene.canvas.panel(
          Area {
            origin: Point { x, y: row_top },
            size: Size {
              width: 1,
              height: plot.size.height,
            },
          },
          colors.rule,
          0,
          None,
        );
      }
      None => {}
    }
  }

  Ok(())
}

struct TimelineLane {
  area: Area,
  label_width: i32,
  number: u32,
}

fn timeline_lane(
  scene: &mut Scene<'_>,
  grid: &TimelineGrid,
  layout: TimelineLane,
  lane: &Lane<'_>,
) -> std::result::Result<Option<String>, Never> {
  let TimelineLane {
    area,
    label_width,
    number,
  } = layout;
  let Area {
    origin: Point { y, .. },
    size: Size {
      height: row_height, ..
    },
  } = area;
  let app = scene.app;
  let colors = scene.palette;
  let plot = grid.plot;
  let mut detail = None;
  let Ok(()) = timeline_lane_heading(scene, area, label_width, lane.label);
  let Ok(pigment) = lane_color(lane.label, colors);

  for item in &lane.periods {
    let action = Action::Segment {
      lane: number,
      period: *item,
    };
    let hot = app.hover == Some(action) || app.focus == Some(action);
    let selected = app.details.filter(|(period, _)| period == item);

    match selected {
      Some((_, hours)) => {
        detail = Some(format!("{}  ·  {hours}", lane.label));
      }
      None => {}
    }

    let Ok(x) = grid.x(item.start);
    let Ok(end) = grid.x(item.end);
    let width = i32::wrapping_sub(end, x).max(3);
    let Ok(plot_right) = plot.right();
    let chip = Area {
      origin: Point {
        x: x.min(i32::wrapping_sub(plot_right, width)),
        y: i32::wrapping_add(y, i32::wrapping_div(i32::wrapping_sub(row_height, 13), 2)),
      },
      size: Size { width, height: 13 },
    };
    let ink = match bool::then_some(hot || selected.is_some(), ()) {
      Some(()) => colors.ink,
      None => pigment,
    };
    let Ok(()) = scene.canvas.panel(chip, ink, 4, None);
    let hit = Area {
      origin: Point {
        x: chip.origin.x,
        y: i32::wrapping_add(y, 2),
      },
      size: Size {
        width: chip.size.width.max(8),
        height: i32::wrapping_sub(row_height, 4),
      },
    };

    {
      let Ok(inside) = hit.inside(Area {
        origin: Point {
          x: plot.origin.x,
          y,
        },
        size: Size {
          width: plot.size.width,
          height: row_height,
        },
      });

      match inside {
        Some(hit_2) => {
          let Ok(()) = scene.canvas.hit(hit_2, action);
        }
        None => {}
      };
    }
  }

  Ok(detail)
}

fn timeline_lane_heading(
  scene: &mut Scene<'_>,
  row: Area,
  width: i32,
  label: &str,
) -> std::result::Result<(), Never> {
  let at = row.origin;
  let Ok(()) = scene.canvas.line(at, row.size.width);
  scene.text(
    Area {
      origin: row.origin,
      size: Size { width, ..row.size },
    },
    label,
    TextStyle::Footnote,
    scene.palette.ink,
    Align::Left,
  )
}

fn lane_color(name: &str, colors: Theme) -> std::result::Result<Oklch, Never> {
  let hash = name
    .bytes()
    .fold(0_u8, |hash, byte| hash.wrapping_mul(31).wrapping_add(byte));
  let slot = hash.wrapping_rem(5);
  let Ok(position) = index(slot);
  Ok(match colors.lanes.get(position) {
    Some(color) => *color,
    None => colors.accent,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  struct TwelveApps;

  impl Source for TwelveApps {
    fn day(&self, _position: u32) -> Result<Option<Day<'_>>, Never> {
      Ok(Some(Day {
        period: Period {
          start: 0,
          end: 86_400,
        },
        weekday: "Mon",
        month: "Jan",
        number: "1",
        title: "Monday, January 1",
      }))
    }

    fn total(&self, _period: Period) -> Result<u64, Never> {
      Ok(720)
    }

    fn lanes(
      &self,
      _period: Period,
      _kind: Kind,
      _view: LaneView,
    ) -> Result<Vec<Lane<'_>>, Never> {
      Ok(
        [
          "First app",
          "Second app",
          "Third app",
          "Fourth app",
          "Fifth app",
          "Sixth app",
          "Seventh app",
          "Eighth app",
          "Ninth app",
          "Tenth app",
          "Eleventh app",
          "Twelfth app",
        ]
        .into_iter()
        .map(|label| Lane {
          label,
          total: 60,
          periods: Vec::new(),
        })
        .collect(),
      )
    }
  }

  #[test]
  fn every_app_is_in_the_scrollable_list() -> Result<(), console_core_color::palette::PaletteError>
  {
    let theme = Theme::current()?;
    let mut view = View {
      source: &TwelveApps,
      recorder: Recorder::Waiting { interval: 60 },
      day: 29,
      current_day: 29,
      today_ticks: &[],
      ticks: &[],
      scope: Scope::Week,
      kind: Kind::Apps,
      page: Page::Overview,
      scroll: 0,
      focus: None,
      hover: None,
      details: None,
      problem: None,
      browser_history: BrowserHistory::Loading,
    };
    let room = Size {
      width: 720,
      height: 480,
    };
    let Ok(first) = draw(&view, room, theme);
    assert!(first.max_scroll > 0);
    assert!(
      first
        .shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(text) if text.said == "First app"))
    );
    view.scroll = first.max_scroll;
    let Ok(last) = draw(&view, room, theme);
    assert!(
      last
        .shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(text) if text.said == "Twelfth app"))
    );
    assert!(
      !last
        .shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(text) if text.said == "Show all"))
    );

    Ok(())
  }
}
