//! A standalone Wayland window over the recorder's existing local history.

use console_core_arithmetic::{SignedChange, WithinLimitsSubtract};
use console_core_time::ElapsedTime;
mod calendar;
mod model;

use console_core_computer_concepts::Equality;
use console_core_time::Duration;
use std::cmp::Ordering;
use std::time::Instant;

use console_core_atomic_writes::LocalFiles;
use console_core_geometry::{Point, Size};
use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_state_machine::distinct::Distinct;
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system::{Effect, run_shared};
use console_panel_user_interface::activity::{
  self, Action, BrowserHistory, Frame, KeyAction, Kind, Lane, LaneView, Page, Period, Press,
  Refresh, Scope, Source, Theme, View, duration,
};
use console_panel_user_interface::canvas::Area;
use console_panel_user_interface::ui::list::scrollbar::Grab;
use console_panel_user_interface::ui::surface::{
  Closed, Hover, PhysicalKeyPress, PointerEvent, RepaintHover, Scale, Surface, Window,
};
use console_waiting::clock::SystemMonotonicClock;

use crate::activity::{Span, read_history};
use crate::history::{Bounds, RefreshHistory};
use crate::report::Recorder;
use crate::{APP_ID, Failure, Paths, Result, now};
use calendar::{CURRENT_DAY, Day, local_days, time_range};

const WINDOW_TITLE: &str = "Habits";

#[derive(Clone, Copy, PartialEq)]
enum RecorderState {
  Current,
  Stale,
}

impl From<bool> for RecorderState {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Stale,
      false => Self::Current,
    }
  }
}

#[derive(Clone, Copy)]
enum WindowChange {
  StayOpen,
  Close,
}

struct Dashboard {
  history: Vec<Span>,
  calendar: Vec<Day>,
  recorder: Option<Recorder>,
  recorder_state: RecorderState,
  scope: Scope,
  kind: Kind,
  page: Page,
  day: u32,
  today_ticks: Vec<(u64, String)>,
  ticks: Vec<(u64, String)>,
  scroll: i32,
  focus: Option<Action>,
  hover: Hover<(Area, Action)>,
  details: Option<(Period, String)>,
  problem: Option<&'static str>,
}

enum CalendarDay {
  Current,
  Modified,
}

