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
//! `console_application_home_screen::shape`, what a press means was already `moved` and
//! `touched`, and what colour a thing is was already the palette -- so the
//! toolkit's whole contribution was a second copy of the answers, in widgets,
//! and a dependency this desktop carries on every machine for one program.
//!
//! What is here instead is a layer surface of our own, a list of shapes, and a
//! loop that waits on everything at once. `console_application_home_screen::shape::laid`
//! says where a square goes, this puts a plate, a picture and a name there,
//! and `console_panel_user_interface::ui::painting` is the only thing in the tree that has heard of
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
//! `console_device_visibility::SYSTEM_SURFACES` names it, so the shoulders still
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
//! `console_input_home_screen::homeward`, and this holds nothing.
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
//! The pointer recognizer tracks how far a finger wanders from its starting
//! square. A short press within that radius taps the square. For a release
//! outside the radius, `flicked` uses displacement to find the direction.
//!
//! ## A bare square is not tapped into the picker
//!
//! Most of the home screen is empty most of the time. A thumb can start a
//! swipe on a bare square, and a tap on that square leaves the picker closed.
//! The same square answers the d-pad, where the highlight had to be walked
//! there before A was pressed.
//!
//! So who is asking decides it. `console_application_home_screen::on_a_bare_square` is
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
//! `console_input_home_screen::carrying` is written wherever that changes, and the
//! machine can be asked whether someone is holding an application instead of
//! being photographed to find out.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_schema::{Equivalence, Identity, Schema};
use console_core_time::ElapsedTime;
use console_core_time::{Duration, MonotonicClock};
use console_operating_system::{Effect, descriptor_wait, latch, run_shared, unix_datagram};
use console_operating_system_waiting::clock::Instant;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError, TrySendError};

use console_application_home_screen::shape::{self, Layout};
use console_application_home_screen::{
  Bare, Flick, HomeScreen, Moved, On, Reached, Spot, Way, flicked, moved, nudged,
  on_a_bare_square, paned,
};
use console_compositor::events::CompositorEvent;
use console_core_color::palette::{self, PaletteError, WearingError};
use console_core_color::{Ansi, Ground, Oklch, Rgba, over};
use console_core_geometry::{Point, Size};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_pointer::{Gesture, LogicalPixelRadius, PressRecognizer, PressThresholds};
use console_device_applications::entry::Application;
use console_device_applications::found::{self, DiscoveryServices};
use console_device_events_client::again::Worth;
use console_device_visibility::{Over, over_the_desktop};
use console_input_home_screen::{Hand, PadInput, WakeState, homeward};
use console_operating_system_atomic_writes::{Stored, filesystem};
use console_operating_system_descriptors::{Conditions, WatchSource};
use console_operating_system_workers::Workers;
use console_panel_user_interface::pictures::Side;
use console_panel_user_interface::ui::painting::{Frame, Run, painter};
use console_panel_user_interface::ui::shapes::{
  Edge, Font, Panel, Picture, Round, Shape, Text, Weight,
};
use console_panel_user_interface::ui::surface::{
  Activation, Anchor, Closed, Keyboard, LayerSupport, Margin, Part, PointerCursor, PointerEvent,
  Room, Scale, Surface, SurfaceError, Under, Visible, Wanted,
};
use console_program_contract::EventGroup;

#[path = "console-home/host.rs"]
mod host;

use host::{LocalHost, Services};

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

const PRESS: PressThresholds = PressThresholds {
  tap_radius: LogicalPixelRadius(24.0),
  hold_after: Duration::from_millis(500),
};

const SAID_AT_ONCE: [u8; 64] = [0; 64];

