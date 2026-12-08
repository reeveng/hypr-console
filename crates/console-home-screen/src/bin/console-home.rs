//! The home screen, drawn on the wallpaper.
//!
//! This desktop opened into nothing. A wallpaper and a bar, and every
//! application behind a button someone had to know about first -- which is
//! the one thing a phone, a console and a laptop all decline to do. So the
//! applications are on the screen: panes of them over the wallpaper -- as
//! many as what is on them needs -- walked with the d-pad, opened with A, and
//! arranged with Y.
//!
//! ## It draws itself
//!
//! There was a toolkit under this: a window, a grid of boxes, a stylesheet
//! with the measurements written into it on every redraw, and four gesture
//! controllers per square. None of it decided anything. What fits was already
//! `console_home_screen::shape`, what a press means was already `moved` and
//! `touched`, and what colour a thing is was already the palette -- so the
//! toolkit's whole contribution was a second copy of the answers, in widgets,
//! and a dependency this desktop carries on every machine for one program.
//!
//! What is here instead is a layer surface of our own, a list of shapes, and a
//! loop that waits on everything at once. `console_home_screen::shape::laid`
//! says where a square goes, this puts a plate, a picture and a name there,
//! and `console_draw_painting` is the only thing in the tree that has heard of
//! the rasterizer. The stylesheet is gone and what it said is [`Wears`], which is the
//! same sentences in a type.
//!
//! **A plate is a wash, and a wash is not a shape.** `alpha(@night, 0.34)` is
//! what the squares stood on, and a colour in this tree is an `Oklch` with no
//! alpha in it: a shape carrying one would be a field on `Panel` and every
//! panel in the tree written again. So the wash is mixed here instead --
//! `console_core_color::over`, the ink over the ground, at the share the
//! stylesheet asked for -- which is the same colour anywhere the wallpaper is
//! near the ground it was chosen against and a flatter one where it is not.
//! What would give it back is a shape that carries how much of what is behind
//! it comes through, and that is one decision for every surface here rather
//! than this one.
//!
//! ## It is the desktop, not a thing on top of it
//!
//! `console_onscreen::SYSTEM_SURFACES` names it, so the shoulders still
//! change workspace, the left Legion button still leaves for Steam, and the
//! paddles still do what they do everywhere. The d-pad is its own from the
//! moment it is drawn; A and Y become its own once the d-pad has woken it.
//! `Mode::Home` and `Mode::Standing` are where that is decided. `Under::AWindow`
//! is the same sentence to the compositor: the surface is on the bottom layer,
//! over the wallpaper and under everything a person opens.
//!
//! ## It is told what the pad did, and holds no keyboard
//!
//! Every other surface here hears the pad as keys, and this one cannot. It is
//! drawn under everything and never in front, so the only way it could take
//! the keyboard was to ask for it exclusively -- which Hyprland answers by
//! handing it every pointer and every touch on the screen, wherever they land,
//! because that is what the thing it was written for needs. Stored that way this
//! swallowed every tap on the bar: the launcher, the keyboard, the music and
//! the sound opened nothing, and the bar looked broken while it was never
//! being touched. So the daemon says what the pad did, over
//! `console_onscreen::homeward`, and this holds nothing.
//!
//! ## And it starts asleep
//!
//! A highlight is a claim on A. Drawn from the moment the surface was, it
//! claimed A for every minute the machine was on, and a thumb on the touchpad
//! had a pointer with nothing to press. So nothing is highlighted until the
//! d-pad says so, and the first press of it raises the highlight where it was
//! rather than moving it -- what is under a highlight has to be seen before it
//! can be meant.
//!
//! ## And the pointer moves the highlight, without waking anything
//!
//! There is a pointer on this machine -- the touchpad's, and the left
//! stick's -- and it walked over these squares without any of them answering,
//! which is the one arrangement nothing else on the desktop has. So a square
//! under the pointer stands up exactly as the d-pad leaves it.
//!
//! It costs nothing to say so. Asleep, A is the click, and the click lands on
//! whatever the pointer is over, which is the square that is standing up: the
//! highlight is already what A does, and pointing at one does not have to
//! claim A to be true. So the pointer moves the highlight and never wakes
//! anything, and the d-pad goes on owning what "awake" means here. What it
//! does change is the press above: a highlight the pointer has already raised
//! has already been seen, so the d-pad's first press moves it like any other
//! rather than raising what is up.
//!
//! The highlight goes when the pointer leaves the squares, because a highlight
//! with nothing pointing at it is an offer no one is making: by then the
//! pointer is over the bar, and A is the bar's. A pointer that has left the
//! surface altogether says so once, as `PointerEvent::Left`, because a surface
//! hears nothing at all about a pointer that is somewhere else.
//!
//! ## And it goes away when there is something to look at
//!
//! A window on the workspace is what someone is doing, and the home screen is
//! what they do it from. So the surface is put away while a window is up --
//! which is also what keeps the wallpaper's own reading of "is anything in
//! front of me" true, and what keeps A a click while a game is on the screen.
//!
//! ## Swiping
//!
//! The panes are swiped with a finger on the surface itself, which wants
//! nothing of the compositor. Hyprland's own workspace swipe is the touchpad's,
//! and a plugin -- hyprgrass -- is what a gesture *over someone else's window*
//! would need. Neither is this: the finger is on the home screen, and the home
//! screen is the thing that reads it.
//!
//! Which means the same finger is on a square, and a swipe and a tap both end
//! with it coming up. `console_home_screen::touched` is what separates them, so
//! the flick that moves the panes is not also a press of whatever it started
//! on, and `flicked` is which way it went. A toolkit measured that in pixels a
//! second and this measures it in pixels: a thumb dragged the width of two
//! squares meant the next pane whether it was quick about it or not, and the
//! speed of it was a threshold nobody could have named on purpose.
//!
//! ## A bare square is not tapped into the picker
//!
//! Most of the home screen is empty most of the time, and a flick that stops
//! short of `DRIFT` is a tap -- so the finger that meant to change panes and
//! did not travel far enough put the whole list of applications on the screen
//! instead, from a square no one was aiming at. The same square answers the
//! d-pad, where it cannot happen: the highlight had to be walked there first,
//! and A on it is a sentence someone finished.
//!
//! So who is asking decides it. `console_home_screen::on_a_bare_square` is
//! that question and `Reached` is the answer: a button chooses, a finger
//! waits. The finger still has the picker -- holding a bare square is already
//! `lift`, and `lift` on a square with nothing to pick up is `place` -- so
//! nothing is taken away, it is moved onto the gesture that cannot be arrived
//! at by accident. A square that has something on it is unchanged either way:
//! a tap opens it, which is what a tap on a thing has always meant.
//!
//! A finger that has been down long enough without travelling lifts the tile.
//! The event loop also schedules a retry if the picture cache is still building
//! icons for the current page.
//!
//! ## And what it is carrying is said out loud
//!
//! Nothing outside this process could see a square in the hand: the
//! arrangement is only written when the square is put back down, and what is
//! held in between is not a window, a layer or a file. So
//! `console_onscreen::carrying` is written wherever that changes, and the
//! machine can be asked whether someone is holding an application instead of
//! being photographed to find out.

use console_core_places::LocalPlaces;
use console_operating_system_linux::{
  run_shared,
  unix_datagram::{self, LocalDatagrams},
};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError, TrySendError};
use std::time::{Duration, Instant};

use console_applications::entry::Application;
use console_applications::found::{self, LocalDiscovery};
use console_compositor::events::CompositorEvent;
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::Stored;
use console_core_color::palette::LocalPalette;
use console_core_color::palette::{self, PaletteError, WearingError};
use console_core_color::{Ansi, Ground, Oklch, Rgba, over};
use console_core_geometry::{Point, Size};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_shapes::{Edge, Font, Panel, Picture, Round, Shape, Text, Weight};
use console_draw_painting::{Frame, Run, painter};
use console_draw_surface::{
  Activation, Anchor, Closed, Keyboard, LayerSupport, Margin, Part, PointerCursor, PointerEvent,
  Room, Scale, Surface, SurfaceError, Under, Visible, Wanted,
};
use console_events::again::Worth;
use console_home_screen::shape::{self, Layout};
use console_home_screen::{
  Bare, Flick, HomeScreen, LongPress, Moved, On, Reached, Spot, Touch, Way, classify_touch,
  flicked, long_press, moved, nudged, on_a_bare_square, paned,
};
use console_onscreen::{Hand, Over, PadInput, WakeState, over_the_desktop};
use console_panel_user_interface::pictures::Side;
use console_program_contract::EventGroup;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