impl Dashboard {
  fn view<'a>(
    &'a self,
    browser_history: BrowserHistory<'a>,
  ) -> std::result::Result<View<'a>, Never> {
    let problem = match (self.problem, &self.recorder, self.recorder_state) {
      (Some(problem), _, _) => Some(problem),
      (None, Some(_), RecorderState::Current) => None,
      (None, Some(_), RecorderState::Stale) => Some("Recorder hasn’t updated"),
      (None, None, RecorderState::Current | RecorderState::Stale) => Some("Waiting for recorder"),
    };
    let Ok(hover) = self.hover.target();

    Ok(View {
      source: self,
      day: self.day,
      current_day: CURRENT_DAY,
      today_ticks: &self.today_ticks,
      ticks: &self.ticks,
      scope: self.scope,
      kind: self.kind,
      page: self.page,
      scroll: self.scroll,
      focus: self.focus,
      hover: hover.map(|(_, action)| action),
      details: self.details.as_ref(),
      problem,
      browser_history,
    })
  }

  fn browser_bounds(&self) -> std::result::Result<Option<Bounds>, Never> {
    Ok(
      match (
        self.calendar.first(),
        self.calendar.iter().rev().nth(6),
        self.calendar.last(),
      ) {
        (Some(month), Some(week), Some(today)) => Some(Bounds {
          month: month.start,
          week: week.start,
          today: today.start,
          end: today.end,
        }),
        (_, _, _) => None,
      },
    )
  }

  fn new(paths: &Paths) -> Result<Self> {
    let Ok(at) = run_shared(now(), &SystemWallClock);
    let calendar = local_days(at)?;
    let day = CURRENT_DAY;
    let today = calendar.last().ok_or("calendar has no current day")?;
    let (today_ticks, ticks) = Self::prepare_today_ticks(today)?;
    let recorder = LocalFiles::run(Recorder::read(paths))?;
    Ok(Self {
      history: { LocalFiles::run(read_history(paths, at))? },
      calendar,
      recorder_state: {
        let Ok(state) = recorder_state(recorder.as_ref(), at);
        state
      },
      recorder,
      scope: Scope::Week,
      kind: Kind::Apps,
      page: Page::Overview,
      day,
      today_ticks,
      ticks,
      scroll: 0,
      focus: None,
      hover: Hover::default(),
      details: None,
      problem: None,
    })
  }

  fn prepare_today_ticks(today: &Day) -> Result<(Vec<(u64, String)>, Vec<(u64, String)>)> {
    let today_ticks = today.ticks((0..24).step_by(3))?;
    let ticks = timeline_ticks(today)?;
    Ok((today_ticks, ticks))
  }

  fn refresh(&mut self, paths: &Paths) -> Result<Refresh> {
    let Ok(at) = run_shared(now(), &SystemWallClock);
    let recorder = LocalFiles::run(Recorder::read(paths))?;
    let today = self.calendar.last().ok_or("calendar has no current day")?;
    let Ok(calendar_day) = Self::refresh_calendar_day(at, today);
    let Ok(state) = recorder_state(recorder.as_ref(), at);
    let Ok(changed) = self.refresh_changed(state);
    self.recorder_state = state;

    match (
      &calendar_day,
      Equality::from(self.recorder == recorder),
      self.problem.as_ref(),
    ) {
      (CalendarDay::Current, Equality::Equal, None) => return Ok(changed),
      (CalendarDay::Modified, _, _) | (_, Equality::Unequal, _) | (_, _, Some(_)) => {}
    }

    let history = self.refresh_history(paths, at, calendar_day)?;

    self.history = history;
    self.recorder = recorder;
    self.problem = None;
    Ok(Refresh::Modified)
  }

  fn refresh_calendar_day(at: u64, today: &Day) -> core::result::Result<CalendarDay, Never> {
    Ok(match (at.cmp(&today.start), at.cmp(&today.end)) {
      (Ordering::Equal | Ordering::Greater, Ordering::Less) => CalendarDay::Current,
      (Ordering::Less, _) | (_, Ordering::Equal | Ordering::Greater) => CalendarDay::Modified,
    })
  }

  fn refresh_changed(&mut self, state: RecorderState) -> core::result::Result<Refresh, Never> {
    Ok(match Equality::from(self.recorder_state == state) {
      Equality::Unequal => Refresh::Modified,
      Equality::Equal => Refresh::Unchanged,
    })
  }

  fn refresh_history(
    &mut self,
    paths: &Paths,
    at: u64,
    calendar_day: CalendarDay,
  ) -> Result<Vec<Span>> {
    let history = LocalFiles::run(read_history(paths, at))?;

    match calendar_day {
      CalendarDay::Modified => self.roll_calendar(at)?,
      CalendarDay::Current => {}
    }

    Ok(history)
  }

  fn roll_calendar(&mut self, at: u64) -> Result<()> {
    let calendar = local_days(at)?;
    let selected = self.roll_calendar_day(&calendar)?;
    let today_ticks = Self::roll_calendar_today_ticks(&calendar)?;
    let Ok(position) = index(selected);
    let day = calendar
      .get(position)
      .ok_or("selected calendar day is unavailable")?;
    let ticks = timeline_ticks(day)?;
    self.calendar = calendar;
    self.day = selected;
    self.today_ticks = today_ticks;
    self.ticks = ticks;
    self.details = None;

    Ok(())
  }

  fn roll_calendar_day(&mut self, calendar: &[Day]) -> Result<u32> {
    Ok(match self.day.cmp(&CURRENT_DAY) {
      Ordering::Equal => CURRENT_DAY,
      Ordering::Less | Ordering::Greater => {
        let Ok(previous) = index(self.day);
        let day = self
          .calendar
          .get(previous)
          .ok_or("selected calendar day is unavailable")?;

        match calendar
          .iter()
          .position(|candidate| candidate.iso == day.iso)
        {
          Some(position) => {
            let Ok(selected_day) = fitted::<_, u32>(position);
            selected_day
          }
          None => 0,
        }
      }
    })
  }

  fn roll_calendar_today_ticks(calendar: &[Day]) -> Result<Vec<(u64, String)>> {
    let today = calendar.last().ok_or("calendar has no current day")?;
    let today_ticks = today.ticks((0..24).step_by(3))?;
    Ok(today_ticks)
  }

  fn select_day(&mut self, number: u32) -> Result<()> {
    let Ok(position) = index(number);
    let day = self
      .calendar
      .get(position)
      .ok_or("selected calendar day is unavailable")?;
    let ticks = timeline_ticks(day)?;
    self.ticks = ticks;
    self.page = Page::Timeline;
    self.day = number;
    self.details = None;
    self.scroll = 0;
    Ok(())
  }

  fn activate(&mut self, action: Action) -> Result<WindowChange> {
    match action {
      Action::Page(page) | Action::PageArrow(page) => {
        let Ok(()) = self.activate_page(page);
      }
      Action::Scope(scope) => {
        self.scope = scope;
        self.scroll = 0;
      }
      Action::Kind(kind) => {
        self.kind = kind;
        self.details = None;
        self.scroll = 0;
      }
      Action::Chart { day, .. } => self.select_day(day)?,
      Action::Step(by) => {
        self.activate_day(by)?;
      }
      Action::Segment { period, .. } => {
        let range = time_range(period)?;
        let Ok(seconds) = period.seconds();
        let Ok(time_spent) = duration(seconds);
        self.details = Some((period, format!("{range}, {time_spent}")));
      }
      Action::Close => return Ok(WindowChange::Close),
    }

    let Ok(_redrawn_for_action) = self.hover.observe(None);
    Ok(WindowChange::StayOpen)
  }

  fn activate_page(&mut self, page: Page) -> core::result::Result<(), Never> {
    match Equality::from(self.page == page) {
      Equality::Unequal => self.focus = None,
      Equality::Equal => {}
    }

    self.page = page;
    self.scroll = 0;
    Ok(())
  }

  fn activate_day(&mut self, by: i32) -> Result<()> {
    let day = self.day.within_limits_add_signed(by).min(CURRENT_DAY);

    match Equality::from(day == self.day) {
      Equality::Unequal => {
        self.select_day(day)?;
      }
      Equality::Equal => {}
    }

    Ok(())
  }

  fn keyboard(&mut self, press: PhysicalKeyPress, frame: &Frame) -> Result<Option<WindowChange>> {
    let Ok(command) = activity::keyboard(press, self.page, self.focus);

    match command {
      KeyAction::Activate(action) => self.activate(action).map(Some),
      KeyAction::Focus(direction) => {
        let Ok(focus) = frame.targets.tab(self.focus, direction);
        self.focus = focus;
        Ok(Some(WindowChange::StayOpen))
      }
      KeyAction::Scroll(by) => {
        self.scroll = i32::wrapping_add(self.scroll, by).clamp(0, frame.max_scroll);
        Ok(Some(WindowChange::StayOpen))
      }
      KeyAction::Ignore => Ok(None),
    }
  }
}