const A_MOUTHFUL: [u8; 1024] = [0; 1024];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Showing {
  Yes,
  No,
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
  gestures: PressRecognizer,
  finger_on: Option<Spot>,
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
    let Ok(gestures) = PressRecognizer::new(PRESS);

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
      gestures,
      finger_on: None,
      labels: BTreeMap::new(),
      content_revision: 0,
    })
  }

  fn handle_input(&mut self, said: PadInput, services: &mut impl Services) -> Result<(), Never> {
    let Ok(way) = direction(said);

    match way {
      Some(way_2) => self.walk(way_2, services),
      None => self.button(said, services),
    }
  }

  fn walk(&mut self, way: Way, services: &mut impl Services) -> Result<(), Never> {
    let woke = self.wakes(services)?;

    match (woke, self.pointer) {
      (Woke::Already, _) | (Woke::Just, Pointer::OnASquare) => self.step(way),
      (Woke::Just, Pointer::Elsewhere) => Ok(()),
    }
  }

  fn step(&mut self, way: Way) -> Result<(), Never> {
    let panes = self.panes()?;
    let moved = moved(self.here, way, panes, self.grid)?;

    self.here = moved;

    Ok(())
  }

  fn button(&mut self, said: PadInput, services: &mut impl Services) -> Result<(), Never> {
    match said {
      PadInput::Pressed => self.press(Activation::Focused, services),
      PadInput::More => self.ways(services),
      PadInput::Back => self.back(services),
      PadInput::Again => self.reshaped(services),
      PadInput::Payload
      | PadInput::Off
      | PadInput::Up
      | PadInput::Down
      | PadInput::Left
      | PadInput::Right => self.rest_button(said, services),
    }
  }

  fn back(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let put = self.put_back(services)?;

    match put {
      Put::Back => Ok(()),
      Put::NothingCarried => self.sleeps(services),
    }
  }

  fn rest_button(&mut self, said: PadInput, services: &mut impl Services) -> Result<(), Never> {
    match said {
      PadInput::Payload => self.lift(services),
      PadInput::Off => self.take_off(services),
      PadInput::Up
      | PadInput::Down
      | PadInput::Left
      | PadInput::Right
      | PadInput::Pressed
      | PadInput::More
      | PadInput::Back
      | PadInput::Again => Ok(()),
    }
  }

  fn wakes(&mut self, services: &mut impl Services) -> Result<Woke, Never> {
    match self.woken {
      WakeState::Yes => return Ok(Woke::Already),
      WakeState::No => {}
    }

    self.woken = WakeState::Yes;

    match homeward::publish_wake(WakeState::Yes).run(services.storage()) {
      Ok(()) => {}
      Err(fault) => eprintln!("console-home: no one was told it is awake: {fault}"),
    }

    Ok(Woke::Just)
  }

  fn sleeps(&mut self, services: &mut impl Services) -> Result<(), Never> {
    match self.woken {
      WakeState::Yes => {}
      WakeState::No => return Ok(()),
    }

    self.woken = WakeState::No;

    match homeward::publish_wake(WakeState::No).run(services.storage()) {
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

  fn told_hand(&self, services: &mut impl Services) -> Result<(), Never> {
    let hand = self.hand()?;

    match homeward::publish_hand(hand).run(services.storage()) {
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

    Ok(panes.within_limits_add(carried))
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

  fn press(
    &mut self,
    activation: Activation<Spot>,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok(reached) = reached_by(activation);
    let Ok(optional_target) = activation.resolve(|| Some(self.here), Some);

    match optional_target {
      Some(target) => self.press_at(target, reached, services),
      None => Ok(()),
    }
  }

  fn press_at(
    &mut self,
    target: Spot,
    reached: Reached,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    self.here = target;

    let hand = self.hand()?;

    match hand {
      Hand::Carries => self.put_down(services),
      Hand::Empty => self.press_empty(reached, services),
    }
  }

  fn press_empty(&mut self, reached: Reached, services: &mut impl Services) -> Result<(), Never> {
    let name = self.name_at(self.here)?;

    match name {
      Some(name_2) => self.press_named(name_2, services),
      None => self.press_bare(reached, services),
    }
  }

  fn press_bare(&mut self, reached: Reached, services: &mut impl Services) -> Result<(), Never> {
    let Ok(bare) = on_a_bare_square(reached);

    match bare {
      Bare::Chooses => self.place(services),
      Bare::Waits => Ok(()),
    }
  }

  fn press_named(&mut self, name: String, services: &mut impl Services) -> Result<(), Never> {
    let application = self
      .applications
      .get(&name)
      .map(|(application, _)| application.clone());

    match application {
      Some(application_2) => self.launch_named(application_2, services),
      None => {
        eprintln!(
          "console-home: {name} is not on this machine any more",
          name = name
        );

        Ok(())
      }
    }
  }

  fn launch_named(
    &mut self,
    application: Application,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    self.hands_over(services)?;

    let command = found::arguments(&application)?;

    match command {
      Some(arguments) => {
        let Ok(()) = services.launch(&arguments);
      }
      None => {}
    }

    let Ok(()) = found::bump(&application.name).run(services.discovery());

    Ok(())
  }

  fn lift(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let hand = self.hand()?;

    match hand {
      Hand::Carries => self.put_down(services),
      Hand::Empty => self.lift_empty(services),
    }
  }

  fn lift_empty(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let from = self.here;
    let name = self.name_at(from)?;

    match name {
      Some(name_2) => self.lift_named(name_2, from, services),
      None => self.place(services),
    }
  }

  fn lift_named(
    &mut self,
    name: String,
    from: Spot,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    self.wakes(services)?;

    self.carrying = Some(Carrying { name, from });

    self.told_hand(services)
  }

  fn put_down(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let (name, from) = match self.carrying.take() {
      Some(Carrying { name, from }) => (name, from),
      None => return Ok(()),
    };

    self.told_hand(services)?;

    self.swap_carried(name, from, services)
  }

  fn swap_carried(
    &mut self,
    name: String,
    from: Spot,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let here = self.here;
    let Ok(there) = self.name_at(here);

    self.content_revision = self.content_revision.wrapping_add(1);
    self.home.remove(from)?;
    self.home.place(here, &name)?;

    match there {
      Some(there_2) => self.home.place(from, &there_2)?,
      None => {}
    }

    self.keep(services)
  }

  fn put_back(&mut self, services: &mut impl Services) -> Result<Put, Never> {
    let Ok(hand) = self.hand();

    match hand {
      Hand::Carries => self.carrying = None,
      Hand::Empty => return Ok(Put::NothingCarried),
    }

    self.told_hand(services)?;

    Ok(Put::Back)
  }

  fn ways(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let hand = self.hand()?;

    match hand {
      Hand::Carries => Ok(()),
      Hand::Empty => self.ways_empty(services),
    }
  }

  fn ways_empty(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let name = self.name_at(self.here)?;

    match name {
      Some(name_2) => self.ways_named(name_2, services),
      None => self.place(services),
    }
  }

  fn ways_named(&mut self, name: String, services: &mut impl Services) -> Result<(), Never> {
    self.hands_over(services)?;

    services.launch(&["home-square".to_string(), name])
  }

  fn place(&mut self, services: &mut impl Services) -> Result<(), Never> {
    self.hands_over(services)?;

    let said = self.here.serialize()?;

    services.launch(&["launcher".to_string(), "--place".to_string(), said])
  }

  fn take_off(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let here = self.here;

    self.content_revision = self.content_revision.wrapping_add(1);
    self.home.remove(here)?;

    self.keep(services)
  }

  fn hands_over(&mut self, services: &mut impl Services) -> Result<(), Never> {
    self.sleeps(services)
  }

  fn reshaped(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let grid = asked_shape(services)?;

    let Ok(layout) = Identity::SCHEMA.equivalent(&self.grid, &grid);

    match layout {
      Equivalence::Equal => {}
      Equivalence::Different => {
        self.grid = grid;
        self.labels.clear();
      }
    }

    self.reread(services)?;

    self.keep_here_on_grid(grid)
  }

  fn keep_here_on_grid(&mut self, grid: shape::Shape) -> Result<(), Never> {
    let on = self.here.on_the_grid(grid)?;

    match on {
      On::OutsideGrid => self.here = Spot::FIRST,
      On::TheGrid => {}
    }

    Ok(())
  }

  fn reread(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let Ok(home) = console_device_locations::home().run(&mut services.storage().0);

    let hers = match home {
      Some(hers) => hers,
      None => return Ok(()),
    };

    let Ok(standing) = standing(services.compositor());
    let Ok(held) =
      console_application_home_screen::kept(&hers, standing).run(&mut services.storage().1);

    match held {
      Stored::Text(said) => self.reread_text(&said, services),
      Stored::Absent => self.reread_absent(services),
      Stored::Failed(fault) => {
        eprintln!("console-home: the home screen: {fault}");

        Ok(())
      }
    }
  }

  fn reread_text(&mut self, said: &str, services: &mut impl Services) -> Result<(), Never> {
    let home = HomeScreen::read(said)?;

    self.take_reread(home, services)
  }

  fn reread_absent(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let home = self.first(services.discovery())?;

    self.take_reread(home, services)
  }

  fn take_reread(
    &mut self,
    mut home: HomeScreen,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok(()) = home.update_application_names(|name| self.applications.get(name));
    let fitted = home.fitted(self.grid)?;

    let Ok(layout) = Identity::SCHEMA.equivalent(&self.home, &fitted);

    match layout {
      Equivalence::Equal => Ok(()),
      Equivalence::Different => {
        self.home = fitted;
        self.content_revision = self.content_revision.wrapping_add(1);

        self.keep(services)
      }
    }
  }

  fn first(&self, discovery: &mut impl DiscoveryServices) -> Result<HomeScreen, Never> {
    let names: Vec<String> = self.applications.keys().cloned().collect();
    let counted = found::load_counts().run(discovery)?;

    let order = console_device_applications::counts::order(&names, &counted)?;

    HomeScreen::first(&order, self.grid)
  }

  fn keep(&self, services: &mut impl Services) -> Result<(), Never> {
    let Ok(home) = console_device_locations::home().run(&mut services.storage().0);

    let hers = match home {
      Some(hers) => hers,
      None => {
        eprintln!("console-home: no home to keep the home screen in; leaving it as it is");

        return Ok(());
      }
    };

    let Ok(standing) = standing(services.compositor());
    let Ok(at) = console_application_home_screen::file(&hers, standing);

    let Ok(occupancy) = self.home.occupancy();

    match occupancy {
      console_application_home_screen::Holding::Occupied => {
        self.write_keep(&hers, standing, services)
      }
      console_application_home_screen::Holding::Empty => {
        self.keep_empty(&hers, standing, &at, services)
      }
    }
  }

  fn keep_empty(
    &self,
    hers: &Path,
    standing: console_device_screen::Shape,
    at: &Path,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok(existing) =
      console_operating_system_atomic_writes::read(at).run(&mut services.storage().1);

    match existing {
      Stored::Absent => Ok(()),
      Stored::Text(_) | Stored::Failed(_) => self.write_keep(hers, standing, services),
    }
  }

  fn write_keep(
    &self,
    hers: &Path,
    standing: console_device_screen::Shape,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    match console_application_home_screen::keep(hers, standing, &self.home)
      .run(&mut services.storage().1)
    {
      Ok(()) => {}
      Err(fault) => eprintln!("console-home: {fault}"),
    }

    Ok(())
  }

  fn settle(
    &mut self,
    surface: &mut Surface,
    drew: &mut Option<Presented>,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok((holds, over)) = see_desktop(services.compositor());

    let showing = match holds {
      Holds::AWindow => Showing::No,
      Holds::NoWindows => Showing::Yes,
    };

    let before = self.settled.replace(showing);
    let Ok(visibility) = Identity::SCHEMA.equivalent(&before, &Some(showing));

    match visibility {
      Equivalence::Equal => {}
      Equivalence::Different => {
        let Ok(()) = self.change_surface(showing, surface, drew);
      }
    }

    self.settle_over(showing, over, services)
  }

  fn settle_over(
    &mut self,
    showing: Showing,
    over: Over,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    match (showing, over) {
      (Showing::Yes, Over::Clear) => Ok(()),
      (Showing::Yes, Over::Covered)
      | (Showing::No, Over::Clear)
      | (Showing::No, Over::Covered) => self.settle_covered(services),
    }
  }

  fn settle_covered(&mut self, services: &mut impl Services) -> Result<(), Never> {
    self.nothing_pointed()?;

    self.sleeps(services)
  }

  fn change_surface(
    &mut self,
    showing: Showing,
    surface: &mut Surface,
    drew: &mut Option<Presented>,
  ) -> Result<(), Never> {
    let Ok(()) = surface.perform(Surface::hide());
    *drew = None;
    let Ok(()) = self.gestures.reset();
    self.finger_on = None;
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

  Ok(
    room_2
      .within_limits_subtract(thing_2)
      .within_limits_divide(2),
  )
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

fn icon(
  at: &str,
  icon: &shape::Plate,
  wanted: &mut Vec<String>,
  services: &mut impl Services,
) -> Result<Option<Shape>, Never> {
  match at.len() {
    0 => return Ok(None),
    1.. => {}
  }

  let Ok(held) = services.icon(Path::new(at), Side(icon.size.width));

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

fn direction(said: PadInput) -> Result<Option<Way>, Never> {
  Ok(match said {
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
  })
}

fn reached_by(activation: Activation<Spot>) -> Result<Reached, Never> {
  Ok(match activation {
    Activation::Focused => Reached::ByButton,
    Activation::At(_) => Reached::ByTouch,
  })
}

fn words(
  said: &str,
  wide: u32,
  font: &Font,
  services: &impl Services,
) -> Result<MeasuredText, Never> {
  let whole = services.measure(
    Run {
      said,
      weight: Weight::Plain,
      width: WIDE_ENOUGH,
    },
    font,
  )?;

  match whole.width.cmp(&wide) {
    Ordering::Less | Ordering::Equal => Ok(MeasuredText {
      said: said.to_string(),
      width: whole.width,
    }),
    Ordering::Greater => cut_words(said, wide, font, services),
  }
}

fn cut_words(
  said: &str,
  wide: u32,
  font: &Font,
  services: &impl Services,
) -> Result<MeasuredText, Never> {
  let letters: Vec<char> = said.chars().collect();

  let fits = (0..letters.len()).rev().find_map(|keep| {
    let cut = letters.iter().take(keep).collect();
    let Ok(fitted) = cut_at(cut, wide, font, services);

    fitted
  });

  Ok(match fits {
    Some(fits_2) => fits_2,
    None => MeasuredText {
      said: String::new(),
      width: 0,
    },
  })
}

fn cut_at(
  mut cut: String,
  wide: u32,
  font: &Font,
  services: &impl Services,
) -> Result<Option<MeasuredText>, Never> {
  cut.push(AND_SO_ON);

  let size = services.measure(
    Run {
      said: &cut,
      weight: Weight::Plain,
      width: WIDE_ENOUGH,
    },
    font,
  )?;

  Ok(match size.width.cmp(&wide) {
    Ordering::Less | Ordering::Equal => Some(MeasuredText {
      said: cut,
      width: size.width,
    }),
    Ordering::Greater => None,
  })
}

fn label(
  screen: &mut Screen,
  said: &str,
  wide: u32,
  font: &Font,
  services: &impl Services,
) -> Result<MeasuredText, Never> {
  let asked = (said.to_string(), wide, font.height);

  match screen.labels.get(&asked) {
    Some(found) => return Ok(found.clone()),
    None => {}
  }

  let Ok(fitted) = words(said, wide, font, services);

  screen.labels.insert(asked, fitted.clone());

  Ok(fitted)
}

fn drawing(
  screen: &mut Screen,
  wears: &Wears,
  room: (i32, i32),
  services: &mut impl Services,
) -> Result<Drawing, Never> {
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
    Ordering::Equal | Ordering::Greater => screen.here.pane = panes.within_limits_subtract(1),
    Ordering::Less => {}
  }

  let here = screen.here;
  let inset = square.padding.within_limits_multiply(2);
  let Ok(label_inset) = up(inset);
  let mut drawn = DrawnGrid {
    shapes: Vec::new(),
    touching: Vec::new(),
    wanted: Vec::new(),
  };
  let look = GridLook {
    room,
    grid,
    pane: here.pane,
    rounding: square.rounding,
    side,
    label_inset,
    font: &font,
    wears,
  };

  draw_grid(screen, &look, &mut drawn, services)?;

  finish_drawing(
    screen,
    FinishLook {
      room,
      panes,
      wears,
      side,
    },
    drawn,
    services,
  )
}

struct DrawnGrid {
  shapes: Vec<Shape>,
  touching: Vec<Tile>,
  wanted: Vec<String>,
}

struct GridLook<'a> {
  room: (i32, i32),
  grid: shape::Shape,
  pane: u32,
  rounding: i32,
  side: u32,
  label_inset: u32,
  font: &'a Font,
  wears: &'a Wears,
}

fn draw_grid(
  screen: &mut Screen,
  look: &GridLook<'_>,
  drawn: &mut DrawnGrid,
  services: &mut impl Services,
) -> Result<(), Never> {
  for row in 0..look.grid.rows {
    let Ok(()) = draw_row(screen, look, drawn, row, services);
  }

  Ok(())
}

fn draw_row(
  screen: &mut Screen,
  look: &GridLook<'_>,
  drawn: &mut DrawnGrid,
  row: u32,
  services: &mut impl Services,
) -> Result<(), Never> {
  for column in 0..look.grid.columns {
    let Ok(()) = draw_square(screen, look, drawn, (row, column), services);
  }

  Ok(())
}

fn draw_square(
  screen: &mut Screen,
  look: &GridLook<'_>,
  drawn: &mut DrawnGrid,
  at: (u32, u32),
  services: &mut impl Services,
) -> Result<(), Never> {
  let (row, column) = at;
  let spot = Spot {
    pane: look.pane,
    row,
    column,
  };
  let laid = shape::layout(look.room, look.grid, spot)?;
  let plate = plate(&laid, look.rounding)?;
  let (holding, carried) = screen.on(spot)?;
  let Ok(holding_2) = match holding {
    Some(name) => paint_held(
      screen,
      look,
      drawn,
      HeldSquare {
        laid: &laid,
        plate,
        carried,
        name: &name,
      },
      services,
    ),
    None => Ok(Holding::Empty),
  };

  drawn.touching.push(Tile {
    spot,
    plate,
    holding: holding_2,
    carried,
  });

  Ok(())
}

struct HeldSquare<'a> {
  laid: &'a Layout,
  plate: Panel,
  carried: Carried,
  name: &'a str,
}

fn paint_held(
  screen: &mut Screen,
  look: &GridLook<'_>,
  drawn: &mut DrawnGrid,
  held: HeldSquare<'_>,
  services: &mut impl Services,
) -> Result<Holding, Never> {
  let Ok(back) = match held.carried {
    Carried::Yes => edged(held.plate, look.wears.carried, look.wears.held),
    Carried::No => Ok(Panel {
      fill: look.wears.plate,
      ..held.plate
    }),
  };
  drawn.shapes.push(Shape::Panel(back));
  let picture = held_picture(screen, look, drawn, &held, services)?;
  let caption = named_label(screen, look, held.laid, held.name, services)?;

  drawn.shapes.extend(picture);
  drawn.shapes.extend(caption);

  Ok(Holding::Application)
}

fn held_picture(
  screen: &Screen,
  look: &GridLook<'_>,
  drawn: &mut DrawnGrid,
  held: &HeldSquare<'_>,
  services: &mut impl Services,
) -> Result<Option<Shape>, Never> {
  let at = screen
    .applications
    .get(held.name)
    .map(|(_, at)| at.as_str());

  match (at, look.side) {
    (Some(at_2), 1..) => icon(at_2, &held.laid.icon, &mut drawn.wanted, services),
    (None, _) | (_, 0) => Ok(None),
  }
}

fn named_label(
  screen: &mut Screen,
  look: &GridLook<'_>,
  laid: &Layout,
  name: &str,
  services: &impl Services,
) -> Result<Option<Shape>, Never> {
  app_label(
    screen,
    LabelAsk {
      name,
      laid,
      inset: look.label_inset,
      font: look.font,
      ink: look.wears.text,
    },
    services,
  )
}

struct FinishLook<'a> {
  room: (i32, i32),
  panes: u32,
  wears: &'a Wears,
  side: u32,
}

fn finish_drawing(
  screen: &Screen,
  look: FinishLook<'_>,
  mut drawn: DrawnGrid,
  services: &mut impl Services,
) -> Result<Drawing, Never> {
  let dots = dots(screen, look.room, look.panes, look.wears)?;

  drawn.shapes.extend(dots);

  let Ok(waiting) = waiting_for(&drawn.wanted, look.side, services);

  Ok(Drawing {
    shapes: drawn.shapes,
    touching: drawn.touching,
    waiting,
  })
}

fn waiting_for(
  wanted: &[String],
  side: u32,
  services: &mut impl Services,
) -> Result<Waiting, Never> {
  Ok(match wanted.len() {
    0 => Waiting::Ready,
    1.. => {
      let Ok(()) = services.request_icons(wanted, Side(side));

      Waiting::ForAPicture
    }
  })
}

struct LabelAsk<'a> {
  name: &'a str,
  laid: &'a Layout,
  inset: u32,
  font: &'a Font,
  ink: Oklch,
}

fn app_label(
  screen: &mut Screen,
  ask: LabelAsk<'_>,
  services: &impl Services,
) -> Result<Option<Shape>, Never> {
  let name = ask.name;
  let laid = ask.laid;
  let inset = ask.inset;
  let font = ask.font;
  let ink = ask.ink;

  match font.height {
    0 => return Ok(None),
    1.. => {}
  }

  let label_width = laid.plate.size.width.within_limits_subtract(inset);
  let one_line = match name.split_once(['\r', '\n']) {
    Some((first, _)) => first,
    None => name,
  };
  let words = label(screen, one_line, label_width, font, services)?;
  let Ok(inside) = middle(Centred {
    room: laid.plate.size.width,
    thing: words.width,
  });
  let across = laid.plate.at.x.within_limits_add(inside);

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
  let Ok(available) = up(room.1.within_limits_subtract(at.y));
  let diameter = 8_u32.min(available).min(width);
  let gap = diameter;
  let step = diameter.within_limits_add(gap);

  let visible = match (panes, diameter) {
    (0..=1, _) | (_, 0) => return Ok(Vec::new()),
    (2.., 1..) => panes.min(width.within_limits_add(gap).within_limits_divide(step)),
  };
  let here = screen.here.pane;
  let first = here
    .within_limits_subtract(visible.within_limits_divide(2))
    .min(panes.within_limits_subtract(visible));
  let Ok(half) = out(
    visible
      .within_limits_multiply(step)
      .within_limits_subtract(gap)
      .within_limits_divide(2),
  );
  let Ok(centred) = out(
    available
      .within_limits_subtract(diameter)
      .within_limits_divide(2),
  );
  let Ok(step_2) = out(step);
  let mut x = at.x.within_limits_subtract(half);
  let mut drawn = Vec::new();

  for pane in first..first.within_limits_add(visible) {
    let fill = match pane.cmp(&here) {
      Ordering::Equal => wears.here,
      Ordering::Less | Ordering::Greater => wears.dot,
    };

    drawn.push(Shape::Panel(Panel {
      at: Point {
        x,
        y: at.y.within_limits_add(centred),
      },
      size: Size {
        width: diameter,
        height: diameter,
      },
      round: Round(diameter),
      fill,
      edge: Edge::None,
    }));
    x = x.within_limits_add(step_2);
  }

  Ok(drawn)
}

fn dressing(services: &mut impl Services) -> Result<Wears, WearingError> {
  let spent = services.palette()?;
  let wears = wears(&spent)?;

  Ok(wears)
}

fn wears(spent: &BTreeMap<String, String>) -> Result<Wears, PaletteError> {
  let ground = hex(spent, "ground")?;
  let plates = plate_wears(spent, ground)?;
  let inks = ink_wears(spent, ground)?;

  Ok(Wears {
    plate: plates.plate,
    bare: plates.bare,
    edge: plates.edge,
    carried: plates.carried,
    held: inks.held,
    text: inks.text,
    dot: inks.dot,
    here: inks.here,
  })
}

struct PlateWears {
  plate: Oklch,
  bare: Oklch,
  edge: Oklch,
  carried: Oklch,
}

struct InkWears {
  held: Oklch,
  text: Oklch,
  dot: Oklch,
  here: Oklch,
}

fn plate_wears(
  spent: &BTreeMap<String, String>,
  ground: &str,
) -> Result<PlateWears, PaletteError> {
  let plate = washed(spent, "night", Ground(ground), Opacity(0.34))?;
  let bare = washed(spent, "panel", Ground(ground), Opacity(0.55))?;
  let edge = palette::find_color(spent, "mint")?;
  let carried = washed(spent, "pink", Ground(ground), Opacity(0.22))?;

  Ok(PlateWears {
    plate,
    bare,
    edge,
    carried,
  })
}

fn ink_wears(spent: &BTreeMap<String, String>, ground: &str) -> Result<InkWears, PaletteError> {
  let held = palette::find_color(spent, "pink")?;
  let text = palette::find_color(spent, "text")?;
  let dot = washed(spent, "text", Ground(ground), Opacity(0.3))?;
  let here = palette::find_color(spent, "pink")?;

  Ok(InkWears {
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

fn bind_socket(services: &mut impl Services) -> Result<Option<UnixDatagram>, Never> {
  let at = match homeward::socket().run(&mut services.storage().0) {
    Ok(at) => at,
    Err(fault) => {
      eprintln!("console-home: nothing can be said to me: {fault}");

      return Ok(None);
    }
  };

  Ok(match open_home_socket(&at, services) {
    Ok(socket) => Some(socket),
    Err(fault) => {
      eprintln!("console-home: {}: {fault}", at.display());

      None
    }
  })
}

fn open_home_socket(at: &Path, services: &mut impl Services) -> io::Result<UnixDatagram> {
  prepare_socket_path(at, services)?;
  clear_socket(at, services)?;

  let socket = unix_datagram::bind(at).run(services.sockets())?;
  run_shared(unix_datagram::nonblocking(), &socket)?;

  Ok(socket)
}

fn prepare_socket_path(at: &Path, services: &mut impl Services) -> io::Result<()> {
  match at.parent() {
    Some(above) => filesystem::create_folders(above).run(&mut services.storage().1),
    None => Ok(()),
  }
}

fn clear_socket(at: &Path, services: &mut impl Services) -> io::Result<()> {
  filesystem::remove_file(at)
    .run(&mut services.storage().1)
    .or_else(missing_socket)
}

fn missing_socket(fault: io::Error) -> io::Result<()> {
  match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
    Ordering::Equal => Ok(()),
    Ordering::Less | Ordering::Greater => Err(fault),
  }
}

fn listened(socket: &UnixDatagram) -> Result<Option<PadInput>, Never> {
  let mut said = SAID_AT_ONCE;

  match run_shared(unix_datagram::receive(&mut said), socket) {
    Ok(got) => {
      let Ok(end) = console_core_number_conversion::index(got);
      heard_bytes(said.get(..end))
    }
    Err(fault) => {
      let Ok(()) = note_receive(fault);

      Ok(None)
    }
  }
}

fn note_receive(fault: io::Error) -> Result<(), Never> {
  let kind = fault.kind();

  match (
    kind.cmp(&std::io::ErrorKind::WouldBlock),
    kind.cmp(&std::io::ErrorKind::Interrupted),
  ) {
    (Ordering::Equal, _) | (_, Ordering::Equal) => Ok(()),
    (Ordering::Less | Ordering::Greater, Ordering::Less | Ordering::Greater) => {
      eprintln!("console-home: nothing more can be said to me: {fault}");

      Ok(())
    }
  }
}

fn heard_bytes(heard: Option<&[u8]>) -> Result<Option<PadInput>, Never> {
  match heard {
    Some(bytes) => heard_words(bytes),
    None => {
      eprintln!("console-home: invalid datagram length");

      Ok(None)
    }
  }
}

fn heard_words(bytes: &[u8]) -> Result<Option<PadInput>, Never> {
  match std::str::from_utf8(bytes) {
    Ok(word) => PadInput::read(word),
    Err(fault) => {
      eprintln!(
        "console-home: something said {} bytes that are not words: {fault}",
        bytes.len()
      );

      Ok(None)
    }
  }
}

struct Changes {
  reading: OwnedFd,
  _subscription: console_device_events_client::subscription::Subscriptions,
}

fn stirring(services: &mut impl Services) -> Result<Option<Changes>, Never> {
  use console_device_events_client::subscription::Delivery;
  let latch::Latch {
    waiting: hear,
    saying: tell,
  } = match latch::pipe().run(services.wakeups()) {
    Ok(ends) => ends,
    Err(fault) => {
      eprintln!("console-home: nothing to hear the compositor on: {fault}");

      return Ok(None);
    }
  };

  let Ok(subscription) = console_device_events_client::again::refresh_on(
    &EventGroup::Compositor,
    worth_asking_after,
    move || match run_shared(latch::offer(), &tell) {
      Ok(latch::Notification::Active) => Delivery::Sent,
      Ok(latch::Notification::Closed) => Delivery::Closed,
      Err(fault) => {
        eprintln!("console-home: waking for a compositor event: {fault}");
        Delivery::Closed
      }
    },
  )
  .run(services.events());

  Ok(Some(Changes {
    reading: hear,
    _subscription: subscription,
  }))
}

fn application_changes(services: &mut impl Services) -> io::Result<Changes> {
  use console_device_events_client::subscription::{self, Delivery, Endpoint};

  let Ok(folders) = console_device_locations::applications().run(services.discovery().places());
  let groups: Vec<_> = folders
    .iter()
    .map(|folder| {
      let Ok(path) = console_operating_system::files::file_paths::encode(folder);
      EventGroup::Path(path)
    })
    .collect();
  let latch::Latch { waiting, saying } = latch::pipe().run(services.wakeups())?;
  let Ok(subscription) = subscription::connect_with(Endpoint::Default, &groups, move |_| {
    match run_shared(latch::offer(), &saying) {
      Ok(latch::Notification::Active) => Delivery::Sent,
      Ok(latch::Notification::Closed) => Delivery::Closed,
      Err(fault) => {
        console_core_logging::warn!("console-home: waking for an application change: {fault}");
        Delivery::Closed
      }
    }
  })
  .run(services.events());

  Ok(Changes {
    reading: waiting,
    _subscription: subscription,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stirring {
  Active,
  Gone,
}

fn stirred(hear: &OwnedFd) -> Result<Stirring, Never> {
  let mut said = A_MOUTHFUL;

  Ok(match run_shared(latch::notification(&mut said), hear) {
    Ok(latch::Notification::Closed) => Stirring::Gone,
    Ok(latch::Notification::Active) => Stirring::Active,
    Err(fault) => {
      eprintln!("console-home: reading compositor wakeups: {fault}");

      Stirring::Gone
    }
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Discovery {
  Quick,
  Complete,
}

const SEARCHES: [Discovery; 2] = [Discovery::Quick, Discovery::Complete];

#[path = "console-home/search.rs"]
#[doc = "Uses no services."]
mod search;
use console_core_state_machine::{MultiEffectMachine, Transition};

struct AppSearch {
  wake: OwnedFd,
  found: Receiver<found::Found>,
  worker: console_operating_system_workers::Worker,
}

impl AppSearch {
  fn finished(self, workers: &impl Workers) -> Result<(), Never> {
    match workers.join(self.worker) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("console-home: the application search stopped: {fault:?}")
      }
    }

    Ok(())
  }
}

#[must_use = "this effect does nothing until it is run"]
fn searching<Dependency: Services>(
  scans: &'static [Discovery],
) -> impl Effect<AppSearch, io::Error, Dependency> {
  move |services: &mut Dependency| {
    let latch::Latch { waiting, saying } = latch::pipe().run(services.wakeups())?;
    let (publish, found) = mpsc::sync_channel(SEARCHES.len());
    let Ok(mut discovery) = services.search_resources();
    let worker =
      services
        .workers()
        .start("home screen application search".to_owned(), move || {
          let Ok(()) = discover(scans, publish, saying, &mut discovery);
        })?;

    Ok(AppSearch {
      wake: waiting,
      found,
      worker,
    })
  }
}

fn drive_search(
  turn: Transition<search::State<AppSearch>, search::Work<AppSearch>>,
  services: &mut impl Services,
) -> Result<search::State<AppSearch>, Never> {
  let mut state = turn.state;

  for effect in turn.effects {
    let Ok(next) = drive_effect(state, effect, services);
    state = next;
  }

  Ok(state)
}

fn drive_effect(
  state: search::State<AppSearch>,
  effect: search::Work<AppSearch>,
  services: &mut impl Services,
) -> Result<search::State<AppSearch>, Never> {
  match effect {
    search::Work::Join(job) => {
      job.finished(services.workers())?;

      Ok(state)
    }
    search::Work::Start(scans) => start_search(state, scans, services),
  }
}

fn start_search(
  state: search::State<AppSearch>,
  scans: &'static [Discovery],
  services: &mut impl Services,
) -> Result<search::State<AppSearch>, Never> {
  let started = match searching(scans).run(services) {
    Ok(job) => Some(job),
    Err(fault) => {
      console_core_logging::warn!("console-home: starting the application search: {fault}");
      None
    }
  };
  let Ok(next) = search::State::transition(state, search::Request::Started(started));

  Ok(next.state)
}

fn discover(
  scans: &[Discovery],
  publish: mpsc::SyncSender<found::Found>,
  tell: std::fs::File,
  discovery: &mut impl DiscoveryServices,
) -> Result<(), Never> {
  for look in scans {
    let Ok(keep) = discover_one(*look, &publish, &tell, discovery);

    match keep {
      KeepGoing::Yes => {}
      KeepGoing::No => return Ok(()),
    }
  }

  Ok(())
}

enum KeepGoing {
  Yes,
  No,
}

fn discover_one(
  look: Discovery,
  publish: &mpsc::SyncSender<found::Found>,
  tell: &std::fs::File,
  discovery: &mut impl DiscoveryServices,
) -> Result<KeepGoing, Never> {
  let Ok(discovered) = match look {
    Discovery::Quick => found::quickly().run(discovery),
    Discovery::Complete => found::machine().run(discovery),
  };

  match publish.try_send(discovered) {
    Ok(()) => wake_search(tell),
    Err(TrySendError::Disconnected(_)) => Ok(KeepGoing::No),
    Err(TrySendError::Full(_)) => {
      eprintln!("console-home: no room for an application search result");

      Ok(KeepGoing::No)
    }
  }
}

fn wake_search(tell: &std::fs::File) -> Result<KeepGoing, Never> {
  Ok(match run_shared(latch::offer(), tell) {
    Ok(latch::Notification::Active) => KeepGoing::Yes,
    Ok(latch::Notification::Closed) => KeepGoing::No,
    Err(fault) => {
      eprintln!("console-home: waking for an application search result: {fault}");

      KeepGoing::No
    }
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
  Going,
  Finished,
  Failed,
}

fn read_search(hear: &OwnedFd) -> Result<Search, Never> {
  let mut said = [0u8; SEARCHES.len()];

  Ok(match run_shared(latch::notification(&mut said), hear) {
    Ok(latch::Notification::Closed) => Search::Finished,
    Ok(latch::Notification::Active) => Search::Going,
    Err(fault) => {
      eprintln!("console-home: reading application search wakeups: {fault}");

      Search::Failed
    }
  })
}

fn found_more(
  screen: &mut Screen,
  searching: &AppSearch,
  state: &search::State<AppSearch>,
  services: &mut impl Services,
) -> Result<Search, Never> {
  let Ok(search) = read_search(&searching.wake);

  for _ in SEARCHES {
    let Ok(keep) = take_found(screen, searching, state, services);

    match keep {
      KeepGoing::Yes => {}
      KeepGoing::No => break,
    }
  }

  Ok(search)
}

fn take_found(
  screen: &mut Screen,
  searching: &AppSearch,
  state: &search::State<AppSearch>,
  services: &mut impl Services,
) -> Result<KeepGoing, Never> {
  match searching.found.try_recv() {
    Ok(found) => apply_found(screen, state, found, services),
    Err(TryRecvError::Empty | TryRecvError::Disconnected) => Ok(KeepGoing::No),
  }
}

fn apply_found(
  screen: &mut Screen,
  state: &search::State<AppSearch>,
  found: found::Found,
  services: &mut impl Services,
) -> Result<KeepGoing, Never> {
  match state {
    search::State::RefreshNeeded(_) | search::State::Idle | search::State::Starting => {
      Ok(KeepGoing::Yes)
    }
    search::State::Running(_) => {
      let applications = applications_with_icons(found)?;

      screen.applications = applications;
      screen.content_revision = screen.content_revision.wrapping_add(1);
      screen.reread(services)?;

      Ok(KeepGoing::Yes)
    }
  }
}

fn ready(
  watching: &[BorrowedFd<'_>],
  polling: &mut impl descriptor_wait::Polling,
) -> Result<Vec<u32>, Never> {
  let mut watch: Vec<WatchSource<'_>> = watching
    .iter()
    .map(|fd| WatchSource::from((*fd, Conditions::READABLE)))
    .collect();
  let woke = descriptor_wait::wait(&mut watch, Some(Duration::ZERO)).run(polling);

  match woke {
    Ok(descriptor_wait::Wake::Ready | descriptor_wait::Wake::TimedOut) => {}
    Ok(descriptor_wait::Wake::Interrupted) => return Ok(Vec::new()),
    Err(fault) => {
      console_core_logging::debug!("console-home: polling input after the Wayland wait: {fault}");
      return Ok(Vec::new());
    }
  }

  Ok(
    watch
      .iter()
      .enumerate()
      .flat_map(|(which, fd)| {
        let observed = fd.observed & (Conditions::READABLE | Conditions::CLOSED);
        let Ok(relation) = Identity::SCHEMA.equivalent(&observed, &Conditions::EMPTY);

        match relation {
          Equivalence::Equal => None,
          Equivalence::Different => {
            let Ok(position) = fitted(which);
            Some(position)
          }
        }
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
  since_start: Duration,
) -> Result<Option<Duration>, Never> {
  let Ok(hold_in) = screen.gestures.hold_in(since_start);
  let hold_wait = hold_in.map(|left| left.max(A_MOMENT));

  match retry {
    Some(retry_2) => least(hold_wait, retry_2.time_since_or_zero(now)),
    None => Ok(hold_wait),
  }
}

fn under(touching: &[Tile], at: Point<i32>) -> Result<Option<&Tile>, Never> {
  for tile in touching {
    let covers = tile.plate.covers(at)?;

    match covers {
      console_panel_user_interface::ui::shapes::Covers::Yes => return Ok(Some(tile)),
      console_panel_user_interface::ui::shapes::Covers::No => {}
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

fn gestured(
  screen: &mut Screen,
  gesture: Option<Gesture>,
  on: Option<Spot>,
  services: &mut impl Services,
) -> Result<(), Never> {
  match (gesture, on) {
    (Some(Gesture::Tap { .. }), Some(spot)) => screen.press(Activation::At(spot), services),
    (Some(Gesture::Hold { .. }), Some(spot)) => {
      screen.here = spot;
      screen.lift(services)
    }
    (Some(Gesture::Released { from, at }), _) => flicked_home(screen, from, at, services),
    (Some(Gesture::Tap { .. } | Gesture::Hold { .. }), None)
    | (Some(Gesture::Cancelled) | None, _) => Ok(()),
  }
}

fn flicked_home(
  screen: &mut Screen,
  from: (f64, f64),
  at: (f64, f64),
  services: &mut impl Services,
) -> Result<(), Never> {
  let Ok(flick) = flicked(from, at);

  match flick {
    Flick::Upward => {
      screen.hands_over(services)?;

      services.launch(&["launcher".to_string()])
    }
    Flick::Across(along) => pan_home(screen, along),
    Flick::Nowhere => Ok(()),
  }
}

fn pan_home(
  screen: &mut Screen,
  along: console_application_home_screen::Along,
) -> Result<(), Never> {
  let panes = screen.panes()?;
  let paned = paned(screen.here, along, panes)?;

  screen.here = paned;

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watching {
  Signal,
  Subscriber,
  Searching,
  AppsChanged,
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

fn standing(
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<console_device_screen::Shape, Never> {
  let observed = console_application_home_screen::standing().run(compositor);

  Ok(match observed {
    Ok(standing) => standing,
    Err(fault) => {
      eprintln!("console-home: which way up the screen stands: {fault}");

      console_device_screen::Shape::Wider
    }
  })
}

fn asked_shape(services: &mut impl Services) -> Result<shape::Shape, Never> {
  let Ok(standing) = standing(services.compositor());
  let hers = console_device_locations::home().run(&mut services.storage().0)?;

  let home = match hers {
    Some(home) => home,
    None => return shape::Shape::usual(standing),
  };

  match console_application_home_screen::grid(&home, standing).run(&mut services.storage().1) {
    Ok(grid) => Ok(grid),
    Err(fault) => {
      eprintln!("console-home: {fault}");

      shape::Shape::usual(standing)
    }
  }
}

fn see_desktop(
  compositor: &mut impl console_compositor::socket::Connection,
) -> Result<(Holds, Over), Never> {
  let (workspace, layers) = match console_compositor::ask_together(
    console_compositor::ActiveWorkspace,
    console_compositor::Layers,
  )
  .run(compositor)
  {
    Ok(observed) => observed,
    Err(_the_compositor_said_nothing) => return Ok((Holds::AWindow, Over::Covered)),
  };

  let Ok(holds) = desktop_holds(workspace);
  let Ok(over) = over_the_desktop(&layers);

  Ok((holds, over))
}

fn desktop_holds(workspace: Option<console_compositor::Workspace>) -> Result<Holds, Never> {
  Ok(match workspace {
    Some(front) => {
      let Ok(holds) = window_holds(front.windows);

      holds
    }
    None => Holds::AWindow,
  })
}

fn window_holds(windows: Option<i64>) -> Result<Holds, Never> {
  Ok(match windows {
    Some(0) => Holds::NoWindows,
    Some(_) | None => Holds::AWindow,
  })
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
  let Ok(()) = serve::<LocalHost>().provide_default().run(&mut ());
}

#[must_use = "this effect does nothing until it is run"]
fn serve<Dependency: Services>() -> impl Effect<(), Never, Dependency> {
  |services: &mut Dependency| serve_with(services)
}

fn serve_with(services: &mut impl Services) -> Result<(), Never> {
  let Ok(stopping) = services.stopping();

  match dressing(services) {
    Ok(wears) => serve_dressed(services, stopping, wears),
    Err(why) => {
      eprintln!("console-home: no palette: {why}");

      Ok(())
    }
  }
}

fn serve_dressed(
  services: &mut impl Services,
  stopping: Option<OwnedFd>,
  wears: Wears,
) -> Result<(), Never> {
  match Surface::connect().run(services.surfaces()) {
    Ok(surface) => serve_surfaced(services, stopping, wears, surface),
    Err(fault) => {
      eprintln!("console-home: no surface: {fault}");

      Ok(())
    }
  }
}

fn serve_surfaced(
  services: &mut impl Services,
  stopping: Option<OwnedFd>,
  wears: Wears,
  mut surface: Surface,
) -> Result<(), Never> {
  let Ok(grid) = asked_shape(services);
  let Ok(mut screen) = Screen::new(grid);
  let Ok(remembered) = found::load_cached().run(services.discovery());
  let Ok(applications) = applications_with_icons(remembered);

  screen.applications = applications;

  let Ok(stirring) = stirring(services);
  let mut drew = None;
  let Ok(()) = screen.reread(services);
  let Ok(()) = screen.settle(&mut surface, &mut drew, services);
  let Ok(listening) = bind_socket(services);
  let Ok(app_changes) = watched_applications(services);
  let Ok(initial_search) = search::State::initial_transition(&(), None);
  let Ok(searching) = drive_search(initial_search, services);
  let Ok(()) = publish_asleep(services);
  let Ok(()) = publish_empty_hand(services);
  let Ok(started) = services.clock().now();
  let turning = Turning {
    started,
    surface,
    screen,
    searching,
    app_changes,
    stirring,
    drew,
    room: (0, 0),
  };

  run_turning(turning, &wears, &stopping, &listening, services)
}

fn watched_applications(services: &mut impl Services) -> Result<Option<Changes>, Never> {
  Ok(match application_changes(services) {
    Ok(changes) => Some(changes),
    Err(fault) => {
      console_core_logging::warn!("console-home: watching applications: {fault}");
      None
    }
  })
}

fn publish_asleep(services: &mut impl Services) -> Result<(), Never> {
  match homeward::publish_wake(WakeState::No).run(services.storage()) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-home: no one was told it is asleep: {fault}"),
  }

  Ok(())
}

fn publish_empty_hand(services: &mut impl Services) -> Result<(), Never> {
  match homeward::publish_hand(Hand::Empty).run(services.storage()) {
    Ok(()) => {}
    Err(fault) => eprintln!("console-home: no one was told its hand is empty: {fault}"),
  }

  Ok(())
}

fn run_turning(
  turning: Turning,
  wears: &Wears,
  stopping: &Option<OwnedFd>,
  listening: &Option<UnixDatagram>,
  services: &mut impl Services,
) -> Result<(), Never> {
  let around = Around {
    wears,
    stopping,
    listening,
  };
  let ended = console_core_iteration::iterate((turning, services), |(turn, host)| {
    let Ok(next) = turned(turn, around, host);

    Ok(match next {
      Step::Again(ready) => Step::Again((ready, host)),
      Step::Halt(()) => Step::Halt(()),
    })
  });

  match ended {
    Ok(()) => {}
    Err(fault) => eprintln!("console-home: surface loop ended: {fault}"),
  }

  Ok(())
}

struct Turning {
  started: Instant,
  surface: Surface,
  screen: Screen,
  searching: search::State<AppSearch>,
  app_changes: Option<Changes>,
  stirring: Option<Changes>,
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

struct Presented {
  scene: Scene,
  drawing: Drawing,
  focus: Option<Spot>,
  layer: LayerSupport,
  retry: Option<Instant>,
}

struct PresentAsk<'a> {
  wears: &'a Wears,
  size: Size<u32>,
  room: (i32, i32),
  now: Instant,
}

fn present(
  surface: &mut Surface,
  drew: &mut Option<Presented>,
  screen: &mut Screen,
  ask: PresentAsk<'_>,
  services: &mut impl Services,
) -> Result<(), SurfaceError> {
  let Ok(scale) = surface.scale();
  let Ok(scene) = Scene::current(screen, ask.size, scale);
  let before = drew.as_ref().map(|old| (old.scene.size, old.scene.grid));
  let Ok(resized) = Identity::SCHEMA.equivalent(&before, &Some((scene.size, scene.grid)));
  let Ok(refresh) = match drew.as_ref() {
    Some(old) => old.refresh(scene, ask.now),
    None => Ok(Refresh::Grid),
  };
  let mut frame = match (drew.take(), refresh) {
    (Some(old), Refresh::Highlight) => old,
    (None, _) | (_, Refresh::Grid) => {
      let Ok(()) = screen.invalidate_labels(&resized);
      let Ok(new_frame) = Presented::rebuild(surface, screen, &ask, scale, services);
      new_frame
    }
  };

  let Ok(()) = frame.update_pointer(surface, screen, resized);
  frame.update_focus(surface, screen, ask.wears, refresh)?;
  *drew = Some(frame);
  Ok(())
}

impl Screen {
  fn invalidate_labels(&mut self, resized: &Equivalence) -> Result<(), Never> {
    match resized {
      Equivalence::Different => self.labels.clear(),
      Equivalence::Equal => {}
    }

    Ok(())
  }
}

impl Presented {
  fn refresh(&self, scene: Scene, now: Instant) -> Result<Refresh, Never> {
    let Ok(content) = Identity::SCHEMA.equivalent(&self.scene, &scene);

    match (content, self.retry) {
      (Equivalence::Different, _) => Ok(Refresh::Grid),
      (Equivalence::Equal, None) => Ok(Refresh::Highlight),
      (Equivalence::Equal, Some(deadline)) => {
        let Ok(order) = Identity::SCHEMA.compare(&now, &deadline);
        Ok(match order {
          Ordering::Less => Refresh::Highlight,
          Ordering::Equal | Ordering::Greater => Refresh::Grid,
        })
      }
    }
  }

  fn rebuild(
    surface: &Surface,
    screen: &mut Screen,
    ask: &PresentAsk<'_>,
    scale: Scale,
    services: &mut impl Services,
  ) -> Result<Self, Never> {
    let Ok(drawing) = drawing(screen, ask.wears, ask.room, services);
    let Ok(scene) = Scene::current(screen, ask.size, scale);
    let Ok(layer) = surface.layer_support();
    let retry = match drawing.waiting {
      Waiting::ForAPicture => ask.now.checked_add(SOON),
      Waiting::Ready => None,
    };
    Ok(Self {
      scene,
      drawing,
      focus: None,
      layer,
      retry,
    })
  }

  fn update_pointer(
    &self,
    surface: &mut Surface,
    screen: &mut Screen,
    resized: Equivalence,
  ) -> Result<(), Never> {
    let Ok(pointer) = surface.pointer_pixel();
    let pointed = pointer.and_then(|at| {
      let Ok(hit) = under(&self.drawing.touching, at);
      hit
    });
    let cursor = match (pointed.map(|tile| tile.holding), &screen.carrying) {
      (Some(Holding::Application), _) | (Some(Holding::Empty), Some(_)) => PointerCursor::Hand,
      (None, _) | (Some(Holding::Empty), None) => PointerCursor::Default,
    };
    let Ok(()) = surface.set_pointer_cursor(cursor);

    let Ok(position) = surface.pointer_position();

    match (resized, screen.carrying.as_ref(), position) {
      (Equivalence::Different, None, Some(at)) => match pointed {
        Some(tile) => {
          let Ok(()) = screen.pointed(tile.spot, (at.x, at.y));
        }
        None => {
          let Ok(()) = screen.nothing_pointed();
        }
      },
      (Equivalence::Equal, _, _)
      | (Equivalence::Different, Some(_), _)
      | (Equivalence::Different, None, None) => {}
    }

    Ok(())
  }

  fn focused_tile(&self, screen: &Screen) -> Result<Option<&Tile>, Never> {
    let Ok(shows) = screen.shows();

    match shows {
      Shows::Unhighlighted => Ok(None),
      Shows::AHighlight => Identity::<Option<(Spot, Carried)>>::SCHEMA
        .first_by_key(
          &self.drawing.touching,
          &Some((screen.here, Carried::No)),
          |tile| match tile.plate.size.width.min(tile.plate.size.height) {
            4.. => Some((tile.spot, tile.carried)),
            _ => None,
          },
        )
        .run(&mut ()),
    }
  }

  fn update_focus(
    &mut self,
    surface: &mut Surface,
    screen: &Screen,
    wears: &Wears,
    refresh: Refresh,
  ) -> Result<(), SurfaceError> {
    let Ok(focus) = self.focused_tile(screen);
    let focused = focus.map(|tile| tile.spot);

    let Ok(refresh_change) = match refresh {
      Refresh::Grid => Ok(Equivalence::Different),
      Refresh::Highlight => Identity::SCHEMA.equivalent(&self.focus, &focused),
    };

    match refresh_change {
      Equivalence::Different => {
        let Ok(highlight) = focus.map(|tile| highlight(tile, wears)).transpose();
        self.show(surface, highlight.as_ref(), refresh)?;
        self.focus = focused;
      }
      Equivalence::Equal => {}
    }

    Ok(())
  }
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
      let inset = plate.round.0.within_limits_divide(3);
      let Ok(step) = out(inset);
      let inside = Panel {
        at: Point {
          x: plate.at.x.within_limits_add(step),
          y: plate.at.y.within_limits_add(step),
        },
        size: Size {
          width: plate
            .size
            .width
            .within_limits_subtract(inset.within_limits_multiply(2)),
          height: plate
            .size
            .height
            .within_limits_subtract(inset.within_limits_multiply(2)),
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
    self.show_grid(surface, refresh)?;

    self.show_highlight(surface, highlight)
  }

  fn show_grid(&mut self, surface: &mut Surface, refresh: Refresh) -> Result<(), SurfaceError> {
    match (self.layer, refresh) {
      (LayerSupport::Available, Refresh::Grid) => {
        let Ok(()) = surface.perform(Surface::clear_layer());
        let Ok(paint) = painter(self.scene.size, &self.drawing.shapes, NAMESPACE);
        surface.perform(Surface::redraw(paint))
      }
      (LayerSupport::Available, Refresh::Highlight) | (LayerSupport::Unavailable, _) => Ok(()),
    }
  }

  fn show_highlight(
    &mut self,
    surface: &mut Surface,
    highlight: Option<&Highlight>,
  ) -> Result<(), SurfaceError> {
    match (self.layer, highlight) {
      (LayerSupport::Available, Some(highlight_2)) => self.draw_layer(surface, highlight_2),
      (LayerSupport::Available, None) => {
        let Ok(()) = surface.perform(Surface::clear_layer());

        Ok(())
      }
      (LayerSupport::Unavailable, _) => self.redraw_with(surface, highlight),
    }
  }

  fn draw_layer(
    &mut self,
    surface: &mut Surface,
    highlight: &Highlight,
  ) -> Result<(), SurfaceError> {
    let visible = surface.perform(Surface::draw_layer(
      highlight.part,
      |pixels, device, _scale| {
        let frame = Frame {
          device,
          points: highlight.part.size,
        };

        match console_panel_user_interface::ui::painting::onto_region(
          pixels,
          frame,
          &highlight.shapes,
          highlight.part.at,
        ) {
          Ok(()) => {}
          Err(fault) => console_core_logging::warn!("console-home: {fault}"),
        }

        Ok(())
      },
    ))?;

    match visible {
      Visible::Yes => Ok(()),
      Visible::NotYet => self.layer_failed(surface, highlight),
    }
  }

  fn layer_failed(
    &mut self,
    surface: &mut Surface,
    highlight: &Highlight,
  ) -> Result<(), SurfaceError> {
    let Ok(()) = surface.perform(Surface::clear_layer());
    self.layer = LayerSupport::Unavailable;

    self.redraw_with(surface, Some(highlight))
  }

  fn redraw_with(
    &self,
    surface: &mut Surface,
    highlight: Option<&Highlight>,
  ) -> Result<(), SurfaceError> {
    let mut shapes = self.drawing.shapes.clone();

    match highlight {
      Some(highlight_3) => shapes.extend_from_slice(&highlight_3.shapes),
      None => {}
    }

    let Ok(paint) = painter(self.scene.size, &shapes, NAMESPACE);

    surface.perform(Surface::redraw(paint))
  }
}

fn turned(
  mut turning: Turning,
  around: Around<'_>,
  services: &mut impl Services,
) -> Result<Step<Turning, ()>, Never> {
  let Ok(now) = services.clock().now();
  let Ok(()) = turning.pointer_input(now, services);
  let Ok(()) = turning.redraw(around.wears, now, services);

  match turning.wait_for_input(around, services) {
    Ok(woke) => turned_ready(turning, around, woke, services),
    Err(fault) => {
      eprintln!("console-home: {fault}");

      Ok(Step::Halt(()))
    }
  }
}

fn turned_ready(
  turning: Turning,
  around: Around<'_>,
  woke: Vec<Watching>,
  services: &mut impl Services,
) -> Result<Step<Turning, ()>, Never> {
  let Ok(closed) = turning.surface.closed();

  match closed {
    Closed::Yes => Ok(Step::Halt(())),
    Closed::No => turned_open(turning, around, woke, services),
  }
}

fn turned_open(
  mut turning: Turning,
  around: Around<'_>,
  woke: Vec<Watching>,
  services: &mut impl Services,
) -> Result<Step<Turning, ()>, Never> {
  for what in woke {
    let Ok(step) = turning.watch(what, around, services);

    match step {
      WatchStep::Halt => return Ok(Step::Halt(())),
      WatchStep::Again => {}
    }
  }

  Ok(Step::Again(turning))
}

enum WatchStep {
  Halt,
  Again,
}

impl Turning {
  fn watch(
    &mut self,
    what: Watching,
    around: Around<'_>,
    services: &mut impl Services,
  ) -> Result<WatchStep, Never> {
    match what {
      Watching::Signal => Ok(WatchStep::Halt),
      Watching::Subscriber => {
        let Ok(()) = self.read_controller(around.listening, services);

        Ok(WatchStep::Again)
      }
      Watching::Searching => {
        let Ok(()) = self.read_search_results(services);

        Ok(WatchStep::Again)
      }
      Watching::AppsChanged | Watching::Stirred => self.watch_rest(what, services),
    }
  }

  fn watch_rest(
    &mut self,
    what: Watching,
    services: &mut impl Services,
  ) -> Result<WatchStep, Never> {
    match what {
      Watching::AppsChanged => {
        let Ok(()) = self.applications_changed(services);

        Ok(WatchStep::Again)
      }
      Watching::Stirred => {
        let Ok(()) = self.refresh_workspace(services);

        Ok(WatchStep::Again)
      }
      Watching::Signal | Watching::Subscriber | Watching::Searching => Ok(WatchStep::Again),
    }
  }
}

impl Turning {
  fn pointer_input(&mut self, now: Instant, services: &mut impl Services) -> Result<(), Never> {
    let timestamp = now.time_since_or_zero(self.started);
    let Ok(events) = self.surface.pointer_events();
    let screen = &mut self.screen;
    let touching: &[Tile] = match self.drew.as_ref() {
      Some(frame) => &frame.drawing.touching,
      None => &[],
    };

    for event in events {
      let Ok(gesture) = screen.gestures.observe(event, timestamp);

      let Ok(()) = pointer_event(screen, touching, event, gesture, services);
    }

    let Ok(held) = screen.gestures.poll(timestamp);
    let on = screen.finger_on;

    gestured(screen, held, on, services)
  }
}

fn pointer_event(
  screen: &mut Screen,
  touching: &[Tile],
  event: PointerEvent,
  gesture: Option<Gesture>,
  services: &mut impl Services,
) -> Result<(), Never> {
  match event {
    PointerEvent::Moved { at } => wandered(screen, touching, at),
    PointerEvent::Down { at } => pointer_down(screen, touching, at),
    PointerEvent::Up => {
      let on = screen.finger_on.take();

      gestured(screen, gesture, on, services)
    }
    PointerEvent::Left
    | PointerEvent::Cancelled
    | PointerEvent::Pinched { .. }
    | PointerEvent::Scrolled { .. } => pointer_rest(screen, event),
  }
}

fn pointer_down(screen: &mut Screen, touching: &[Tile], at: (f64, f64)) -> Result<(), Never> {
  let Ok(on) = hit(touching, at);
  let on_2 = on.map(|spot| Spot {
    pane: screen.here.pane,
    ..spot
  });

  screen.finger_on = on_2;

  Ok(())
}

fn pointer_rest(screen: &mut Screen, event: PointerEvent) -> Result<(), Never> {
  match event {
    PointerEvent::Left | PointerEvent::Cancelled => {
      screen.finger_on = None;

      screen.nothing_pointed()
    }
    PointerEvent::Pinched { .. } => {
      screen.finger_on = None;

      Ok(())
    }
    PointerEvent::Scrolled { .. } => Ok(()),
    PointerEvent::Moved { .. } | PointerEvent::Down { .. } | PointerEvent::Up => Ok(()),
  }
}

impl Turning {
  fn redraw(
    &mut self,
    wears: &Wears,
    now: Instant,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok(logical) = self.surface.logical();

    match logical {
      Some(logical_2) => self.redraw_logical(logical_2, wears, now, services),
      None => {
        self.drew = None;

        Ok(())
      }
    }
  }

  fn redraw_logical(
    &mut self,
    logical: Size<u32>,
    wears: &Wears,
    now: Instant,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok(across) = out(logical.width);
    let Ok(down) = out(logical.height);

    match self.room.cmp(&(across, down)) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        let Ok(()) = self.screen.reshaped(services);
      }
    }

    self.room = (across, down);

    match present(
      &mut self.surface,
      &mut self.drew,
      &mut self.screen,
      PresentAsk {
        wears,
        size: logical,
        room: self.room,
        now,
      },
      services,
    ) {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("console-home: {fault}"),
    }

    Ok(())
  }

  fn wait_for_input(
    &mut self,
    around: Around<'_>,
    services: &mut impl Services,
  ) -> Result<Vec<Watching>, SurfaceError> {
    let retry = self.drew.as_ref().and_then(|frame| frame.retry);
    let Ok(clock_reading) = services.clock().now();
    let Ok(until) = until(
      &self.screen,
      retry,
      clock_reading,
      clock_reading.time_since_or_zero(self.started),
    );
    let Ok(active) = self.searching.current();
    let watching: Vec<_> = [
      around
        .stopping
        .as_ref()
        .map(|fd| (Watching::Signal, fd.as_fd())),
      around
        .listening
        .as_ref()
        .map(|socket| (Watching::Subscriber, socket.as_fd())),
      self
        .app_changes
        .as_ref()
        .map(|changes| (Watching::AppsChanged, changes.reading.as_fd())),
      active.map(|search| (Watching::Searching, search.wake.as_fd())),
      self
        .stirring
        .as_ref()
        .map(|fd| (Watching::Stirred, fd.reading.as_fd())),
    ]
    .into_iter()
    .flatten()
    .collect();

    let also: Vec<BorrowedFd<'_>> = watching.iter().map(|(_, fd)| *fd).collect();

    self.surface.perform(Surface::wait(&also, until))?;

    let Ok(ready) = ready(&also, services.polling());

    Ok(
      ready
        .iter()
        .flat_map(|which| {
          let Ok(at) = index(*which);

          watching.get(at).map(|(what, _)| *what)
        })
        .collect(),
    )
  }

  fn read_controller(
    &mut self,
    listening: &Option<UnixDatagram>,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let said = match listening.as_ref() {
      Some(socket) => {
        let Ok(said) = listened(socket);

        said
      }
      None => None,
    };

    match said {
      Some(said_2) => {
        let Ok(()) = self.surface.external_input();
        self.screen.handle_input(said_2, services)
      }
      None => Ok(()),
    }
  }

  fn read_search_results(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let Ok(active) = self.searching.current();
    let job = match active {
      Some(job) => job,
      None => return Ok(()),
    };
    let Ok(result) = found_more(&mut self.screen, job, &self.searching, services);
    self.change_search(search::Request::Result(result), services)
  }

  fn applications_changed(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let changes = match &self.app_changes {
      Some(changes) => changes,
      None => return Ok(()),
    };
    let Ok(heard) = stirred(&changes.reading);

    match heard {
      Stirring::Active => self.change_search(search::Request::Refresh, services),
      Stirring::Gone => {
        self.app_changes = None;
        Ok(())
      }
    }
  }

  fn change_search(
    &mut self,
    request: search::Request<AppSearch>,
    services: &mut impl Services,
  ) -> Result<(), Never> {
    let Ok(turn) = search::State::transition(std::mem::take(&mut self.searching), request);
    let Ok(updated) = drive_search(turn, services);
    self.searching = updated;
    Ok(())
  }

  fn refresh_workspace(&mut self, services: &mut impl Services) -> Result<(), Never> {
    let Ok(state) = match self.stirring.as_ref() {
      Some(hear) => stirred(&hear.reading),
      None => Ok(Stirring::Gone),
    };

    match state {
      Stirring::Active => {}
      Stirring::Gone => self.stirring = None,
    }

    let Ok(()) = self
      .screen
      .settle(&mut self.surface, &mut self.drew, services);

    self.screen.reread(services)
  }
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
  fn the_compositor_relay_stops_being_watched_when_its_writer_closes() -> io::Result<()> {
    let latch::Latch {
      waiting: hear,
      saying: tell,
    } = latch::LocalWakeups::run(latch::pipe())?;

    assert_eq!(stirred(&hear), Ok(Stirring::Active));

    run_shared(latch::signal(), &tell)?;
    drop(tell);

    assert_eq!(stirred(&hear), Ok(Stirring::Active));
    assert_eq!(stirred(&hear), Ok(Stirring::Gone));

    Ok(())
  }

  #[test]
  fn a_search_that_has_told_everything_it_found_is_finished_and_not_ready_forever()
  -> io::Result<()> {
    let latch::Latch {
      waiting: hear,
      saying: tell,
    } = latch::LocalWakeups::run(latch::pipe())?;

    assert_eq!(read_search(&hear), Ok(Search::Going));

    run_shared(latch::signal(), &tell)?;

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