const NAMESPACE: &str = "console-home";

const FONT: &str = "Noto Sans";

const AND_SO_ON: char = '\u{2026}';

const WIDE_ENOUGH: u32 = 4096;

const WHATEVER_THE_SCREEN_IS: Size<u32> = Size {
  width: 0,
  height: 0,
};

const SOON: Duration = Duration::from_millis(250);

const A_MOMENT: Duration = Duration::from_millis(10);

const SAID_AT_ONCE: [u8; 64] = [0; 64];

const A_MOUTHFUL: [u8; 1024] = [0; 1024];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Showing {
  Yes,
  No,
}

#[derive(Clone, Copy)]
enum Change {
  Unchanged,
  Changed,
}

impl From<bool> for Change {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Changed,
      false => Self::Unchanged,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
  AWindow,
  NoWindows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Woke {
  Already,
  Just,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Put {
  Back,
  NothingCarried,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pointer {
  OnASquare,
  Elsewhere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shows {
  AHighlight,
  Unhighlighted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holding {
  Application,
  Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Carried {
  Yes,
  No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
  ForAPicture,
  Ready,
}

struct Carrying {
  name: String,
  from: Spot,
}

struct TouchState {
  from: (f64, f64),
  at: (f64, f64),
  since: Instant,
  on: Option<Spot>,
  held: LongPress,
}

type Named = BTreeMap<String, (Application, String)>;

struct Screen {
  here: Spot,
  home: HomeScreen,
  applications: Named,
  carrying: Option<Carrying>,
  woken: WakeState,
  pointer: Pointer,
  seen: Option<(Spot, (f64, f64))>,
  settled: Option<Showing>,
  grid: shape::Shape,
  finger: Option<TouchState>,
  labels: BTreeMap<(String, u32, u32), MeasuredText>,
  content_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MeasuredText {
  said: String,
  width: u32,
}

struct Wears {
  plate: Oklch,
  bare: Oklch,
  edge: Oklch,
  carried: Oklch,
  held: Oklch,
  text: Oklch,
  dot: Oklch,
  here: Oklch,
}

struct Drawing {
  shapes: Vec<Shape>,
  touching: Vec<Tile>,
  waiting: Waiting,
}

struct Tile {
  spot: Spot,
  plate: Panel,
  holding: Holding,
  carried: Carried,
}

impl Screen {
  fn new(grid: shape::Shape) -> Result<Screen, Never> {
    Ok(Screen {
      here: Spot::FIRST,
      home: HomeScreen::default(),
      applications: BTreeMap::new(),
      carrying: None,
      woken: WakeState::No,
      pointer: Pointer::Elsewhere,
      seen: None,
      settled: None,
      grid,
      finger: None,
      labels: BTreeMap::new(),
      content_revision: 0,
    })
  }

  fn handle_input(&mut self, said: PadInput) -> Result<(), Never> {
    let way = match said {
      PadInput::Up => Some(Way::Up),
      PadInput::Down => Some(Way::Down),
      PadInput::Left => Some(Way::Left),
      PadInput::Right => Some(Way::Right),
      PadInput::Pressed
      | PadInput::More
      | PadInput::Back
      | PadInput::Again
      | PadInput::Payload
      | PadInput::Off => None,
    };

    match way {
      Some(way_2) => {
        let woke = self.wakes()?;

        match (woke, self.pointer) {
          (Woke::Already, _) | (Woke::Just, Pointer::OnASquare) => {
            let panes = self.panes()?;

            let moved = moved(self.here, way_2, panes, self.grid)?;

            self.here = moved;
          }
          (Woke::Just, Pointer::Elsewhere) => {}
        }

        return Ok(());
      }
      None => {}
    }

    match said {
      PadInput::Pressed => self.press(Activation::Focused),
      PadInput::More => self.ways(),
      PadInput::Back => {
        let put = self.put_back()?;

        match put {
          Put::Back => Ok(()),
          Put::NothingCarried => self.sleeps(),
        }
      }
      PadInput::Again => self.reshaped(),
      PadInput::Payload => self.lift(),
      PadInput::Off => self.take_off(),
      PadInput::Up | PadInput::Down | PadInput::Left | PadInput::Right => Ok(()),
    }
  }

  fn wakes(&mut self) -> Result<Woke, Never> {
    match self.woken {
      WakeState::Yes => return Ok(Woke::Already),
      WakeState::No => {}
    }

    self.woken = WakeState::Yes;

    match console_onscreen::set_awake(WakeState::Yes) {
      Ok(()) => {}
      Err(fault) => eprintln!("console-home: no one was told it is awake: {fault}"),
    }

    Ok(Woke::Just)
  }

  fn sleeps(&mut self) -> Result<(), Never> {
    match self.woken {
      WakeState::Yes => {}
      WakeState::No => return Ok(()),
    }

    self.woken = WakeState::No;

    match console_onscreen::set_awake(WakeState::No) {
      Ok(()) => {}
      Err(fault) => eprintln!("console-home: no one was told it is asleep: {fault}"),
    }

    Ok(())
  }

  fn shows(&self) -> Result<Shows, Never> {
    Ok(match (self.woken, self.pointer) {
      (WakeState::Yes, _) | (_, Pointer::OnASquare) => Shows::AHighlight,
      (WakeState::No, Pointer::Elsewhere) => Shows::Unhighlighted,
    })
  }

  fn pointed(&mut self, spot: Spot, at: (f64, f64)) -> Result<(), Never> {
    let (was, from) = match self.seen {
      Some((was, from)) => (was, from),
      None => {
        self.seen = Some((spot, at));
        return self.stands_on(spot);
      }
    };

    let nudged = nudged(from, at)?;

    match (was == spot, nudged) {
      (true, Moved::NotAtAll) => Ok(()),
      (true, Moved::Somewhere) | (false, _) => {
        self.seen = Some((spot, at));
        self.stands_on(spot)
      }
    }
  }

  fn stands_on(&mut self, spot: Spot) -> Result<(), Never> {
    self.here = spot;
    self.pointer = Pointer::OnASquare;

    Ok(())
  }

  fn nothing_pointed(&mut self) -> Result<(), Never> {
    self.pointer = Pointer::Elsewhere;
    self.seen = None;

    Ok(())
  }

  fn hand(&self) -> Result<Hand, Never> {
    Ok(
      self
        .carrying
        .as_ref()
        .map_or(Hand::Empty, |_| Hand::Carries),
    )
  }

  fn told_hand(&self) -> Result<(), Never> {
    let hand = self.hand()?;

    match console_onscreen::set_hand(hand) {
      Ok(()) => {}
      Err(fault) => {
        eprintln!("console-home: no one was told what is in its hand: {fault}");
      }
    }

    Ok(())
  }

  fn panes(&self) -> Result<u32, Never> {
    let hand = self.hand()?;

    let carried = match hand {
      Hand::Carries => 1,
      Hand::Empty => 0,
    };

    let panes = self.home.panes()?;

    Ok(panes.saturating_add(carried))
  }

  fn name_at(&self, spot: Spot) -> Result<Option<String>, Never> {
    let at = self.home.at(spot)?;

    Ok(at.map(str::to_string))
  }

  fn on(&self, spot: Spot) -> Result<(Option<String>, Carried), Never> {
    let Ok(standing) = self.name_at(spot);

    let carrying = match self.carrying.as_ref() {
      Some(carrying) => carrying,
      None => return Ok((standing, Carried::No)),
    };

    Ok(match (spot == self.here, spot == carrying.from) {
      (true, _) => (Some(carrying.name.clone()), Carried::Yes),
      (false, true) => (None, Carried::No),
      (false, false) => (standing, Carried::No),
    })
  }

  fn press(&mut self, activation: Activation<Spot>) -> Result<(), Never> {
    let reached = match activation {
      Activation::Focused => Reached::ByButton,
      Activation::At(_) => Reached::ByTouch,
    };

    let target = {
      let Ok(optional_target) = activation.resolve(|| Some(self.here), Some);

      match optional_target {
        Some(matched_target) => matched_target,
        ::core::option::Option::None => return Ok(()),
      }
    };

    self.here = target;

    let hand = self.hand()?;

    match hand {
      Hand::Carries => return self.put_down(),
      Hand::Empty => {}
    }

    let name = self.name_at(self.here)?;

    let name_3 = match name {
      Some(name_2) => name_2,
      None => {
        let Ok(bare) = on_a_bare_square(reached);

        return match bare {
          Bare::Chooses => self.place(),
          Bare::Waits => Ok(()),
        };
      }
    };

    let application = self
      .applications
      .get(&name_3)
      .map(|(application, _)| application.clone());

    match application {
      Some(application_2) => {
        self.hands_over()?;

        let command = LocalDiscovery::run(found::command(&application_2))?;

        match command {
          Some(arguments) => {
            let Ok(()) = console_panel_user_interface::running::pressed(
              console_panel_user_interface::running::left_running(&arguments),
            );
          }
          None => {}
        }
      }
      None => eprintln!(
        "console-home: {name} is not on this machine any more",
        name = name_3
      ),
    }

    Ok(())
  }

  fn lift(&mut self) -> Result<(), Never> {
    let hand = self.hand()?;

    match hand {
      Hand::Carries => return self.put_down(),
      Hand::Empty => {}
    }

    let from = self.here;

    let name = self.name_at(from)?;

    let name_3 = match name {
      Some(name_2) => name_2,
      None => return self.place(),
    };

    self.wakes()?;

    self.carrying = Some(Carrying { name: name_3, from });

    self.told_hand()
  }

  fn put_down(&mut self) -> Result<(), Never> {
    let (name, from) = match self.carrying.take() {
      Some(Carrying { name, from }) => (name, from),
      None => return Ok(()),
    };

    self.told_hand()?;

    let here = self.here;
    let there = self.name_at(here)?;

    self.content_revision = self.content_revision.wrapping_add(1);
    self.home.remove(from)?;

    self.home.place(here, &name)?;

    match there {
      Some(there_2) => self.home.place(from, &there_2)?,
      None => {}
    }

    self.keep()
  }

  fn put_back(&mut self) -> Result<Put, Never> {
    let Ok(hand) = self.hand();

    match hand {
      Hand::Carries => self.carrying = None,
      Hand::Empty => return Ok(Put::NothingCarried),
    }

    self.told_hand()?;

    Ok(Put::Back)
  }

  fn ways(&mut self) -> Result<(), Never> {
    let hand = self.hand()?;

    match hand {
      Hand::Carries => return Ok(()),
      Hand::Empty => {}
    }

    let name = self.name_at(self.here)?;

    let name_3 = match name {
      Some(name_2) => name_2,
      None => return self.place(),
    };

    self.hands_over()?;

    console_panel_user_interface::running::pressed(
      console_panel_user_interface::running::left_running(&["home-square".to_string(), name_3]),
    )
  }

  fn place(&mut self) -> Result<(), Never> {
    self.hands_over()?;

    let said = self.here.serialize()?;

    console_panel_user_interface::running::pressed(
      console_panel_user_interface::running::left_running(&[
        "launcher".to_string(),
        "--place".to_string(),
        said,
      ]),
    )
  }

  fn take_off(&mut self) -> Result<(), Never> {
    let here = self.here;

    self.content_revision = self.content_revision.wrapping_add(1);
    self.home.remove(here)?;

    self.keep()
  }

  fn hands_over(&mut self) -> Result<(), Never> {
    self.sleeps()
  }

  fn reshaped(&mut self) -> Result<(), Never> {
    let grid = asked_shape()?;

    match Change::from(self.grid != grid) {
      Change::Unchanged => {}
      Change::Changed => {
        self.grid = grid;
        self.labels.clear();
      }
    }

    self.reread()?;

    let on = self.here.on_the_grid(grid)?;

    match on {
      On::OutsideGrid => self.here = Spot::FIRST,
      On::TheGrid => {}
    }

    Ok(())
  }

  fn reread(&mut self) -> Result<(), Never> {
    let Ok(home) = LocalPlaces::run(console_core_places::home());

    let hers = match home {
      Some(hers) => hers,
      None => return Ok(()),
    };

    let Ok(standing) = standing();
    let Ok(held) = LocalFiles::run(console_home_screen::kept(&hers, standing));

    let mut home_3 = match held {
      Stored::Text(said) => HomeScreen::read(&said)?,
      Stored::Absent => self.first()?,
      Stored::Failed(fault) => {
        eprintln!("console-home: the home screen: {fault}");

        return Ok(());
      }
    };

    let Ok(()) = home_3.update_application_names(|name| self.applications.contains_key(name));
    let home_2 = home_3.fitted(self.grid)?;

    match Change::from(self.home != home_2) {
      Change::Unchanged => return Ok(()),
      Change::Changed => {}
    }

    self.home = home_2;
    self.content_revision = self.content_revision.wrapping_add(1);

    self.keep()
  }

  fn first(&self) -> Result<HomeScreen, Never> {
    let names: Vec<String> = self.applications.keys().cloned().collect();
    let counted = LocalDiscovery::run(found::load_counts())?;

    let order = console_applications::counts::order(&names, &counted)?;

    HomeScreen::first(&order, self.grid)
  }

  fn keep(&self) -> Result<(), Never> {
    let Ok(home) = LocalPlaces::run(console_core_places::home());

    let hers = match home {
      Some(hers) => hers,
      None => {
        eprintln!("console-home: no home to keep the home screen in; leaving it as it is");

        return Ok(());
      }
    };

    let Ok(standing) = standing();
    let Ok(at) = console_home_screen::file(&hers, standing);

    let Ok(occupancy) = self.home.occupancy();

    match occupancy {
      console_home_screen::Holding::Occupied => {}
      console_home_screen::Holding::Empty => {
        let Ok(existing) = LocalFiles::run(console_core_atomic_writes::read(&at));

        match existing {
          Stored::Absent => return Ok(()),
          Stored::Text(_) | Stored::Failed(_) => {}
        }
      }
    }

    match LocalFiles::run(console_home_screen::keep(&hers, standing, &self.home)) {
      Ok(()) => {}
      Err(fault) => eprintln!("console-home: {fault}"),
    }

    Ok(())
  }

  fn settle(&mut self, surface: &mut Surface, drew: &mut Option<Presented>) -> Result<(), Never> {
    let Ok((holds, over)) = see_desktop();

    let showing = match holds {
      Holds::AWindow => Showing::No,
      Holds::NoWindows => Showing::Yes,
    };

    match Change::from(self.settled.replace(showing) != Some(showing)) {
      Change::Unchanged => {}
      Change::Changed => {
        let Ok(()) = self.change_surface(showing, surface, drew);
      }
    }

    match (showing, over) {
      (Showing::Yes, Over::Clear) => {}
      _ => {
        self.nothing_pointed()?;

        self.sleeps()?;
      }
    }

    Ok(())
  }

  fn change_surface(
    &mut self,
    showing: Showing,
    surface: &mut Surface,
    drew: &mut Option<Presented>,
  ) -> Result<(), Never> {
    let Ok(()) = surface.perform(Surface::hide());
    *drew = None;
    self.finger = None;
    self.nothing_pointed()?;

    match showing {
      Showing::Yes => {
        let Ok(wanted) = covering();

        match surface.perform(Surface::show(&wanted)) {
          Ok(()) => {}
          Err(fault) => eprintln!("console-home: no surface to draw on: {fault}"),
        }
      }
      Showing::No => {}
    }

    Ok(())
  }
}

fn covering() -> Result<Wanted, Never> {
  Ok(Wanted {
    namespace: NAMESPACE.to_string(),
    anchor: Anchor::Whole,
    size: WHATEVER_THE_SCREEN_IS,
    margin: Margin::default(),
    keyboard: Keyboard::Declines,
    room: Room::Around,
    under: Under::AWindow,
  })
}

fn up(many: i32) -> Result<u32, Never> {
  fitted(many.max(0))
}

fn out(many: u32) -> Result<i32, Never> {
  fitted(many)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Centred {
  room: u32,
  thing: u32,
}

fn middle(centred: Centred) -> Result<i32, Never> {
  let Centred { room, thing } = centred;
  let Ok(room_2) = out(room);
  let Ok(thing_2) = out(thing);

  Ok(room_2.saturating_sub(thing_2).saturating_div(2))
}

fn plate(laid: &Layout, rounding: i32) -> Result<Panel, Never> {
  let Ok(round) = up(rounding);

  Ok(Panel {
    at: laid.plate.at,
    size: laid.plate.size,
    round: Round(round),
    fill: Oklch::BLACK,
    edge: Edge::None,
  })
}

fn edged(plate: Panel, fill: Oklch, color: Oklch) -> Result<Panel, Never> {
  let Ok(wide) = up(shape::BORDER);

  Ok(Panel {
    fill,
    edge: Edge::Of { wide, color },
    ..plate
  })
}

fn icon(at: &str, icon: &shape::Plate, wanted: &mut Vec<String>) -> Result<Option<Shape>, Never> {
  match at.len() {
    0 => return Ok(None),
    1.. => {}
  }

  let Ok(held) =
    console_panel_user_interface::pictures::pixels_at(Path::new(at), Side(icon.size.width));

  Ok(match held {
    Some(held_2) => {
      let Ok(picture) = Picture::rectangular(icon.at, icon.size, held_2);

      Some(Shape::Picture(picture))
    }
    None => {
      wanted.push(at.to_string());

      None
    }
  })
}

fn words(said: &str, wide: u32, font: &Font) -> Result<MeasuredText, Never> {
  let whole = console_draw_painting::measure_text(
    Run {
      said,
      weight: Weight::Plain,
      width: WIDE_ENOUGH,
    },
    font,
  )?;

  match whole.width.cmp(&wide) {
    Ordering::Less | Ordering::Equal => {
      return Ok(MeasuredText {
        said: said.to_string(),
        width: whole.width,
      });
    }
    Ordering::Greater => {}
  }

  let letters: Vec<char> = said.chars().collect();

  let fits = (0..letters.len()).rev().find_map(|keep| {
    let mut cut: String = letters.iter().take(keep).collect();

    cut.push(AND_SO_ON);

    let Ok(size) = console_draw_painting::measure_text(
      Run {
        said: &cut,
        weight: Weight::Plain,
        width: WIDE_ENOUGH,
      },
      font,
    );

    match size.width.cmp(&wide) {
      Ordering::Less | Ordering::Equal => Some(MeasuredText {
        said: cut,
        width: size.width,
      }),
      Ordering::Greater => None,
    }
  });

  Ok(match fits {
    Some(fits_2) => fits_2,
    None => MeasuredText {
      said: String::new(),
      width: 0,
    },
  })
}

fn label(screen: &mut Screen, said: &str, wide: u32, font: &Font) -> Result<MeasuredText, Never> {
  let asked = (said.to_string(), wide, font.height);

  match screen.labels.get(&asked) {
    Some(found) => return Ok(found.clone()),
    None => {}
  }

  let Ok(fitted) = words(said, wide, font);

  screen.labels.insert(asked, fitted.clone());

  Ok(fitted)
}

fn drawing(screen: &mut Screen, wears: &Wears, room: (i32, i32)) -> Result<Drawing, Never> {
  let grid = screen.grid;
  let square = shape::square(room, grid)?;
  let Ok(side) = up(square.icon);
  let Ok(tall) = up(square.named);
  let font = Font {
    family: FONT.to_string(),
    height: tall,
  };
  let panes = screen.panes()?;

  match screen.here.pane.cmp(&panes) {
    Ordering::Equal | Ordering::Greater => screen.here.pane = panes.saturating_sub(1),
    Ordering::Less => {}
  }

  let here = screen.here;
  let inset = square.padding.saturating_mul(2);
  let Ok(label_inset) = up(inset);
  let mut shapes: Vec<Shape> = Vec::new();
  let mut touching: Vec<Tile> = Vec::new();
  let mut wanted: Vec<String> = Vec::new();

  for row in 0..grid.rows {
    for column in 0..grid.columns {
      let spot = Spot {
        pane: here.pane,
        row,
        column,
      };
      let laid = shape::layout(room, grid, spot)?;
      let plate = plate(&laid, square.rounding)?;

      let (holding, carried) = screen.on(spot)?;
      let holding_2 = match holding {
        Some(name) => {
          let Ok(back) = match carried {
            Carried::Yes => edged(plate, wears.carried, wears.held),
            Carried::No => Ok(Panel {
              fill: wears.plate,
              ..plate
            }),
          };
          shapes.push(Shape::Panel(back));
          let at = screen.applications.get(&name).map(|(_, at)| at.as_str());
          let picture = match (at, side) {
            (Some(at_2), 1..) => icon(at_2, &laid.icon, &mut wanted)?,
            (None, _) | (_, 0) => None,
          };
          let caption = app_label(screen, &name, &laid, label_inset, &font, wears.text)?;

          shapes.extend(picture);
          shapes.extend(caption);
          Holding::Application
        }
        None => Holding::Empty,
      };

      touching.push(Tile {
        spot,
        plate,
        holding: holding_2,
        carried,
      });
    }
  }

  let dots = dots(screen, room, panes, wears)?;

  shapes.extend(dots);

  let waiting = match wanted.len() {
    0 => Waiting::Ready,
    1.. => {
      let Ok(()) = console_panel_user_interface::pictures::make_at(&wanted, Side(side));

      Waiting::ForAPicture
    }
  };

  Ok(Drawing {
    shapes,
    touching,
    waiting,
  })
}

fn app_label(
  screen: &mut Screen,
  name: &str,
  laid: &Layout,
  inset: u32,
  font: &Font,
  ink: Oklch,
) -> Result<Option<Shape>, Never> {
  match font.height {
    0 => return Ok(None),
    1.. => {}
  }

  let label_width = laid.plate.size.width.saturating_sub(inset);
  let one_line = match name.split_once(['\r', '\n']) {
    Some((first, _)) => first,
    None => name,
  };
  let words = label(screen, one_line, label_width, font)?;
  let Ok(inside) = middle(Centred {
    room: laid.plate.size.width,
    thing: words.width,
  });
  let across = laid.plate.at.x.saturating_add(inside);

  Ok(Some(Shape::Text(Text {
    at: Point {
      x: across,
      y: laid.named.y,
    },
    width: WIDE_ENOUGH,
    said: words.said,
    weight: Weight::Plain,
    font: font.clone(),
    ink,
  })))
}

fn dots(
  screen: &Screen,
  room: (i32, i32),
  panes: u32,
  wears: &Wears,
) -> Result<Vec<Shape>, Never> {
  let Ok(at) = shape::dotted(room);
  let Ok(width) = up(room.0);
  let Ok(available) = up(room.1.saturating_sub(at.y));
  let diameter = 8_u32.min(available).min(width);
  let gap = diameter;
  let step = diameter.saturating_add(gap);

  let visible = match (panes, diameter) {
    (0..=1, _) | (_, 0) => return Ok(Vec::new()),
    (2.., 1..) => panes.min(width.saturating_add(gap).saturating_div(step)),
  };
  let here = screen.here.pane;
  let first = here
    .saturating_sub(visible.saturating_div(2))
    .min(panes.saturating_sub(visible));
  let Ok(half) = out(
    visible
      .saturating_mul(step)
      .saturating_sub(gap)
      .saturating_div(2),
  );
  let Ok(centred) = out(available.saturating_sub(diameter).saturating_div(2));
  let Ok(step_2) = out(step);
  let mut x = at.x.saturating_sub(half);
  let mut drawn = Vec::new();

  for pane in first..first.saturating_add(visible) {
    let fill = match pane.cmp(&here) {
      Ordering::Equal => wears.here,
      Ordering::Less | Ordering::Greater => wears.dot,
    };

    drawn.push(Shape::Panel(Panel {
      at: Point {
        x,
        y: at.y.saturating_add(centred),
      },
      size: Size {
        width: diameter,
        height: diameter,
      },
      round: Round(diameter),
      fill,
      edge: Edge::None,
    }));
    x = x.saturating_add(step_2);
  }

  Ok(drawn)
}

fn dressing() -> Result<Wears, WearingError> {
  let spent = LocalPalette::run(palette::spent())?;
  let wears = wears(&spent)?;

  Ok(wears)
}

fn wears(spent: &BTreeMap<String, String>) -> Result<Wears, PaletteError> {
  let ground = hex(spent, "ground")?;

  let plate = washed(spent, "night", Ground(ground), Opacity(0.34))?;
  let bare = washed(spent, "panel", Ground(ground), Opacity(0.55))?;
  let edge = palette::find_color(spent, "mint")?;
  let carried = washed(spent, "pink", Ground(ground), Opacity(0.22))?;
  let held = palette::find_color(spent, "pink")?;
  let text = palette::find_color(spent, "text")?;
  let dot = washed(spent, "text", Ground(ground), Opacity(0.3))?;
  let here = palette::find_color(spent, "pink")?;

  Ok(Wears {
    plate,
    bare,
    edge,
    carried,
    held,
    text,
    dot,
    here,
  })
}

fn hex<'a>(
  spent: &'a BTreeMap<String, String>,
  what: &'static str,
) -> Result<&'a str, PaletteError> {
  match spent.get(what) {
    Some(said) => Ok(said),
    None => Err(PaletteError::Absent(what)),
  }
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "alpha blending uses a dimensionless opacity between zero and one"
  )
)]
struct Opacity(f64);

fn washed(
  spent: &BTreeMap<String, String>,
  what: &'static str,
  ground: Ground<'_>,
  Opacity(share): Opacity,
) -> Result<Oklch, PaletteError> {
  let ink = hex(spent, what)?;
  let Ok(mixed) = over(Ansi(ink), ground, share);
  let channels = Rgba::of(&mixed).map_err(|_| PaletteError::Invalid {
    color: what,
    value: mixed.clone(),
  })?;
  let Ok(washed) = Oklch::of(channels);

  Ok(washed)
}

fn bind_socket() -> Result<Option<UnixDatagram>, Never> {
  let at = match console_onscreen::homeward() {
    Ok(at) => at,
    Err(fault) => {
      eprintln!("console-home: nothing can be said to me: {fault}");

      return Ok(None);
    }
  };

  Ok(match open_home_socket(&at) {
    Ok(socket) => Some(socket),
    Err(fault) => {
      eprintln!("console-home: {}: {fault}", at.display());

      None
    }
  })
}

fn open_home_socket(at: &Path) -> Result<UnixDatagram, std::io::Error> {
  match at.parent() {
    Some(above) => LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
      above,
    ))?,
    None => {}
  }

  let cleared = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::remove_file(at),
  )
  .or_else(
    |fault| match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(()),
      Ordering::Less | Ordering::Greater => Err(fault),
    },
  );
  cleared?;