impl Source for Dashboard {
  fn day(&self, position: u32) -> std::result::Result<Option<activity::Day<'_>>, Never> {
    let Ok(slot) = index(position);
    Ok(self.calendar.get(slot).map(|day| activity::Day {
      period: Period {
        start: day.start,
        end: day.end,
      },
      weekday: &day.weekday,
      month: &day.month,
      number: &day.number,
      title: &day.title,
    }))
  }

  fn total(&self, range: Period) -> std::result::Result<u64, Never> {
    model::total(range, &self.history)
  }

  fn lanes(
    &self,
    range: Period,
    kind: Kind,
    view: LaneView,
  ) -> std::result::Result<Vec<Lane<'_>>, Never> {
    model::lanes(&self.history, range, kind, view)
  }
}

fn recorder_state(
  recorder: Option<&Recorder>,
  at: u64,
) -> std::result::Result<RecorderState, Never> {
  let stale = recorder.is_some_and(|value| {
    at.within_limits_subtract(value.updated) > value.interval.wrapping_mul(2).wrapping_add(10)
  });
  Ok(RecorderState::from(stale))
}

fn timeline_ticks(day: &Day) -> Result<Vec<(u64, String)>> {
  day.ticks((0..24).step_by(4))
}

pub trait DashboardServices {
  fn theme(&mut self) -> Result<Theme>;

