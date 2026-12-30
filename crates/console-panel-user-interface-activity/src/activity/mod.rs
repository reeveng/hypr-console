//! Draw an activity dashboard and its pointer targets from the same layout.

use console_core_arithmetic::WithinLimits;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_iteration::reject::*;
mod browsing;
mod data;
mod theme;

use console_core_computer_concepts::Equality;
use std::cmp::Ordering;
use std::num::NonZeroI32;

use console_core_color::Oklch;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, whole_i32};
use console_core_shapes::{Clip, Shape};
#[cfg(test)]
use console_draw_surface::Keysym;
use console_draw_surface::PhysicalKeyPress;

use console_panel_user_interface_canvas::canvas::{
  Align, Area, AreaLayout, Canvas, Face, FocusDirection, Interaction, ROW_RADIUS, RowTone, Style,
  TextPaint,
};
use console_panel_user_interface_icons::marks;
use console_panel_user_interface_list::list::{self, Label};
use console_panel_user_interface_strip::{keys, strip};

pub use data::{
  Action, BrowserHistory, Command, Coverage, Day, Kind, Lane, LaneView, Navigation, Page, Period,
  Refresh, Scope, Source, Timeline, View, VisitedPage, WindowCommand, duration,
};
pub use theme::Theme;

const PROBLEM_HEIGHT: i32 = 36;
const ROW: i32 = strip::HEIGHT;
const TAB_WIDTH: i32 = 86;
const TAB_STRIDE: i32 = {
  let Ok(value) = WithinLimits(TAB_WIDTH).add(strip::GAP);
  value
};
const SCOPE_WIDTH: i32 = {
  let Ok(value) = WithinLimits(TAB_STRIDE).multiply(3);
  value
};
const TABS: [&str; 3] = ["Overview", "Timeline", "History"];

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
    None => match console_core_arithmetic::checked_in(at.y, 0.0..f64::from(strip::CONTENT_TOP)) {
      Ok(_) => Press::MoveWindow,
      Err(_outside_strip) => Press::Ignore,
    },
  })
}

pub enum KeyAction {
  Activate(Action),
  Focus(FocusDirection),
  Scroll(i32),
  Ignore,
}

use console_core_state_machine::portable::Effect;
use keys::bindings::{Chord, Focus, Input, Job, Shortcuts};
use keys::panel;

#[derive(Clone, Copy)]
enum Shortcut {
  Open(Action),
  Tab(keys::TabMotion),
}

pub struct Keyboard(Shortcuts<Shortcut>);