  let socket = LocalDatagrams::run(unix_datagram::bind(at))?;
  run_shared(unix_datagram::nonblocking(), &socket)?;

  Ok(socket)
}

fn listened(socket: &UnixDatagram) -> Result<Option<PadInput>, Never> {
  let mut said = SAID_AT_ONCE;

  let heard = match run_shared(unix_datagram::receive(&mut said), socket) {
    Ok(got) => said.get(..got),
    Err(fault) => {
      let kind = fault.kind();

      match (
        kind.cmp(&std::io::ErrorKind::WouldBlock),
        kind.cmp(&std::io::ErrorKind::Interrupted),
      ) {
        (Ordering::Equal, _) | (_, Ordering::Equal) => {}
        (Ordering::Less | Ordering::Greater, Ordering::Less | Ordering::Greater) => {
          eprintln!("console-home: nothing more can be said to me: {fault}");
        }
      }

      return Ok(None);
    }
  };

  match heard {
    Some(bytes) => match std::str::from_utf8(bytes) {
      Ok(word) => PadInput::read(word),
      Err(fault) => {
        eprintln!(
          "console-home: something said {} bytes that are not words: {fault}",
          bytes.len()
        );

        Ok(None)
      }
    },
    None => {
      eprintln!("console-home: invalid datagram length");

      Ok(None)
    }
  }
}