  fn connect(&mut self) -> Result<Surface>;

  fn monotonic(&mut self) -> core::result::Result<Instant, Never>;
}

pub struct LocalDashboard;

impl DashboardServices for LocalDashboard {
  fn theme(&mut self) -> Result<Theme> {
    let theme = Theme::current()?;
    Ok(theme)
  }

  fn connect(&mut self) -> Result<Surface> {
    let surface = Surface::run(Surface::connect())?;
    Ok(surface)
  }

  fn monotonic(&mut self) -> core::result::Result<Instant, Never> {
    SystemMonotonicClock::run(console_core_time::monotonic_time())
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn open<Dependency: DashboardServices>(
  paths: &Paths,
) -> impl Effect<(), Failure, Dependency> {
  move |services: &mut Dependency| show(paths, services)
}

fn show(paths: &Paths, services: &mut impl DashboardServices) -> Result<()> {
  let mut surface = services.connect()?;
  surface.perform(Surface::request_window_sized(
    &Window {
      app_id: String::from(APP_ID),
      title: String::from(WINDOW_TITLE),
    },
    activity::WINDOW_SIZE,
  ))?;
  let app = Dashboard::new(paths)?;
  let theme = services.theme()?;
  let Ok(history) = RefreshHistory::new();
  surface.perform(Surface::configured())?;
  let Ok(at) = services.monotonic();
  let starting = WindowSession {
    app,
    theme,
    history,
    surface,
    frame: Frame::default(),
    scrollbar_grab: None,
    drawing: Drawing::Needed,
    last_refresh: at,
    last_problem: Distinct::Unknown,
  };

  iterate((starting, services), |(mut window, desktop)| {
    Ok(match window.turn(paths, desktop) {
      Ok(WindowChange::StayOpen) => Step::Again((window, desktop)),
      Ok(WindowChange::Close) => {
        let Ok(()) = window.surface.perform(Surface::hide());
        Step::Halt(Ok(()))
      }
      Err(fault) => Step::Halt(Err(fault)),
    })
  })?
}

#[derive(Clone, Copy, PartialEq)]
enum Drawing {
  Needed,
  Shown { room: Size<u32>, scale: Scale },
}

struct WindowSession {
  app: Dashboard,
  theme: Theme,
  surface: Surface,
  history: RefreshHistory,
  frame: Frame,
  scrollbar_grab: Option<Grab>,
  drawing: Drawing,
  last_refresh: Instant,
  last_problem: Distinct<String>,
}

impl WindowSession {
  fn turn(
    &mut self,
    paths: &Paths,
    services: &mut impl DashboardServices,
  ) -> Result<WindowChange> {
    let closed = self.turn_closed()?;

    match closed {
      Closed::Yes => return Ok(WindowChange::Close),
      Closed::No => {}
    }

    let Ok(presses) = self.surface.physical_key_presses();

    for press in presses {
      let action = self.app.keyboard(press, &self.frame)?;

      match action {
        Some(WindowChange::Close) => return Ok(WindowChange::Close),
        Some(WindowChange::StayOpen) => self.drawing = Drawing::Needed,
        None => {}
      }
    }

    let Ok(pointers) = self.surface.pointer_events();

    for pointer in pointers {
      let action = self.pointer(pointer)?;

      match action {
        WindowChange::Close => return Ok(WindowChange::Close),
        WindowChange::StayOpen => {}
      }
    }

    let Ok(refreshed_at) = services.monotonic();
    let Ok(()) = self.refresh(paths, refreshed_at);
    let Ok(history_at) = services.monotonic();
    let Ok(()) = self.refresh_browser_history(paths, history_at);
    let Ok(target) = self.frame.targets.under_pointer(&self.surface);
    let Ok(feedback) = self.app.hover.observe(target);

    self.turn_with_feedback(feedback)
  }

  fn turn_closed(&mut self) -> Result<Closed> {
    self.draw()?;
    self
      .surface
      .perform(Surface::wait(&[], Some(Duration::from_secs(1))))?;

    let closed = self.surface.closed()?;
    Ok(closed)
  }

  fn turn_with_feedback(&mut self, feedback: Option<RepaintHover>) -> Result<WindowChange> {
    match feedback {
      Some(RepaintHover) => self.drawing = Drawing::Needed,
      None => {}
    }

    Ok(WindowChange::StayOpen)
  }

  fn draw(&mut self) -> Result<()> {
    let Ok(logical) = self.surface.logical();
    let room = match logical {
      Some(room) => room,
      None => return Ok(()),
    };
    let Ok(scale) = self.surface.scale();
    let current = Drawing::Shown { room, scale };

    match Equality::from(current == self.drawing) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    let Ok(frame) = self.layout(room);
    self.frame = frame;

    self.draw_room(room, current)
  }

  fn draw_room(&mut self, room: Size<u32>, current: Drawing) -> Result<()> {
    match self.app.scroll.cmp(&self.frame.max_scroll) {
      Ordering::Greater => {
        self.app.scroll = self.frame.max_scroll;
        let Ok(scrolled) = self.layout(room);
        self.frame = scrolled;
      }
      Ordering::Less | Ordering::Equal => {}
    }

    let Ok(target) = self.frame.targets.under_pointer(&self.surface);
    let Ok(feedback) = self.app.hover.observe(target);

    match feedback {
      Some(RepaintHover) => {
        let Ok(next) = self.layout(room);
        self.frame = next;
      }
      None => {}
    }

    self.frame.paint(&mut self.surface, room)?;
    self.drawing = current;
    Ok(())
  }

  fn layout(&self, room: Size<u32>) -> std::result::Result<Frame, Never> {
    let Ok(bounds) = self.app.browser_bounds();
    let Ok(browser_history) = self.history.view(self.app.scope, bounds);
    let Ok(view) = self.app.view(browser_history);

    activity::draw(&view, room, self.theme)
  }

  fn refresh_browser_history(
    &mut self,
    paths: &Paths,
    at: Instant,
  ) -> std::result::Result<(), Never> {
    let Ok(available) = self.app.browser_bounds();
    let bounds = match available {
      Some(current) => current,
      None => return Ok(()),
    };
    let Ok(received) = self.history.receive(bounds, at);

    match self.app.page {
      Page::Overview | Page::Timeline => {}
      Page::BrowserHistory => {
        let Ok(requested) = self.history.poll(paths, bounds, at);

        let Ok(()) = self.prepare_requested(received, requested);
      }
    }

    Ok(())
  }

  fn prepare_requested(
    &mut self,
    received: Refresh,
    requested: Refresh,
  ) -> core::result::Result<(), Never> {
    match (received, requested) {
      (Refresh::Modified, _) | (_, Refresh::Modified) => self.drawing = Drawing::Needed,
      (Refresh::Unchanged, Refresh::Unchanged) => {}
    }

    Ok(())
  }

  fn pointer(&mut self, event: PointerEvent) -> Result<WindowChange> {
    match event {
      PointerEvent::Down { at: (x, y) } => return self.press(Point { x, y }),
      PointerEvent::Scrolled { by } => {
        let position =
          (f64::from(self.app.scroll) + by).clamp(0.0, f64::from(self.frame.max_scroll));
        let Ok(scroll) = toward_zero_i32(position);

        let Ok(()) = self.pointer_for_scrolled(scroll);

        self.app.scroll = scroll;
      }
      PointerEvent::Moved { at: (x, y) } => match (self.frame.scrollbar, self.scrollbar_grab) {
        (Some(bar), Some(grab)) => {
          let Ok(scroll) = bar.position(Point { x, y }, grab);
          self.app.scroll = scroll;
          self.drawing = Drawing::Needed;
        }
        (_, None) => {}
        (None, Some(_)) => self.scrollbar_grab = None,
      },
      PointerEvent::Up
      | PointerEvent::Cancelled
      | PointerEvent::Left
      | PointerEvent::Pinched { .. } => {
        self.scrollbar_grab = None;
      }
    }

    Ok(WindowChange::StayOpen)
  }

  fn pointer_for_scrolled(&mut self, scroll: i32) -> core::result::Result<(), Never> {
    match Equality::from(scroll == self.app.scroll) {
      Equality::Unequal => self.drawing = Drawing::Needed,
      Equality::Equal => {}
    }

    Ok(())
  }

  fn press(&mut self, at: Point<f64>) -> Result<WindowChange> {
    self.scrollbar_grab = None;
    let scrollbar = self.frame.scrollbar.and_then(|bar| {
      let Ok(press) = bar.press(at);
      press
    });

    match scrollbar {
      Some(press) => {
        self.scrollbar_grab = Some(press.grab);

        match press.scroll {
          Some(scroll) => {
            self.app.scroll = scroll;
            self.drawing = Drawing::Needed;
          }
          None => {}
        }

        return Ok(WindowChange::StayOpen);
      }
      None => {}
    }

    self.app.focus = None;
    let change = self.press_change(at)?;

    self.press_with_change(change)
  }

  fn press_change(&mut self, at: Point<f64>) -> Result<WindowChange> {
    let Ok(press) = activity::press(&self.frame, at);
    Ok(match press {
      Press::Activate(action) => self.app.activate(action)?,
      Press::MoveWindow => {
        self.surface.move_window()?;
        WindowChange::StayOpen
      }
      Press::Ignore => WindowChange::StayOpen,
    })
  }

  fn press_with_change(&mut self, change: WindowChange) -> Result<WindowChange> {
    match change {
      WindowChange::StayOpen => self.drawing = Drawing::Needed,
      WindowChange::Close => {}
    }

    Ok(change)
  }

  fn refresh(&mut self, paths: &Paths, at: Instant) -> core::result::Result<(), Never> {
    let since_refresh = at.time_since_or_zero(self.last_refresh);

    match since_refresh.cmp(&Duration::from_secs(1)) {
      Ordering::Less => return Ok(()),
      Ordering::Equal | Ordering::Greater => self.last_refresh = at,
    }

    match self.app.refresh(paths) {
      Ok(change) => {
        let Ok(()) = self.refresh_for_change(change);
      }
      Err(fault) => {
        let Ok(()) = self.refresh_for_fault(&fault);
      }
    }

    match self.theme.refresh() {
      Ok(Refresh::Modified) => self.drawing = Drawing::Needed,
      Ok(Refresh::Unchanged) => {}
      Err(fault) => console_core_logging::debug!("Habits theme: {fault}"),
    }

    Ok(())
  }

  fn refresh_for_change(&mut self, change: Refresh) -> core::result::Result<(), Never> {
    match change {
      Refresh::Modified => self.drawing = Drawing::Needed,
      Refresh::Unchanged => {}
    }

    self.last_problem.invalidate()
  }

  fn refresh_for_fault(
    &mut self,
    fault: &std::boxed::Box<dyn std::error::Error>,
  ) -> core::result::Result<(), Never> {
    let Ok(changed) = self.last_problem.changed(fault.to_string());

    match changed {
      Some(message) => {
        console_core_logging::warn!("Habits history: {message}");
        self.app.problem = Some("Could not refresh activity");
        self.drawing = Drawing::Needed;
      }
      None => {}
    }

    Ok(())
  }
}