impl Keyboard {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    keys::with_registry(name, Self::configured())
  }

  const COMMANDS: [(Job, &'static str, Shortcut); 9] = [
    (
      Job {
        slug: "activity-close",
        defaults: &[(Input::Keyboard, &[], "q")],
      },
      "Close activity",
      Shortcut::Open(Action::Close),
    ),
    (
      Job {
        slug: "activity-overview",
        defaults: &[(Input::Keyboard, &[], "o")],
      },
      "Show overview",
      Shortcut::Open(Action::Page(Page::Overview)),
    ),
    (
      Job {
        slug: "activity-timeline",
        defaults: &[(Input::Keyboard, &[], "t")],
      },
      "Show timeline",
      Shortcut::Open(Action::Page(Page::Timeline)),
    ),
    (
      Job {
        slug: "activity-history",
        defaults: &[(Input::Keyboard, &[], "b")],
      },
      "Show browser history",
      Shortcut::Open(Action::Page(Page::BrowserHistory)),
    ),
    (
      Job {
        slug: "activity-today",
        defaults: &[(Input::Keyboard, &[], "1")],
      },
      "Show today",
      Shortcut::Open(Action::Scope(Scope::Today)),
    ),
    (
      Job {
        slug: "activity-week",
        defaults: &[(Input::Keyboard, &[], "7")],
      },
      "Show past week",
      Shortcut::Open(Action::Scope(Scope::Week)),
    ),
    (
      Job {
        slug: "activity-month",
        defaults: &[(Input::Keyboard, &[], "3")],
      },
      "Show past month",
      Shortcut::Open(Action::Scope(Scope::Month)),
    ),
    (
      panel::PREVIOUS_TAB,
      "Previous tab",
      Shortcut::Tab(keys::TabMotion::Previous(1)),
    ),
    (
      panel::NEXT_TAB,
      "Next tab",
      Shortcut::Tab(keys::TabMotion::Next),
    ),
  ];

  #[must_use = "this effect does nothing until it is run"]
  fn configured() -> impl Effect<Self, Never, keys::application::Registry> {
    keys::application::register(Self::COMMANDS).map(Self)
  }

  pub fn press(
    &self,
    press: PhysicalKeyPress,
    page: Page,
    focus: Option<Action>,
  ) -> Result<KeyAction, Never> {
    use KeyAction::{Activate, Ignore};
    let Ok(command) = self.0.action(
      Chord {
        code: press.code,
        depressed: press.depressed_modifiers,
      },
      Focus::Navigation,
    );

    match command {
      Some(Shortcut::Open(action)) => return Ok(Activate(action)),
      Some(Shortcut::Tab(motion)) => {
        let Ok(selected) = page.tab();
        let Ok(many) = fitted(TABS.len());
        let Ok(next) = strip::switched(many, strip::Stop::Tab(selected), motion);
        return Ok(next.map_or(Ignore, |index| {
          let Ok(destination) = Page::at_tab(index);
          Activate(Action::Page(destination))
        }));
      }
      None => {}
    }

    let Ok(navigation) = panel::symbol(press.translated.key);
    let Ok(traversal) = panel::search(press.translated);
    Self::navigate(navigation, page, traversal, focus)
  }

  fn navigate(
    command: panel::Command,
    page: Page,
    traversal: panel::Search,
    focus: Option<Action>,
  ) -> Result<KeyAction, Never> {
    match (command, page) {
      (panel::Command::Left, Page::Timeline) => Ok(KeyAction::Activate(Action::Step(-1))),
      (panel::Command::Right, Page::Timeline) => Ok(KeyAction::Activate(Action::Step(1))),
      (panel::Command::Activate, _) => Ok(focus.map_or(KeyAction::Ignore, KeyAction::Activate)),
      _ => Self::move_focus(traversal, command),
    }
  }

  fn move_focus(traversal: panel::Search, command: panel::Command) -> Result<KeyAction, Never> {
    match traversal {
      panel::Search::Next => Ok(KeyAction::Focus(FocusDirection::Next)),
      panel::Search::Previous => Ok(KeyAction::Focus(FocusDirection::Previous)),
      panel::Search::Start
      | panel::Search::Find
      | panel::Search::Clear
      | panel::Search::Other => Self::scroll(command),
    }
  }

  fn scroll(command: panel::Command) -> Result<KeyAction, Never> {
    use panel::Command::*;
    Ok(match command {
      Down => KeyAction::Scroll(45),
      Up => KeyAction::Scroll(-45),
      PageDown => KeyAction::Scroll(270),
      PageUp => KeyAction::Scroll(-270),
      Cancel | Back | Activate | More | Left | Right | PreviousTab | NextTab | Prefix
      | Forward | Backward | Shift | Count(_) | Other => KeyAction::Ignore,
    })
  }
}

pub fn keyboard(
  press: PhysicalKeyPress,
  page: Page,
  focus: Option<Action>,
) -> Result<KeyAction, Never> {
  let Ok(keys) = Keyboard::configured().run(&mut keys::application::Registry::default());
  keys.press(press, page, focus)
}

pub type Frame = console_panel_user_interface_canvas::canvas::Frame<Action>;