struct CompositorChanges {
  reading: OwnedFd,
  _subscription: console_events::subscription::Subscriptions,
}

fn stirring() -> Result<Option<CompositorChanges>, Never> {
  use console_events::subscription::Delivery;
  let flags = rustix::pipe::PipeFlags::CLOEXEC | rustix::pipe::PipeFlags::NONBLOCK;
  let (hear, tell) = match rustix::pipe::pipe_with(flags) {
    Ok(ends) => ends,
    Err(fault) => {
      eprintln!("console-home: nothing to hear the compositor on: {fault}");

      return Ok(None);
    }
  };

  let Ok(subscription) =
    console_events::again::about_with(&EventGroup::Compositor, worth_asking_after, move || {
      match rustix::io::write(&tell, &[1]) {
        Ok(_) | Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => Delivery::Sent,
        Err(rustix::io::Errno::PIPE) => Delivery::Closed,
        Err(fault) => {
          eprintln!("console-home: waking for a compositor event: {fault}");
          Delivery::Closed
        }
      }
    });

  Ok(Some(CompositorChanges {
    reading: hear,
    _subscription: subscription,
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stirring {
  Active,
  Gone,
}

fn stirred(hear: &OwnedFd) -> Result<Stirring, Never> {
  let mut said = A_MOUTHFUL;

  Ok(match rustix::io::read(hear, &mut said) {
    Ok(0) => Stirring::Gone,
    Ok(_) | Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => Stirring::Active,
    Err(fault) => {
      eprintln!("console-home: reading compositor wakeups: {fault}");

      Stirring::Gone
    }
  })
}

enum Discovery {
  Quick,
  Complete,
}

const SEARCHES: [Discovery; 2] = [Discovery::Quick, Discovery::Complete];

struct AppSearch {
  wake: OwnedFd,
  found: Receiver<found::Found>,
  worker: console_concurrency::Worker,
}

impl AppSearch {
  fn finished(self) -> Result<(), Never> {
    match console_concurrency::Workers::join(&console_concurrency::HostWorkers, self.worker) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-home: the application search stopped: {fault:?}")
      }
    }

    Ok(())
  }
}

#[must_use]
fn searching<Dependency: console_concurrency::Workers<StartError = io::Error>>()
-> impl console_concurrency::Effect<AppSearch, io::Error, Dependency> {
  |workers: &mut Dependency| {
    use console_operating_system_linux::latch::{self, Latch, LocalWakeups};

    let Latch { waiting, saying } = LocalWakeups::run(latch::pipe())?;
    let (publish, found) = mpsc::sync_channel(SEARCHES.len());
    let worker = workers.start("home screen application search".to_owned(), move || {
      let Ok(()) = discover(publish, saying);
    })?;

    Ok(AppSearch {
      wake: waiting,
      found,
      worker,
    })
  }
}

fn discover(publish: mpsc::SyncSender<found::Found>, tell: std::fs::File) -> Result<(), Never> {
  for look in SEARCHES {
    let Ok(discovered) = match look {
      Discovery::Quick => LocalDiscovery::run(found::quickly()),
      Discovery::Complete => LocalDiscovery::run(found::machine()),
    };

    match publish.try_send(discovered) {
      Ok(()) => {}
      Err(TrySendError::Disconnected(_)) => return Ok(()),
      Err(TrySendError::Full(_)) => {
        eprintln!("console-home: no room for an application search result");

        return Ok(());
      }
    }

    match rustix::io::write(&tell, &[1]) {
      Ok(_) => {}
      Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => continue,
      Err(rustix::io::Errno::PIPE) => return Ok(()),
      Err(fault) => {
        eprintln!("console-home: waking for an application search result: {fault}");

        return Ok(());
      }
    }
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
  Going,
  Finished,
  Failed,
}

fn apply_search_outcome(searching: &mut Option<AppSearch>, outcome: Search) -> Result<(), Never> {
  match outcome {
    Search::Finished => match searching.take() {
      Some(search_2) => {
        let Ok(()) = search_2.finished();
      }
      None => {}
    },
    Search::Failed => *searching = None,
    Search::Going => {}
  }

  Ok(())
}

fn read_search(hear: &OwnedFd) -> Result<Search, Never> {
  let mut said = [0u8; SEARCHES.len()];

  Ok(match rustix::io::read(hear, &mut said) {
    Ok(0) => Search::Finished,
    Ok(_) | Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => Search::Going,
    Err(fault) => {
      eprintln!("console-home: reading application search wakeups: {fault}");

      Search::Failed
    }
  })
}

fn found_more(screen: &mut Screen, searching: &AppSearch) -> Result<Search, Never> {
  let Ok(search) = read_search(&searching.wake);

  for _ in SEARCHES {
    let found = match searching.found.try_recv() {
      Ok(result) => result,
      Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
    };
    let applications = applications_with_icons(found)?;

    screen.applications = applications;
    screen.content_revision = screen.content_revision.wrapping_add(1);

    screen.reread()?;
  }

  Ok(search)
}

fn ready(watching: &[BorrowedFd<'_>]) -> Result<Vec<u32>, Never> {
  let mut watch: Vec<PollFd<'_>> = watching
    .iter()
    .map(|fd| PollFd::from_borrowed_fd(*fd, PollFlags::IN))
    .collect();
  let now = Timespec {
    tv_sec: 0,
    tv_nsec: 0,
  };

  match poll(&mut watch, Some(&now)) {
    Ok(_) => {}
    Err(_nothing_to_watch) => return Ok(Vec::new()),
  }

  Ok(
    watch
      .iter()
      .enumerate()
      .filter(|(_, fd)| fd.revents().intersects(PollFlags::IN | PollFlags::HUP))
      .map(|(which, _)| {
        let Ok(which_2) = fitted(which);

        which_2
      })
      .collect(),
  )
}

fn least(soonest: Option<Duration>, asked: Duration) -> Result<Option<Duration>, Never> {
  Ok(match soonest {
    Some(soonest_2) => Some(soonest_2.min(asked)),
    None => Some(asked),
  })
}

fn until(
  screen: &Screen,
  retry: Option<Instant>,
  now: Instant,
) -> Result<Option<Duration>, Never> {
  let mut soonest: Option<Duration> = None;

  match screen.finger.as_ref() {
    Some(finger) => match finger.held {
      LongPress::NotYet => {
        let held = now.saturating_duration_since(finger.since);
        let left = console_home_screen::HELD.saturating_sub(held);

        let Ok(sooner) = least(soonest, left.max(A_MOMENT));

        soonest = sooner;
      }
      LongPress::LongEnough => {}
    },
    None => {}
  }

  match retry {
    Some(retry_2) => least(soonest, retry_2.saturating_duration_since(now)),
    None => Ok(soonest),
  }
}

fn under(touching: &[Tile], at: Point<i32>) -> Result<Option<&Tile>, Never> {
  for tile in touching {
    let covers = tile.plate.covers(at)?;

    match covers {
      console_core_shapes::Covers::Yes => return Ok(Some(tile)),
      console_core_shapes::Covers::No => {}
    }
  }

  Ok(None)
}

fn hit(touching: &[Tile], at: (f64, f64)) -> Result<Option<Spot>, Never> {
  let Ok(across) = toward_zero_i32(at.0.floor());
  let Ok(down) = toward_zero_i32(at.1.floor());
  let Ok(tile) = under(touching, Point { x: across, y: down });

  Ok(tile.map(|tile_2| tile_2.spot))
}

fn wandered(screen: &mut Screen, touching: &[Tile], at: (f64, f64)) -> Result<(), Never> {
  match screen.finger.as_mut() {
    Some(finger) => finger.at = at,
    None => {}
  }

  let Ok(pointed) = hit(touching, at);

  match pointed {
    Some(spot) => screen.pointed(
      Spot {
        pane: screen.here.pane,
        ..spot
      },
      at,
    ),
    None => screen.nothing_pointed(),
  }
}

fn lifted(screen: &mut Screen) -> Result<(), Never> {
  let finger = match screen.finger.take() {
    Some(finger) => finger,
    None => return Ok(()),
  };

  let Ok(flick) = flicked(finger.from, finger.at);

  match flick {
    Flick::Upward => {
      screen.hands_over()?;

      return console_panel_user_interface::running::pressed(
        console_panel_user_interface::running::left_running(&["launcher".to_string()]),
      );
    }
    Flick::Across(along) => {
      let panes = screen.panes()?;

      let paned = paned(screen.here, along, panes)?;

      screen.here = paned;

      return Ok(());
    }
    Flick::Nowhere => {}
  }

  match finger.held {
    LongPress::LongEnough => return Ok(()),
    LongPress::NotYet => {}
  }

  let touched = classify_touch(finger.from, finger.at)?;

  match (touched, finger.on) {
    (Touch::Pressed, Some(spot)) => screen.press(Activation::At(spot)),
    (Touch::Pressed, None) | (Touch::Travelled, _) => Ok(()),
  }
}

fn check_long_press(screen: &mut Screen, now: Instant) -> Result<(), Never> {
  let ripe = match screen.finger.as_mut() {
    Some(finger) => {
      let since = now.saturating_duration_since(finger.since);
      let Ok(held) = long_press(since, finger.from, finger.at);

      match (held, finger.held) {
        (LongPress::LongEnough, LongPress::NotYet) => {
          finger.held = LongPress::LongEnough;

          finger.on
        }
        (LongPress::LongEnough, LongPress::LongEnough) | (LongPress::NotYet, _) => None,
      }
    }
    None => None,
  };

  match ripe {
    Some(spot) => {
      screen.here = spot;

      screen.lift()
    }
    None => Ok(()),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watching {
  Signal,
  Subscriber,
  Searching,
  Stirred,
}

fn worth_asking_after(line: &str) -> Result<Worth, Never> {
  let stirred = console_compositor::events::read(line)?;

  Ok(match stirred {
    CompositorEvent::WindowOpened(_)
    | CompositorEvent::WindowClosed(_)
    | CompositorEvent::WindowMoved
    | CompositorEvent::WindowFilled
    | CompositorEvent::LayerOpened
    | CompositorEvent::LayerClosed
    | CompositorEvent::WorkspaceChanged
    | CompositorEvent::ScreenFocused => Worth::Querying,
    CompositorEvent::WindowRenamed(_)
    | CompositorEvent::WindowFloated
    | CompositorEvent::WindowPinned
    | CompositorEvent::WindowFocused
    | CompositorEvent::ConfigurationReloaded
    | CompositorEvent::Ignored => Worth::Ignoring,
  })
}

fn standing() -> Result<console_screen::Shape, Never> {
  let observed = console_screen::LocalCompositor::run(console_home_screen::standing());

  Ok(match observed {
    Ok(standing) => standing,
    Err(fault) => {
      eprintln!("console-home: which way up the screen stands: {fault}");

      console_screen::Shape::Wider
    }
  })
}

fn asked_shape() -> Result<shape::Shape, Never> {
  let Ok(standing) = standing();
  let hers = LocalPlaces::run(console_core_places::home())?;

  let home = match hers {
    Some(home) => home,
    None => return shape::Shape::usual(standing),
  };

  match LocalFiles::run(console_home_screen::grid(&home, standing)) {
    Ok(grid) => Ok(grid),
    Err(fault) => {
      eprintln!("console-home: {fault}");

      shape::Shape::usual(standing)
    }
  }
}

fn see_desktop() -> Result<(Holds, Over), Never> {
  let (workspace, layers) =
    match console_compositor::LocalCompositor::run(console_compositor::ask_together(
      console_compositor::ActiveWorkspace,
      console_compositor::Layers,
    )) {
      Ok(observed) => observed,
      Err(_the_compositor_said_nothing) => return Ok((Holds::AWindow, Over::Covered)),
    };

  let holds = match workspace {
    Some(front) => match front.windows {
      Some(0) => Holds::NoWindows,
      Some(_held) => Holds::AWindow,
      None => Holds::AWindow,
    },
    None => Holds::AWindow,
  };
  let Ok(over) = over_the_desktop(&layers);

  Ok((holds, over))
}

fn applications_with_icons(found: found::Found) -> Result<Named, Never> {
  Ok(
    found
      .applications
      .into_iter()
      .map(|(name, application)| {
        let picture = match found.icon.get(&name) {
          Some(picture) => picture.clone(),
          None => String::new(),
        };

        (name, (application, picture))
      })
      .collect(),
  )
}

fn main() {
  let Ok(stopping) = console_panel_user_interface::asked::signal_pipe();

  let wears = match dressing() {
    Ok(wears) => wears,
    Err(why) => {
      eprintln!("console-home: no palette: {why}");

      return;
    }
  };

  let mut surface = match Surface::run(Surface::connect()) {
    Ok(surface) => surface,
    Err(fault) => {
      eprintln!("console-home: no surface: {fault}");

      return;
    }
  };

  let Ok(grid) = asked_shape();
  let Ok(mut screen) = Screen::new(grid);
  let Ok(remembered) = LocalDiscovery::run(found::load_cached());
  let Ok(applications) = applications_with_icons(remembered);

  screen.applications = applications;

  let Ok(stirring) = stirring();
  let mut drew = None;
  let Ok(()) = screen.reread();
  let Ok(()) = screen.settle(&mut surface, &mut drew);
  let Ok(listening) = bind_socket();
  let searching = match console_concurrency::HostWorkers::run(searching()) {
    Ok(started) => Some(started),
    Err(fault) => {
      console_core_logging::warn!("console-home: starting the application search: {fault}");
      None
    }
  };

  match console_onscreen::set_awake(WakeState::No) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-home: no one was told it is asleep: {fault}"),
  }

  match console_onscreen::set_hand(Hand::Empty) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-home: no one was told its hand is empty: {fault}"),
  }

  let turning = Turning {
    surface,
    screen,
    searching,
    stirring,
    drew,
    room: (0, 0),
  };
  let around = Around {
    wears: &wears,
    stopping: &stopping,
    listening: &listening,
  };

  match console_core_iteration::iterate(turning, |turning_2| turned(turning_2, around)) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-home: surface loop ended: {fault}"),
  }
}

struct Turning {
  surface: Surface,
  screen: Screen,
  searching: Option<AppSearch>,
  stirring: Option<CompositorChanges>,
  drew: Option<Presented>,
  room: (i32, i32),
}

#[derive(Clone, Copy)]
struct Around<'a> {
  wears: &'a Wears,
  stopping: &'a Option<OwnedFd>,
  listening: &'a Option<UnixDatagram>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scene {
  size: Size<u32>,
  scale: Scale,
  grid: shape::Shape,
  pane: u32,
  carried_to: Option<Spot>,
  content_revision: u64,
}

impl Scene {
  fn current(screen: &Screen, size: Size<u32>, scale: Scale) -> Result<Self, Never> {
    Ok(Self {
      size,
      scale,
      grid: screen.grid,
      pane: screen.here.pane,
      carried_to: screen.carrying.as_ref().map(|_| screen.here),
      content_revision: screen.content_revision,
    })
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refresh {
  Grid,
  Highlight,
}

impl From<bool> for Refresh {
  fn from(grid_needs_redraw: bool) -> Self {
    match grid_needs_redraw {
      true => Self::Grid,
      false => Self::Highlight,
    }
  }
}

struct Presented {
  scene: Scene,
  drawing: Drawing,
  focus: Option<Spot>,
  layer: LayerSupport,
  retry: Option<Instant>,
}

fn present(
  surface: &mut Surface,
  drew: &mut Option<Presented>,
  screen: &mut Screen,
  wears: &Wears,
  size: Size<u32>,
  room: (i32, i32),
  now: Instant,
) -> Result<(), SurfaceError> {
  let Ok(scale) = surface.scale();
  let Ok(scene) = Scene::current(screen, size, scale);
  let resized = Change::from(
    drew
      .as_ref()
      .is_none_or(|old| old.scene.size != size || old.scene.grid != screen.grid),
  );
  let refresh = match drew.as_ref() {
    Some(old) => Refresh::from(old.scene != scene || old.retry.is_some_and(|retry| now >= retry)),
    None => Refresh::Grid,
  };

  let mut frame = match (drew.take(), refresh) {
    (Some(old), Refresh::Highlight) => old,
    (None, _) | (_, Refresh::Grid) => {
      match resized {
        Change::Changed => screen.labels.clear(),
        Change::Unchanged => {}
      }

      let Ok(drawing) = drawing(screen, wears, room);
      let Ok(scene_2) = Scene::current(screen, size, scale);
      let Ok(layer) = surface.layer_support();
      let retry = match drawing.waiting {
        Waiting::ForAPicture => now.checked_add(SOON),
        Waiting::Ready => None,
      };
      Presented {
        scene: scene_2,
        drawing,
        focus: None,
        layer,
        retry,
      }
    }
  };

  let Ok(pointer) = surface.pointer_pixel();
  let pointed = pointer.and_then(|at| {
    let Ok(hit) = under(&frame.drawing.touching, at);
    hit
  });
  let clickable =
    pointed.filter(|tile| tile.holding == Holding::Application || screen.carrying.is_some());
  let cursor = clickable.map_or(PointerCursor::Default, |_| PointerCursor::Hand);
  let Ok(()) = surface.set_pointer_cursor(cursor);

  let Ok(position) = surface.pointer_position();

  match (resized, screen.carrying.as_ref(), position) {
    (Change::Changed, None, Some(at)) => match pointed {
      Some(tile) => {
        let Ok(()) = screen.pointed(tile.spot, (at.x, at.y));
      }
      None => {
        let Ok(()) = screen.nothing_pointed();
      }
    },
    (Change::Unchanged, _, _) | (Change::Changed, Some(_), _) | (Change::Changed, None, None) => {
    }
  }

  let Ok(shows) = screen.shows();
  let focus = match shows {
    Shows::AHighlight => frame.drawing.touching.iter().find(|tile| {
      tile.spot == screen.here
        && tile.carried == Carried::No
        && tile.plate.size.width >= 4
        && tile.plate.size.height >= 4
    }),
    Shows::Unhighlighted => None,
  };
  let focused = focus.map(|tile| tile.spot);

  match Change::from(refresh == Refresh::Grid || frame.focus != focused) {
    Change::Changed => {
      let Ok(highlight) = focus.map(|tile| highlight(tile, wears)).transpose();
      frame.show(surface, highlight.as_ref(), refresh)?;
      frame.focus = focused;
    }
    Change::Unchanged => {}
  }

  *drew = Some(frame);

  Ok(())
}

struct Highlight {
  part: Part,
  shapes: Vec<Shape>,
}

fn highlight(tile: &Tile, wears: &Wears) -> Result<Highlight, Never> {
  let plate = tile.plate;
  let part = Part {
    at: plate.at,
    size: plate.size,
  };
  let shapes = match tile.holding {
    Holding::Empty => {
      let Ok(bare) = edged(plate, wears.bare, wears.edge);
      vec![Shape::Panel(bare)]
    }
    Holding::Application => {
      let inset = plate.round.0.saturating_div(3);
      let Ok(step) = out(inset);
      let inside = Panel {
        at: Point {
          x: plate.at.x.saturating_add(step),
          y: plate.at.y.saturating_add(step),
        },
        size: Size {
          width: plate.size.width.saturating_sub(inset.saturating_mul(2)),
          height: plate.size.height.saturating_sub(inset.saturating_mul(2)),
        },
        ..plate
      };
      let Ok(outline) = inside.focus_outline(wears.edge);
      outline.into_iter().map(Shape::Line).collect()
    }
  };

  Ok(Highlight { part, shapes })
}

impl Presented {
  fn show(
    &mut self,
    surface: &mut Surface,
    highlight: Option<&Highlight>,
    refresh: Refresh,
  ) -> Result<(), SurfaceError> {
    match (self.layer, refresh) {
      (LayerSupport::Available, Refresh::Grid) => {
        let Ok(()) = surface.perform(Surface::clear_layer());
        let Ok(paint) = painter(self.scene.size, &self.drawing.shapes, NAMESPACE);
        surface.perform(Surface::redraw(paint))?;
      }
      (LayerSupport::Available, Refresh::Highlight) | (LayerSupport::Unavailable, _) => {}
    }

    match (self.layer, highlight) {
      (LayerSupport::Available, Some(highlight_2)) => {
        let visible = surface.perform(Surface::draw_layer(
          highlight_2.part,
          |pixels, device, _scale| {
            let frame = Frame {
              device,
              points: highlight_2.part.size,
            };

            match console_draw_painting::onto_region(
              pixels,
              frame,
              &highlight_2.shapes,
              highlight_2.part.at,
            ) {
              Ok(()) => {}
              Err(fault) => console_core_logging::warn!("console-home: {fault}"),
            }

            Ok(())
          },
        ))?;

        match visible {
          Visible::Yes => return Ok(()),
          Visible::NotYet => {
            let Ok(()) = surface.perform(Surface::clear_layer());
            self.layer = LayerSupport::Unavailable;
          }
        }
      }
      (LayerSupport::Available, None) => {
        let Ok(()) = surface.perform(Surface::clear_layer());

        return Ok(());
      }
      (LayerSupport::Unavailable, _) => {}
    }

    let mut shapes = self.drawing.shapes.clone();

    match highlight {
      Some(highlight_3) => shapes.extend_from_slice(&highlight_3.shapes),
      None => {}
    }

    let Ok(paint) = painter(self.scene.size, &shapes, NAMESPACE);

    surface.perform(Surface::redraw(paint))
  }
}

fn turned(turning: Turning, around: Around<'_>) -> Result<Step<Turning, ()>, Never> {
  let Around {
    wears,
    stopping,
    listening,
  } = around;
  let Turning {
    mut surface,
    mut screen,
    mut searching,
    mut stirring,
    mut drew,
    mut room,
  } = turning;

  let now = Instant::now();

  let Ok(()) = check_long_press(&mut screen, now);
  let Ok(events) = surface.pointer_events();
  let touching: &[Tile] = match drew.as_ref() {
    Some(frame) => &frame.drawing.touching,
    None => &[],
  };

  for event in events {
    match event {
      PointerEvent::Moved { at } => {
        let Ok(()) = wandered(&mut screen, touching, at);
      }
      PointerEvent::Down { at } => {
        let Ok(on) = hit(touching, at);
        let on_2 = on.map(|spot| Spot {
          pane: screen.here.pane,
          ..spot
        });

        screen.finger = Some(TouchState {
          from: at,
          at,
          since: now,
          on: on_2,
          held: LongPress::NotYet,
        });
      }
      PointerEvent::Up => {
        let Ok(()) = lifted(&mut screen);
      }
      PointerEvent::Left => {
        screen.finger = None;

        let Ok(()) = screen.nothing_pointed();
      }
      PointerEvent::Scrolled { by: _ } | PointerEvent::Pinched { by: _ } => {}
    }
  }

  let Ok(logical) = surface.logical();

  match logical {
    Some(logical_2) => {
      let Ok(across) = out(logical_2.width);
      let Ok(down) = out(logical_2.height);

      match room.cmp(&(across, down)) {
        Ordering::Equal => {}
        Ordering::Less | Ordering::Greater => {
          let Ok(()) = screen.reshaped();
        }
      }

      room = (across, down);

      match present(
        &mut surface,
        &mut drew,
        &mut screen,
        wears,
        logical_2,
        room,
        now,
      ) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("console-home: {fault}"),
      }
    }
    None => drew = None,
  }

  let retry = drew.as_ref().and_then(|frame| frame.retry);
  let Ok(until) = until(&screen, retry, Instant::now());

  let woke = {
    let mut watching: Vec<(Watching, BorrowedFd<'_>)> = Vec::new();

    match stopping.as_ref() {
      Some(fd) => watching.push((Watching::Signal, fd.as_fd())),
      None => {}
    }

    match listening.as_ref() {
      Some(socket) => watching.push((Watching::Subscriber, socket.as_fd())),
      None => {}
    }

    match searching.as_ref() {
      Some(search) => watching.push((Watching::Searching, search.wake.as_fd())),
      None => {}
    }

    match stirring.as_ref() {
      Some(fd) => watching.push((Watching::Stirred, fd.reading.as_fd())),
      None => {}
    }

    let also: Vec<BorrowedFd<'_>> = watching.iter().map(|(_, fd)| *fd).collect();

    match surface.perform(Surface::wait(&also, until)) {
      Ok(()) => {}
      Err(fault) => {
        eprintln!("console-home: {fault}");

        return Ok(Step::Halt(()));
      }
    }

    let Ok(ready) = ready(&also);

    ready
      .iter()
      .filter_map(|which| {
        let Ok(at) = index(*which);

        watching.get(at).map(|(what, _)| *what)
      })
      .collect::<Vec<Watching>>()
  };

  let Ok(closed) = surface.closed();

  match closed {
    Closed::Yes => return Ok(Step::Halt(())),
    Closed::No => {}
  }

  for what in woke {
    match what {
      Watching::Signal => return Ok(Step::Halt(())),
      Watching::Subscriber => {
        let said = match listening.as_ref() {
          Some(socket) => {
            let Ok(said) = listened(socket);

            said
          }
          None => None,
        };

        match said {
          Some(said_2) => {
            let Ok(()) = screen.handle_input(said_2);
          }
          None => {}
        }
      }
      Watching::Searching => {
        let search = match searching.as_ref() {
          Some(job) => {
            let Ok(search) = found_more(&mut screen, job);

            search
          }
          None => Search::Finished,
        };

        let Ok(()) = apply_search_outcome(&mut searching, search);
      }
      Watching::Stirred => {
        let Ok(state) = match stirring.as_ref() {
          Some(hear) => stirred(&hear.reading),
          None => Ok(Stirring::Gone),
        };

        match state {
          Stirring::Active => {}
          Stirring::Gone => stirring = None,
        }

        let Ok(()) = screen.settle(&mut surface, &mut drew);
        let Ok(()) = screen.reread();
      }
    }
  }

  Ok(Step::Again(Turning {
    surface,
    screen,
    searching,
    stirring,
    drew,
    room,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_home_screen_uses_the_room_left_by_reserved_surfaces() {
    let Ok(wanted) = covering();

    assert_eq!(wanted.margin, Margin::default());
    assert_eq!(wanted.room, Room::Around);
    assert_eq!(wanted.anchor, Anchor::Whole);
  }

  #[test]
  fn the_first_pointer_event_highlights_a_tile_and_the_gap_clears_it() {
    let grid = shape::Shape::USUAL;
    let Ok(mut screen) = Screen::new(grid);
    let room = (800, 450);
    let spot = Spot {
      column: 1,
      ..Spot::FIRST
    };
    let Ok(laid) = shape::layout(room, grid, spot);
    let Ok(plate) = plate(&laid, 8);
    let touching = [Tile {
      spot,
      plate,
      holding: Holding::Application,
      carried: Carried::No,
    }];
    let inside = (f64::from(plate.at.x), f64::from(plate.at.y));
    let Ok(()) = wandered(&mut screen, &touching, inside);

    assert_eq!(screen.here, spot);
    assert_eq!(screen.shows(), Ok(Shows::AHighlight));
    assert_eq!(screen.woken, WakeState::No);

    let gap = (inside.0 - 1.0, inside.1);
    let Ok(()) = wandered(&mut screen, &touching, gap);

    assert_eq!(screen.shows(), Ok(Shows::Unhighlighted));

    let Ok(()) = wandered(&mut screen, &touching, inside);

    assert_eq!(screen.shows(), Ok(Shows::AHighlight));
  }

  #[test]
  fn the_compositor_relay_stops_being_watched_when_its_writer_closes()
  -> Result<(), rustix::io::Errno> {
    let flags = rustix::pipe::PipeFlags::CLOEXEC | rustix::pipe::PipeFlags::NONBLOCK;
    let (hear, tell) = rustix::pipe::pipe_with(flags)?;

    assert_eq!(stirred(&hear), Ok(Stirring::Active));

    rustix::io::write(&tell, &[1])?;
    drop(tell);

    assert_eq!(stirred(&hear), Ok(Stirring::Active));
    assert_eq!(stirred(&hear), Ok(Stirring::Gone));

    Ok(())
  }

  #[test]
  fn a_search_that_has_told_everything_it_found_is_finished_and_not_ready_forever()
  -> Result<(), rustix::io::Errno> {
    let flags = rustix::pipe::PipeFlags::CLOEXEC | rustix::pipe::PipeFlags::NONBLOCK;
    let (hear, tell) = rustix::pipe::pipe_with(flags)?;

    assert_eq!(read_search(&hear), Ok(Search::Going));

    rustix::io::write(&tell, &[1])?;

    assert_eq!(
      read_search(&hear),
      Ok(Search::Going),
      "something was found and more may follow"
    );

    drop(tell);

    assert_eq!(
      read_search(&hear),
      Ok(Search::Finished),
      "the search is over, and a pipe nobody writes to is ready on every poll: watched, it spins a core"
    );

    Ok(())
  }
}