struct Lettering {
  style: TextStyle,
  ink: Oklch,
  align: Align,
}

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
    Lettering { style, ink, align }: Lettering,
  ) -> Result<(), Never> {
    let Ok(height) = style.height();
    let face = match style {
      TextStyle::Title | TextStyle::Headline => Face::Medium,
      TextStyle::Body | TextStyle::Callout | TextStyle::Footnote | TextStyle::Caption => {
        Face::Body
      }
    };

    self
      .canvas
      .text(area, text, TextPaint { height, face, ink }, align)
  }

  fn rows_on_screen(
    &self,
    origin: Point<i32>,
    stride: i32,
  ) -> Result<std::ops::Range<u32>, Never> {
    let Ok(bottom) = self.viewport.bottom();
    let top = self.viewport.origin.y;
    let before = top
      .within_limits_subtract(origin.y)
      .max(0)
      .within_limits_divide(stride);
    let after = bottom
      .within_limits_subtract(origin.y)
      .max(0)
      .within_limits_divide(stride)
      .within_limits_add(1);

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

  match (width, height) {
    (..=299, _) | (_, ..=154) => {
      let below_header = Area {
        origin: Point {
          x: 0,
          y: strip::CONTENT_TOP,
        },
        size: Size {
          width,
          height: height.within_limits_subtract(strip::CONTENT_TOP),
        },
      };
      let Ok(()) = scene.text(
        below_header,
        "Enlarge the window to see activity",
        Lettering {
          style: TextStyle::Callout,
          ink: colors.quiet,
          align: Align::Center,
        },
      );
      return Ok(scene.canvas.frame);
    }
    (300.., 155..) => {}
  }

  let padding = strip::WINDOW_INSET;
  let problem = app.problem.reject(|_| app.page == Page::BrowserHistory);
  let problem_height = problem.map_or(0, |_| PROBLEM_HEIGHT);
  let content = i32::wrapping_sub(width, i32::wrapping_mul(2, padding)).min(1070);
  let x = i32::wrapping_div(i32::wrapping_sub(width, content), 2);
  let top = strip::CONTENT_TOP;
  let page = Area {
    origin: Point { x, y: top },
    size: Size {
      width: content,
      height: i32::wrapping_sub(i32::wrapping_sub(height, top), problem_height),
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

  let scroll_area = Area {
    origin: Point {
      x: 0,
      y: page.origin.y,
    },
    size: Size {
      width,
      height: page.size.height,
    },
  };
  let Ok(()) = scene
    .canvas
    .frame
    .add_scrollbar(scroll_area, app.scroll, &colors.chrome);

  match problem {
    Some(message) => {
      let Ok(()) = scene.text(
        Area {
          origin: Point {
            x,
            y: height.within_limits_subtract(problem_height),
          },
          size: Size {
            width: content,
            height: problem_height,
          },
        },
        message,
        Lettering {
          style: TextStyle::Caption,
          ink: colors.quiet,
          align: Align::Right,
        },
      );
    }
    None => {}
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
  let Ok(selected) = scene.app.page.tab();
  let Ok(previous) = Page::at_tab(selected.within_limits_subtract(1));
  let Ok(next) = Page::at_tab(selected.within_limits_add(1));

  strip::header(
    &mut scene.canvas,
    area,
    &strip::Header {
      title: "",
      tabs: &TABS,
      selected,
      select: |index| {
        let Ok(page) = Page::at_tab(index);
        Action::Page(page)
      },
      previous: Action::PageArrow(previous),
      next: Action::PageArrow(next),
      close: Action::Close,
    },
    &scene.palette.chrome,
  )
}

impl Page {
  fn tab(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Overview => 0,
      Self::Timeline => 1,
      Self::BrowserHistory => 2,
    })
  }

  fn at_tab(index: u32) -> Result<Self, Never> {
    Ok(match index {
      0 => Self::Overview,
      1 => Self::Timeline,
      _ => Self::BrowserHistory,
    })
  }
}

fn kind_buttons(scene: &mut Scene<'_>, anchor: Point<i32>) -> Result<(), Never> {
  tabs(
    scene,
    anchor,
    Kind::CHOICES
      .into_iter()
      .map(|(kind, label)| (Action::Kind(kind), label)),
    Action::Kind(scene.app.kind),
  )
}

fn tabs(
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
          .within_limits_add(strip::GAP)
          .within_limits_subtract(position.within_limits_multiply(TAB_STRIDE)),
        y: anchor.y,
      },
      size: Size {
        width: TAB_WIDTH,
        height: strip::HEIGHT,
      },
    };
    let button = match Equality::from(action == selected) {
      Equality::Equal => strip::Button::Primary(action),
      Equality::Unequal => strip::Button::Ready(action),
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

  match app.scope {
    Scope::Today => {
      let ticks = app.today_ticks;
      return bars_for_today(app, density, last_day, ticks);
    }
    Scope::Week | Scope::Month => {}
  }

  Ok(
    (start..=app.current_day)
      .flat_map(|day_number| {
        let Ok(available) = app.source.day(day_number);
        let day = available?;
        let Ok(label) = day_label(&day, app.scope, day_number.wrapping_sub(start));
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

fn day_label(day: &Day<'_>, scope: Scope, offset: u32) -> Result<String, Never> {
  match (scope, offset.wrapping_rem(7)) {
    (Scope::Week, _) => Ok(day.weekday.to_owned()),
    (Scope::Month, 0) => day.short(),
    (Scope::Month, _) | (Scope::Today, _) => Ok(String::new()),
  }
}

fn bars_for_today(
  app: &View<'_>,
  density: ChartDensity,
  last_day: Day<'_>,
  ticks: &[(u64, String)],
) -> core::result::Result<Vec<Bar>, console_core_never::Never> {
  Ok(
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
        let label_2 = match (density, position.wrapping_rem(2)) {
          (ChartDensity::Compact, 1) => String::new(),
          (_, _) => label.clone(),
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
  )
}

fn overview(
  scene: &mut Scene<'_>,
  column: Area,
) -> core::result::Result<i32, console_core_never::Never> {
  let app = scene.app;
  let Ok(day_count) = app.scope.days();
  let start = app
    .current_day
    .wrapping_add(1)
    .within_limits_subtract(day_count);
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
      height: column.size.height.within_limits_divide(3).clamp(55, 140),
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
      y: bottom.within_limits_add(36),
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
  let (title_width, tabs_top) =
    match ::core::cmp::PartialOrd::partial_cmp(&(column.size.width), &(470)) {
      Some(::core::cmp::Ordering::Less) => {
        (column.size.width, column.origin.y.within_limits_add(54))
      }
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => (
        column.size.width.within_limits_subtract(SCOPE_WIDTH),
        column.origin.y,
      ),
    };
  let Ok(()) = scope_choices(
    scene,
    Point {
      x: right,
      y: tabs_top,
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
    Lettering {
      style: TextStyle::Headline,
      ink: scene.palette.ink,
      align: Align::Left,
    },
  );
  let Ok(first) = days.first.short();
  let Ok(last) = days.last.short();
  let range = match Equality::from(days.start == scene.app.current_day) {
    Equality::Equal => days.last.title.to_owned(),
    Equality::Unequal => format!("{first} – {last}"),
  };
  let Ok(()) = scene.text(
    Area {
      origin: Point {
        y: column.origin.y.within_limits_add(28),
        ..column.origin
      },
      size: Size {
        width: title_width,
        height: 23,
      },
    },
    &range,
    Lettering {
      style: TextStyle::Footnote,
      ink: scene.palette.quiet,
      align: Align::Left,
    },
  );

  Ok(
    tabs_top
      .within_limits_add(strip::HEIGHT)
      .within_limits_add(32),
  )
}

fn scope_choices(scene: &mut Scene<'_>, anchor: Point<i32>) -> Result<(), Never> {
  tabs(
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
  let Ok(take) = index(visible.end.within_limits_subtract(visible.start));

  for (position, lane) in ranked.iter().enumerate().skip(skip).take(take) {
    let Ok(row) = fitted::<_, i32>(position);
    let y = first.within_limits_add(row.within_limits_multiply(ROW));
    let strip = Area {
      origin: Point { x: left, y },
      size: Size {
        width: area.size.width,
        height: ROW.within_limits_subtract(strip::GAP),
      },
    };
    let Ok(()) = ranked_lane(scene, strip, lane, RankScale { high, density });
  }

  let Ok(count) = fitted::<_, i32>(ranked.len());
  Ok(first.within_limits_add(count.within_limits_multiply(ROW)))
}

fn rank_heading(scene: &mut Scene<'_>, area: Area) -> Result<i32, Never> {
  let Ok(right) = area.right();
  let (title_width, tabs_top) =
    match ::core::cmp::PartialOrd::partial_cmp(&(area.size.width), &(375)) {
      Some(::core::cmp::Ordering::Less) => (area.size.width, area.origin.y.within_limits_add(32)),
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => (
        area
          .size
          .width
          .within_limits_subtract(TAB_STRIDE.within_limits_multiply(2)),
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
    Lettering {
      style: TextStyle::Headline,
      ink: scene.palette.ink,
      align: Align::Left,
    },
  );
  let Ok(()) = kind_buttons(
    scene,
    Point {
      x: right,
      y: tabs_top,
    },
  );

  Ok(
    tabs_top
      .within_limits_add(strip::HEIGHT)
      .within_limits_add(strip::GAP),
  )
}

struct RankScale {
  high: u64,
  density: ChartDensity,
}

fn rank_label_width(span: i32, density: ChartDensity) -> std::result::Result<i32, Never> {
  let percent = match density {
    ChartDensity::Compact => 65,
    ChartDensity::Comfortable => 45,
  };

  Ok(
    span
      .wrapping_sub(72)
      .wrapping_mul(percent)
      .wrapping_div(100),
  )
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
  let inset = strip::PAD.within_limits_multiply(2);
  let left = strip.origin.x.within_limits_add(inset);
  let y = strip.origin.y;
  let Ok(edge) = strip.right();
  let right = edge.within_limits_subtract(inset);
  let RankScale { high, density } = scale;
  let Ok(label_width) = rank_label_width(right.wrapping_sub(left), density);
  let track = Area {
    origin: Point {
      x: i32::wrapping_add(i32::wrapping_add(left, label_width), 10),
      y: y.within_limits_add(
        strip
          .size
          .height
          .within_limits_subtract(4)
          .within_limits_divide(2),
      ),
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
  rank_duration(scene, strip, right, lane.total, row_colors.quiet)
}

fn rank_duration(
  scene: &mut Scene<'_>,
  strip: Area,
  right: i32,
  seconds: u64,
  ink: Oklch,
) -> Result<(), Never> {
  let Ok(time_spent) = duration(seconds);
  scene.text(
    Area {
      origin: Point {
        x: i32::wrapping_sub(right, 69),
        y: strip.origin.y,
      },
      size: Size {
        width: 69,
        height: strip.size.height,
      },
    },
    &time_spent,
    Lettering {
      style: TextStyle::Footnote,
      ink,
      align: Align::Right,
    },
  )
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
  let Ok(plateau) = trend_plateau(bars);
  let Ok(bottom) = area.bottom();
  let Ok(()) = scene.canvas.line(
    Point {
      x: area.origin.x,
      y: bottom,
    },
    width,
  );

  match plateau {
    0 => {
      let Ok(()) = scene.text(
        area,
        "Daily activity will appear as you use your apps",
        Lettering {
          style: TextStyle::Footnote,
          ink: colors.quiet,
          align: Align::Center,
        },
      );
    }
    1.. => {}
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

fn trend_plateau(bars: &[Bar]) -> core::result::Result<u64, Never> {
  Ok(match bars.iter().map(|bar| bar.seconds).max() {
    Some(present) => present,
    None => 0,
  })
}

struct TrendChart {
  area: Area,
  width: i32,
  counts: NonZeroI32,
  plateau: u64,
}

fn trend_ink(scene: &Scene<'_>, bar: &Bar, action: Action) -> Result<Oklch, Never> {
  let app = scene.app;
  let today = (bar.day == app.current_day, app.scope);
  Ok(
    match (
      bar.seconds,
      app.hover == Some(action),
      app.focus == Some(action),
      today,
    ) {
      (0, _, _, _) => scene.palette.rule,
      (_, true, _, _) | (_, _, true, _) | (_, _, _, (true, Scope::Week | Scope::Month)) => {
        scene.palette.accent
      }
      _ => scene.palette.bars,
    },
  )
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
  let focus = Equality::from(scene.app.focus == Some(action));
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
  let Ok(ink) = trend_ink(scene, bar, action);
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

  match focus {
    Equality::Equal => {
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
    Equality::Unequal => {}
  }

  let Ok(()) = trend_bar_label(scene, chart, hit, &bar.label);
  let Ok(()) = scene.canvas.hit(hit, action);

  match (hover, focus, width) {
    (true, _, 510..) | (_, Equality::Equal, 510..) => {
      let Ok(time_spent) = duration(bar.seconds);
      let detail = format!("{}, {time_spent}", bar.title);
      let Ok(()) = scene.text(
        Area {
          origin: Point {
            x: area.origin.x,
            y: i32::wrapping_sub(area.origin.y, 30),
          },
          size: Size { width, height: 22 },
        },
        &detail,
        Lettering {
          style: TextStyle::Caption,
          ink: colors.ink,
          align: Align::Right,
        },
      );
    }
    (_, _, _) => {}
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
      let width = 43.min(right.within_limits_subtract(column.origin.x));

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
    Lettering {
      style: TextStyle::Caption,
      ink: scene.palette.quiet,
      align,
    },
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
    Lettering {
      style: TextStyle::Callout,
      ink: scene.palette.ink,
      align: Align::Left,
    },
  );

  empty_kind(scene, area, kind)
}

fn empty_kind(scene: &mut Scene<'_>, area: Area, kind: Kind) -> std::result::Result<(), Never> {
  match kind {
    Kind::Websites => {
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
        Lettering {
          style: TextStyle::Caption,
          ink: scene.palette.quiet,
          align: Align::Left,
        },
      );
    }
    Kind::Apps => {}
  }

  Ok(())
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
  let (heading_offset, heading_height, arrow_offset, panel_gap) = match column.size.height {
    ..=369 => (1, 35, 1, 27),
    370.. => (10, 46, 7, 41),
  };
  let heading = Area {
    origin: Point {
      x: i32::wrapping_add(column.origin.x, 5),
      y: column.origin.y.wrapping_add(heading_offset),
    },
    size: Size {
      width: i32::wrapping_sub(column.size.width, 10),
      height: heading_height,
    },
  };
  let arrow_y = heading.origin.y.wrapping_add(arrow_offset);
  let area = Area {
    origin: heading.origin,
    size: Size {
      width: heading.size.width.within_limits_subtract(
        strip::HEIGHT
          .within_limits_multiply(2)
          .within_limits_add(strip::GAP),
      ),
      height: heading.size.height,
    },
  };
  let Ok(()) = scene.text(
    area,
    day.title,
    Lettering {
      style: TextStyle::Title,
      ink: colors.ink,
      align: Align::Left,
    },
  );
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
    Lettering {
      style: TextStyle::Footnote,
      ink: colors.quiet,
      align: Align::Left,
    },
  );
  let Ok(()) = timeline_day_buttons(scene, heading, arrow_y);

  let panel_y = bottom.wrapping_add(panel_gap);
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
        .within_limits_subtract(strip::HEIGHT.within_limits_multiply(2))
        .within_limits_subtract(strip::GAP),
      y,
    },
    marks::BEFORE,
    previous,
    &scene.palette.chrome,
  );

  strip::header_control(
    &mut scene.canvas,
    Point {
      x: right.within_limits_subtract(strip::HEIGHT),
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
  let (row_offset, row_height, footer_space, header_offset) = match column.size.height {
    ..=369 => (65, 30, 40, 6),
    370.. => (86, 37, 51, 14),
  };
  let left = i32::wrapping_add(column.origin.x, 22);
  let Ok(column_right) = column.right();
  let right = i32::wrapping_sub(column_right, 22);
  let Ok(lanes) = app.source.lanes(range, app.kind, LaneView::Timeline);
  let row_top = panel_y.wrapping_add(row_offset);
  let Ok(row_count) = fitted::<_, i32>(lanes.len());
  let plot_end = row_top.wrapping_add(row_count.wrapping_mul(row_height).max(38));
  let end = plot_end.wrapping_add(footer_space);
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
  let panel_header = panel_y.wrapping_add(header_offset);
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

  match lanes.as_slice() {
    [] => {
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
    [_, ..] => {}
  }

  let Ok(()) = timeline_tracks(
    scene,
    Tracks {
      rows,
      row_height,
      density: ChartDensity::from(column.size.width < 540),
    },
    range,
    &lanes,
  );
  Ok(end)
}

struct Tracks {
  rows: Area,
  row_height: i32,
  density: ChartDensity,
}

fn timeline_tracks(
  scene: &mut Scene<'_>,
  Tracks {
    rows,
    row_height,
    density,
  }: Tracks,
  range: Period,
  lanes: &[Lane<'_>],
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
    Lettering {
      style: TextStyle::Caption,
      ink,
      align: Align::Left,
    },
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
      value: time.within_limits_subtract(self.range.start),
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

    match (density, index.wrapping_rem(2)) {
      (ChartDensity::Compact, 1) => continue,
      (_, _) => {}
    }

    let Ok(x) = grid.x(*unix);
    let Ok(()) = scene.text(
      Area {
        origin: Point {
          x: i32::wrapping_sub(x, {
            let Ok(resolved) = timeline_ticks_for_label(index);
            resolved
          }),
          y: i32::wrapping_sub(row_top, 24),
        },
        size: Size {
          width: 42,
          height: 18,
        },
      },
      label,
      Lettering {
        style: TextStyle::Caption,
        ink: colors.quiet,
        align: Align::Left,
      },
    );

    match ::core::cmp::PartialOrd::partial_cmp(&(index), &(0)) {
      Some(::core::cmp::Ordering::Greater) => {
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
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }
  }

  Ok(())
}

fn timeline_ticks_for_label(index: u32) -> Result<i32, Never> {
  Ok(match index {
    0 => 0,
    _ => 16,
  })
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
    let hot = [&app.hover, &app.focus].contains(&&Some(action));
    let selected = app.details.reject(|(period, _)| period != item);

    match selected {
      Some((_, hours)) => {
        detail = Some(format!("{}, {hours}", lane.label));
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
    let ink = match (hot, selected) {
      (true, _) | (_, Some(_)) => colors.ink,
      (false, None) => pigment,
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

      let Ok(()) = timeline_lane_for_periods(scene, action, inside);
    }
  }

  Ok(detail)
}

fn timeline_lane_for_periods(
  scene: &mut Scene<'_>,
  action: Action,
  inside: Option<console_core_geometry::Rectangle<i32>>,
) -> Result<(), Never> {
  match inside {
    Some(hit_2) => {
      let Ok(()) = scene.canvas.hit(hit_2, action);
    }
    None => {}
  };

  Ok(())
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
    Lettering {
      style: TextStyle::Footnote,
      ink: scene.palette.ink,
      align: Align::Left,
    },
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
  use console_draw_surface::KeyPress;

  #[test]
  fn escape_keeps_the_dashboard_open() {
    let Ok(translated) = KeyPress::unmodified(Keysym::Escape);
    let press = PhysicalKeyPress {
      code: 0,
      depressed_modifiers: 0,
      translated,
    };
    assert!(matches!(
      keyboard(press, Page::Overview, Some(Action::Close)),
      Ok(KeyAction::Ignore)
    ));
  }

  #[test]
  fn the_tab_shortcut_cycles_dashboard_pages() {
    const EVDEV_H: u32 = 35;
    const EVDEV_L: u32 = 38;
    const SHIFT: u32 = 1;

    for (code, symbol, before, after) in [
      (EVDEV_L, Keysym::I, Page::Overview, Page::Timeline),
      (EVDEV_L, Keysym::I, Page::Timeline, Page::BrowserHistory),
      (EVDEV_L, Keysym::I, Page::BrowserHistory, Page::Overview),
      (EVDEV_H, Keysym::M, Page::Overview, Page::BrowserHistory),
    ] {
      let Ok(translated) = KeyPress::with_modifiers(symbol, SHIFT);
      let press = PhysicalKeyPress {
        code,
        depressed_modifiers: SHIFT,
        translated,
      };

      let Ok(action) = keyboard(press, before, None);

      assert!(matches!(action, KeyAction::Activate(Action::Page(page)) if page == after));
    }
  }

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
