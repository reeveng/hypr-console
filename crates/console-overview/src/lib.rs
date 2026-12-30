//! The overview: every place at once, and a finger's way of arranging them.
//!
//! A window is not moved from where it is used. A touch on a window is the
//! app's, and nothing below the compositor can take it back once the app has
//! it -- only the compositor can say `wl_touch.cancel`, which is how an iPad
//! claims a finger late. So windows are arranged where every touch is already
//! ours, which is the answer iPad's App Switcher, Android's Recents and GNOME's
//! overview all give: swipe up from the bottom edge, and each place is a card
//! with its windows standing in it the way they stand on the screen.
//!
//! Drag a window to a + on the same desktop or another one. The side
//! targets create columns, and the top and bottom targets extend a stack.
//! Drag a divider to resize. The last card creates a desktop, and the top
//! band closes the held window. Tap a window to visit it or empty space
//! to dismiss Overview.
//!
//! This file is the arithmetic: what fits, what a point lands on, what a drop
//! means and what the compositor is asked for. The binary draws what it says
//! and carries it out.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;

pub mod pictures {
  pub use console_compositor::thumbnails::{Capture, Unpictured, take};
}

use console_core_computer_concepts::Equality;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use console_compositor::{
  Coordinates, Direction, Operation, Script, Window, WindowAction, WindowChange,
};
use console_core_color::palette::Wearing;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, index, whole_i32, whole_u32};
use console_core_pointer::{EDGE_SWIPE, LogicalPixelRadius, Swipe, Travel, swipe, travel};
use console_core_shapes::{Edge, Panel, Pixels, Round, Shape, Text};

mod painting;
use console_core_walking::{Ring, Step};
pub use painting::Painting;

pub const EDGE: u32 = 10;

const SLOP: LogicalPixelRadius<f64> = LogicalPixelRadius(12.0);

const MARGIN: f64 = 32.0;

const GAP: f64 = 24.0;

const ACROSS: u32 = 3;

const NAME_TALL: f64 = 40.0;

const CLOSE_TALL: f64 = 72.0;

const CLOSE_WIDE: f64 = 280.0;

const REACH: f64 = 16.0;

const CARRIED: f64 = 0.6;

const TOUCHING: f64 = 4.0;

const CARD_ROUND: u32 = 16;

const TILE_ROUND: u32 = 8;

const CARD_EDGE: u32 = 2;

const EMPTY_PLACE: &str = "empty";

pub const CLOSE: &str = "Close";

pub const NEW: &str = "New Desktop";

const PLUS: &str = "+";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlaceId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
  pub id: PlaceId,
  pub windows: Vec<Window>,
}

pub fn places(open: Vec<Window>) -> Result<Vec<Place>, Never> {
  let mut by_place: BTreeMap<PlaceId, Vec<Window>> = BTreeMap::new();

  for window in open {
    let placed = match ::core::cmp::PartialOrd::partial_cmp(&(window.workspace), &(0)) {
      Some(::core::cmp::Ordering::Greater) => Some(PlaceId(window.workspace)),
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => None,
    };

    match placed {
      Some(id) => by_place.entry(id).or_default().push(window),
      None => {}
    }
  }

  Ok(
    by_place
      .into_iter()
      .map(|(id, mut windows)| {
        windows.sort_by_key(|window| window.at);

        Place { id, windows }
      })
      .collect(),
  )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
  pub at: Point<f64>,
  pub size: Size<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
  Yes,
  No,
}

impl From<bool> for Holds {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

impl Frame {
  pub fn holds(&self, at: Point<f64>) -> Result<Holds, Never> {
    let inside = [
      (self.at.x..self.at.x + self.size.width, at.x),
      (self.at.y..self.at.y + self.size.height, at.y),
    ]
    .into_iter()
    .all(|(range, position)| range.contains(&position));

    Ok(Holds::from(inside))
  }

  pub fn moved(&self, by: Point<f64>) -> Result<Frame, Never> {
    Ok(Frame {
      at: Point {
        x: self.at.x + by.x,
        y: self.at.y + by.y,
      },
      size: self.size,
    })
  }

  fn panel(
    &self,
    round: u32,
    fill: console_core_color::Oklch,
    edge: Edge,
  ) -> Result<Panel, Never> {
    let Ok(across) = whole_i32(self.at.x);
    let Ok(down) = whole_i32(self.at.y);
    let Ok(wide) = whole_u32(self.size.width);
    let Ok(tall) = whole_u32(self.size.height);

    Ok(Panel {
      at: Point { x: across, y: down },
      size: Size {
        width: wide,
        height: tall,
      },
      round: Round(round),
      fill,
      edge,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
  Place(PlaceId),
  New,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
  pub address: String,
  pub class: String,
  pub frame: Frame,
}

mod arrange;
pub use arrange::{Axis, Divider};
use arrange::{controls, dividers_of, marker_drop};

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
  pub target: Target,
  pub frame: Frame,
  pub tiles: Vec<Tile>,
  pub dividers: Vec<Divider>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Overview {
  pub cards: Vec<Card>,
  pub close: Frame,
  pub shrink: Shrink,
  pub room: Size<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the wrapped value is the dimensionless ratio of a card's width to the desktop width"
  )
)]
pub struct Shrink(f64);

#[derive(Debug, Clone, Copy, PartialEq)]
struct Grid {
  columns: u32,
  card: Size<f64>,
  origin: Point<f64>,
}

fn grid(cards: u32, room: Size<f64>) -> Result<Grid, Never> {
  let aspect = room.height / room.width.max(1.0);
  let across = cards.clamp(1, ACROSS);
  let rows = cards.div_ceil(across).max(1);
  let wide = f64::from(across);
  let tall = f64::from(rows);
  let above = MARGIN + CLOSE_TALL + GAP;
  let width_room = room.width - MARGIN * 2.0 - GAP * (wide - 1.0);
  let height_room = room.height - above - MARGIN;
  let by_width = width_room / wide * aspect;
  let by_height = (height_room - GAP * (tall - 1.0)) / tall - NAME_TALL;
  let card_tall = by_width.min(by_height).max(0.0);
  let card_wide = card_tall / aspect.max(f64::EPSILON);
  let grid_wide = card_wide * wide + GAP * (wide - 1.0);
  let grid_tall = (card_tall + NAME_TALL) * tall + GAP * (tall - 1.0);

  Ok(Grid {
    columns: across,
    card: Size {
      width: card_wide,
      height: card_tall,
    },
    origin: Point {
      x: (room.width - grid_wide) / 2.0,
      y: above + (height_room - grid_tall) / 2.0,
    },
  })
}

pub fn points(size: Size<u32>) -> Result<Size<f64>, Never> {
  Ok(Size {
    width: f64::from(size.width),
    height: f64::from(size.height),
  })
}

pub fn overview(places: &[Place], screen: Size<u32>) -> Result<Overview, Never> {
  let Ok(room) = points(screen);
  let Ok(count) = fitted::<_, u32>(places.len());
  let Ok(laid) = grid(count.within_limits_add(1), room);
  let shrink = Shrink(laid.card.width / room.width.max(1.0));

  let targets = places.iter().map(Some).chain(std::iter::once(None));

  let cards = (0u32..)
    .zip(targets)
    .map(|(position, place)| {
      let Ok(frame) = cell(laid, position);
      let Ok(card) = card_for(place, frame, shrink);

      card
    })
    .collect();

  let close = Frame {
    at: Point {
      x: (room.width - CLOSE_WIDE) / 2.0,
      y: MARGIN,
    },
    size: Size {
      width: CLOSE_WIDE,
      height: CLOSE_TALL,
    },
  };

  Ok(Overview {
    cards,
    close,
    shrink,
    room,
  })
}

fn cell(laid: Grid, position: u32) -> Result<Frame, Never> {
  let (column, row) = match (
    position.checked_rem(laid.columns),
    position.checked_div(laid.columns),
  ) {
    (Some(column), Some(row)) => (column, row),
    (None, _) | (_, None) => (position, 0),
  };

  Ok(Frame {
    at: Point {
      x: laid.origin.x + f64::from(column) * (laid.card.width + GAP),
      y: laid.origin.y + f64::from(row) * (laid.card.height + NAME_TALL + GAP),
    },
    size: laid.card,
  })
}

fn card_for(place: Option<&Place>, frame: Frame, shrink: Shrink) -> Result<Card, Never> {
  Ok(match place {
    Some(place_2) => {
      let tiles: Vec<Tile> = place_2
        .windows
        .iter()
        .map(|window| {
          let Ok(tile) = tile_for(window, frame, shrink);

          tile
        })
        .collect();
      let Ok(dividers) = dividers_of(&tiles);

      Card {
        target: Target::Place(place_2.id),
        frame,
        tiles,
        dividers,
      }
    }
    None => Card {
      target: Target::New,
      frame,
      tiles: Vec::new(),
      dividers: Vec::new(),
    },
  })
}

fn tile_for(window: &Window, card: Frame, Shrink(shrink): Shrink) -> Result<Tile, Never> {
  let Ok(across) = window.at.0.float();
  let Ok(down) = window.at.1.float();
  let Ok(wide) = window.size.0.float();
  let Ok(tall) = window.size.1.float();

  Ok(Tile {
    address: window.address.clone(),
    class: window.first_class.clone(),
    frame: Frame {
      at: Point {
        x: card.at.x + across * shrink,
        y: card.at.y + down * shrink,
      },
      size: Size {
        width: wide * shrink,
        height: tall * shrink,
      },
    },
  })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
  Divider(Divider),
  Tile {
    address: String,
    from: PlaceId,
    frame: Frame,
  },
  Card(Target),
  Close,
  None,
}

pub fn hit(overview: &Overview, at: Point<f64>) -> Result<Hit, Never> {
  let on_card = overview.cards.iter().find_map(|card| {
    let Ok(found) = hit_card(card, at);

    found
  });

  let on_close = match ::core::cmp::PartialOrd::partial_cmp(
    &(at.y),
    &(overview.close.at.y + overview.close.size.height + GAP),
  ) {
    Some(::core::cmp::Ordering::Less) => Holds::Yes,
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => Holds::No,
  };

  Ok(match (on_card, on_close) {
    (Some(found), Holds::Yes | Holds::No) => found,
    (None, Holds::Yes) => Hit::Close,
    (None, Holds::No) => Hit::None,
  })
}

fn hit_card(card: &Card, at: Point<f64>) -> Result<Option<Hit>, Never> {
  let Ok(inside) = card.frame.holds(at);

  Ok(match inside {
    Holds::No => None,
    Holds::Yes => {
      let Ok(within) = hit_within(card, at);

      Some(within)
    }
  })
}

fn hit_within(card: &Card, at: Point<f64>) -> Result<Hit, Never> {
  let divider = card
    .dividers
    .iter()
    .find(|divider| divider.band.holds(at) == Ok(Holds::Yes));
  let tile = card.tiles.iter().find(|tile| {
    let Ok(inside) = tile.frame.holds(at);

    inside == Holds::Yes
  });

  Ok(match (divider, tile, card.target) {
    (Some(divider_2), _, Target::Place(_) | Target::New) => Hit::Divider(divider_2.clone()),
    (None, Some(tile_2), Target::Place(from)) => Hit::Tile {
      address: tile_2.address.clone(),
      from,
      frame: tile_2.frame,
    },
    (None, Some(_) | None, target) => Hit::Card(target),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
  Above,
  Below,
  Left,
  Right,
}

impl Side {
  pub fn nearest(frame: Frame, at: Point<f64>) -> Result<Side, Never> {
    let across = ((at.x - frame.at.x) / frame.size.width.max(f64::EPSILON)).clamp(0.0, 1.0);
    let down = ((at.y - frame.at.y) / frame.size.height.max(f64::EPSILON)).clamp(0.0, 1.0);
    let (_, side) = [
      (1.0 - across, Side::Right),
      (down, Side::Above),
      (1.0 - down, Side::Below),
    ]
    .into_iter()
    .fold(
      (across, Side::Left),
      |nearer, next| match ::core::cmp::PartialOrd::partial_cmp(&(next.0), &(nearer.0)) {
        Some(::core::cmp::Ordering::Less) => next,
        Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => nearer,
      },
    );

    Ok(side)
  }

  pub fn half(self, frame: Frame) -> Result<Frame, Never> {
    let wide = frame.size.width / 2.0;
    let tall = frame.size.height / 2.0;

    Ok(match self {
      Side::Above => Frame {
        at: frame.at,
        size: Size {
          width: frame.size.width,
          height: tall,
        },
      },
      Side::Below => Frame {
        at: Point {
          x: frame.at.x,
          y: frame.at.y + tall,
        },
        size: Size {
          width: frame.size.width,
          height: tall,
        },
      },
      Side::Left => Frame {
        at: frame.at,
        size: Size {
          width: wide,
          height: frame.size.height,
        },
      },
      Side::Right => Frame {
        at: Point {
          x: frame.at.x + wide,
          y: frame.at.y,
        },
        size: Size {
          width: wide,
          height: frame.size.height,
        },
      },
    })
  }

  fn direction(self) -> Result<Direction, Never> {
    Ok(match self {
      Side::Above => Direction::Up,
      Side::Below => Direction::Down,
      Side::Left => Direction::Left,
      Side::Right => Direction::Right,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drop {
  Onto(PlaceId),
  Beside {
    window: String,
    side: Side,
    below: Vec<String>,
  },
  New,
  Close,
  Back,
}

pub fn dropped(overview: &Overview, moving: &str, at: Point<f64>) -> Result<Drop, Never> {
  let source = match overview
    .cards
    .iter()
    .flat_map(|card| card.tiles.iter().map(move |tile| (card.target, tile)))
    .find(|(_, tile)| tile.address == moving)
  {
    Some((origin, _)) => origin,
    None => return Ok(Drop::Back),
  };

  let marker = overview.cards.iter().find_map(|card| {
    let Ok(target) = marker_drop(card, moving, at);
    target
  });

  match marker {
    Some(placement) => Ok(placement),
    None => drop_at(overview, moving, source, at),
  }
}

fn drop_at(
  overview: &Overview,
  moving: &str,
  source: Target,
  at: Point<f64>,
) -> Result<Drop, Never> {
  let Ok(landed) = hit(overview, at);

  match landed {
    Hit::Close => Ok(Drop::Close),
    Hit::None => Ok(Drop::Back),
    Hit::Card(target) => target.drop_from(source),
    Hit::Tile { address, frame, .. } => {
      let Ok(side) = Side::nearest(frame, at);
      dropped_for_tile(moving, address, side)
    }
    Hit::Divider(_) => divider_drop(overview, source, at),
  }
}

fn divider_drop(overview: &Overview, source: Target, at: Point<f64>) -> Result<Drop, Never> {
  let containing = overview
    .cards
    .iter()
    .find(|card| card.frame.holds(at) == Ok(Holds::Yes));

  match containing {
    Some(card) => card.target.drop_from(source),
    None => Ok(Drop::Back),
  }
}

impl Target {
  fn drop_from(self, source: Target) -> Result<Drop, Never> {
    Ok(match self {
      Target::New => Drop::New,
      Target::Place(id) => match Equality::from(source == self) {
        Equality::Equal => Drop::Back,
        Equality::Unequal => Drop::Onto(id),
      },
    })
  }
}

fn dropped_for_tile(moving: &str, address: String, side: Side) -> Result<Drop, Never> {
  Ok(match Equality::from(address == moving) {
    Equality::Equal => Drop::Back,
    Equality::Unequal => Drop::Beside {
      window: address,
      side,
      below: Vec::new(),
    },
  })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
  pub from: Point<f64>,
  pub at: Point<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wandered {
  Yes,
  No,
}

impl Stroke {
  pub fn swipe(&self) -> Result<Option<Swipe>, Never> {
    swipe(
      (self.from.x, self.from.y),
      (self.at.x, self.at.y),
      EDGE_SWIPE,
    )
  }

  pub fn wandered(&self) -> Result<Wandered, Never> {
    let Ok(travelled) = travel((self.from.x, self.from.y), (self.at.x, self.at.y), SLOP);

    Ok(match travelled {
      Travel::Outside => Wandered::Yes,
      Travel::Within | Travel::Unknown => Wandered::No,
    })
  }

  pub fn by(&self) -> Result<Point<f64>, Never> {
    Ok(Point {
      x: self.at.x - self.from.x,
      y: self.at.y - self.from.y,
    })
  }
}

pub fn landing(overview: &Overview, held: &Dragged) -> Result<Option<Frame>, Never> {
  let Ok(landed) = dropped(overview, &held.address, held.stroke.at);
  let card_of = |wanted: Target| {
    overview
      .cards
      .iter()
      .find(|card| card.target == wanted)
      .map(|card| card.frame)
  };

  Ok(match landed {
    Drop::Beside {
      window,
      side,
      below,
    } => {
      let under = overview
        .cards
        .iter()
        .flat_map(|card| card.tiles.iter())
        .find(|tile| tile.address == window);

      {
        let Ok(selected_under) = landing_under(overview, side, &below, under);
        selected_under
      }
    }
    Drop::Onto(id) => card_of(Target::Place(id)),
    Drop::New => card_of(Target::New),
    Drop::Close | Drop::Back => None,
  })
}

fn landing_under(
  overview: &Overview,
  side: Side,
  below: &[String],
  under: Option<&Tile>,
) -> Result<Option<Frame>, Never> {
  Ok(under.map(|tile| {
    let mut frame = tile.frame;
    let bottom = below.last().and_then(|address| {
      overview
        .cards
        .iter()
        .flat_map(|card| card.tiles.iter())
        .find(|candidate| candidate.address == *address)
    });

    match bottom {
      Some(last) => frame.size.height = last.frame.at.y + last.frame.size.height - frame.at.y,
      None => {}
    }

    let Ok(half) = side.half(frame);

    half
  }))
}

#[doc = "Dwindle splits a leaf, so reattach the stack beneath its original top window to preserve the column height."]
pub fn carried(address: &str, drop: Drop) -> Result<Option<Script>, Never> {
  let script = match drop {
    Drop::Onto(PlaceId(id)) => Script::operations(&[Operation::ChangeWindow {
      address,
      change: WindowChange::MoveToWorkspace(&id.to_string()),
    }]),
    Drop::Beside {
      window,
      side,
      below,
    } => {
      return place_beside(address, &window, side, &below);
    }
    Drop::New => Script::operations(&[Operation::ChangeWindow {
      address,
      change: WindowChange::MoveToWorkspace(EMPTY_PLACE),
    }]),
    Drop::Close => Script::operations(&[Operation::Window {
      address,
      action: WindowAction::Close,
    }]),
    Drop::Back => return Ok(None),
  };

  script.map(Some)
}

fn place_beside(
  address: &str,
  window: &String,
  side: Side,
  below: &[String],
) -> Result<Option<Script>, Never> {
  let Ok(direction) = side.direction();
  let mut operations = vec![Operation::PlaceBeside {
    address,
    anchor: window,
    side: direction,
  }];

  for stacked in below.iter().rev() {
    operations.push(Operation::PlaceBeside {
      address: stacked,
      anchor: window,
      side: Direction::Down,
    });
  }

  Script::operations(&operations).map(Some)
}

pub fn resized(overview: &Overview, divider: &Divider, stroke: Stroke) -> Result<Script, Never> {
  let Ok(by) = divider.displacement(stroke);
  let scale = overview.shrink.0.max(f64::EPSILON);
  let Ok(across) = whole_i32(by.x / scale);
  let Ok(down) = whole_i32(by.y / scale);

  Script::operations(&[Operation::ChangeWindow {
    address: &divider.window,
    change: WindowChange::Resize {
      x: i64::from(across),
      y: i64::from(down),
      coordinates: Coordinates::Relative,
    },
  }])
}

pub fn activate(
  activation: console_draw_surface::Activation<&Hit>,
  focused: Option<&Hit>,
) -> Result<Chose, Never> {
  let target = {
    let Ok(optional_target) = activation.resolve(|| focused, Some);

    match optional_target {
      Some(matched_target) => matched_target,
      ::core::option::Option::None => return Ok(Chose::Stay),
    }
  };

  let Ok(request) = gone_to(target);

  Ok(match (request, target) {
    (Some(lua), _) => Chose::AskAndPutAway(lua),
    (None, Hit::Divider(_) | Hit::Card(_)) => Chose::Stay,
    (None, Hit::Tile { .. } | Hit::Close | Hit::None) => Chose::PutAway,
  })
}

pub fn gone_to(hit: &Hit) -> Result<Option<Script>, Never> {
  let script = match hit {
    Hit::Tile { address, .. } => Script::operations(&[Operation::Window {
      address,
      action: WindowAction::Focus,
    }]),
    Hit::Card(Target::Place(PlaceId(id))) => {
      Script::operations(&[Operation::FocusWorkspace(&id.to_string())])
    }
    Hit::Card(Target::New) => Script::operations(&[Operation::FocusWorkspace(EMPTY_PLACE)]),
    Hit::Divider(_) | Hit::Close | Hit::None => return Ok(None),
  };

  script.map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
  Left,
  Right,
  Up,
  Down,
  Choose,
  More,
  Back,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aim {
  Card(u32),
  Close,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Choosing {
  Untouched,
  Window(u32),
  Carrying(Carried),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
  pub address: String,
  pub from: PlaceId,
  pub frame: Frame,
  pub aim: Aim,
  pub home: u32,
  pub was: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chose {
  Stay,
  Ask(Script),
  AskAndPutAway(Script),
  PutAway,
}

#[derive(Debug, Clone, PartialEq)]
struct Standing {
  place: PlaceId,
  card: u32,
  tile: Tile,
}

fn every_window(overview: &Overview) -> Result<Vec<Standing>, Never> {
  Ok(
    (0u32..)
      .zip(overview.cards.iter())
      .flat_map(|(card, shown)| {
        let place = match shown.target {
          Target::Place(place) => Some(place),
          Target::New => None,
        };

        shown.tiles.iter().flat_map(move |tile| {
          place.map(|place_2| Standing {
            place: place_2,
            card,
            tile: tile.clone(),
          })
        })
      })
      .collect(),
  )
}

pub fn chose(
  overview: &Overview,
  choosing: &Choosing,
  key: Key,
) -> Result<(Choosing, Chose), Never> {
  match choosing {
    Choosing::Untouched => untouched(key),
    Choosing::Window(at) => browse(overview, *at, key),
    Choosing::Carrying(carried) => carry(overview, carried, key),
  }
}

fn untouched(key: Key) -> Result<(Choosing, Chose), Never> {
  Ok(match key {
    Key::Back => (Choosing::Untouched, Chose::PutAway),
    Key::Left | Key::Right | Key::Up | Key::Down | Key::Choose | Key::More => {
      (Choosing::Window(0), Chose::Stay)
    }
  })
}

fn browse(overview: &Overview, at: u32, key: Key) -> Result<(Choosing, Chose), Never> {
  let Ok(windows) = every_window(overview);
  let Ok(available) = Ring::of(&windows);
  let ring = match available {
    Some(value) => value,
    None => {
      let Ok((_, action)) = untouched(key);
      return Ok((Choosing::Untouched, action));
    }
  };
  let Ok(here) = ring.at(at);
  let Ok(position) = index(here);

  match key {
    Key::Left => browse_step(ring, here, Step::Back),
    Key::Right => browse_step(ring, here, Step::Forward),
    Key::Back | Key::Up | Key::Down | Key::Choose | Key::More => {
      window_action(windows.get(position), here, key)
    }
  }
}

fn browse_step(ring: Ring, here: u32, step: Step) -> Result<(Choosing, Chose), Never> {
  let Ok(next) = ring.step(here, step);
  Ok((Choosing::Window(next), Chose::Stay))
}

fn window_action(
  standing: Option<&Standing>,
  here: u32,
  key: Key,
) -> Result<(Choosing, Chose), Never> {
  Ok(match (key, standing) {
    (Key::Back, _) => (Choosing::Window(here), Chose::PutAway),
    (Key::Choose, Some(selected)) => {
      let target = Hit::Tile {
        address: selected.tile.address.clone(),
        from: selected.place,
        frame: selected.tile.frame,
      };
      let Ok(went) = activate(console_draw_surface::Activation::Focused, Some(&target));

      (Choosing::Window(here), went)
    }
    (Key::More, Some(selected)) => (
      Choosing::Carrying(Carried {
        address: selected.tile.address.clone(),
        from: selected.place,
        frame: selected.tile.frame,
        aim: Aim::Card(selected.card),
        home: selected.card,
        was: here,
      }),
      Chose::Stay,
    ),
    (Key::Left | Key::Right | Key::Up | Key::Down, _) | (Key::Choose | Key::More, None) => {
      (Choosing::Window(here), Chose::Stay)
    }
  })
}

fn carry(overview: &Overview, carried: &Carried, key: Key) -> Result<(Choosing, Chose), Never> {
  match key {
    Key::Choose => {
      let Ok(drop) = aim_dropped(overview, carried, carried.aim);
      let Ok(asked) = carried_to(&carried.address, drop);

      Ok((Choosing::Window(carried.was), asked))
    }
    Key::Back => Ok((Choosing::Window(carried.was), Chose::Stay)),
    Key::Left | Key::Right | Key::Up | Key::Down | Key::More => {
      let Ok(cards) = Ring::of(&overview.cards);
      let Ok(aim) = carried.aim_at(key, cards);
      Ok((
        Choosing::Carrying(Carried {
          aim,
          ..carried.clone()
        }),
        Chose::Stay,
      ))
    }
  }
}

impl Carried {
  fn aim_at(&self, key: Key, cards: Option<Ring>) -> Result<Aim, Never> {
    match (key, self.aim, cards) {
      (Key::Left, Aim::Card(on), Some(ring)) => ring.step(on, Step::Back).map(Aim::Card),
      (Key::Right, Aim::Card(on), Some(ring)) => ring.step(on, Step::Forward).map(Aim::Card),
      (Key::Up, _, _) => Ok(Aim::Close),
      (Key::Down, Aim::Close, _) => Ok(Aim::Card(self.home)),
      (Key::Left | Key::Right, Aim::Close, _)
      | (Key::Left | Key::Right, Aim::Card(_), None)
      | (Key::Down, Aim::Card(_), _)
      | (Key::Choose | Key::Back | Key::More, _, _) => Ok(self.aim),
    }
  }
}

fn aim_dropped(overview: &Overview, carried: &Carried, aim: Aim) -> Result<Drop, Never> {
  let on = match aim {
    Aim::Close => return Ok(Drop::Close),
    Aim::Card(on) => on,
  };
  let Ok(position) = index(on);

  match overview.cards.get(position) {
    Some(card) => card.target.drop_from(Target::Place(carried.from)),
    None => Ok(Drop::Back),
  }
}

fn carried_to(address: &str, drop: Drop) -> Result<Chose, Never> {
  let Ok(asked) = carried(address, drop);

  Ok(match asked {
    Some(lua) => Chose::Ask(lua),
    None => Chose::Stay,
  })
}

fn centre(frame: Frame) -> Result<Point<f64>, Never> {
  Ok(Point {
    x: frame.at.x + frame.size.width / 2.0,
    y: frame.at.y + frame.size.height / 2.0,
  })
}

pub fn held_by_the_pad(
  overview: &Overview,
  choosing: &Choosing,
) -> Result<Option<Dragged>, Never> {
  let carried = match choosing {
    Choosing::Carrying(carried) => carried,
    Choosing::Untouched | Choosing::Window(_) => return Ok(None),
  };

  let over = match carried.aim {
    Aim::Close => Some(overview.close),
    Aim::Card(on) => {
      let Ok(position) = index(on);

      overview.cards.get(position).map(|card| card.frame)
    }
  };

  let small = Size {
    width: carried.frame.size.width * CARRIED,
    height: carried.frame.size.height * CARRIED,
  };
  let Ok(middle) = centre(carried.frame);
  let frame = Frame {
    at: Point {
      x: middle.x - small.width / 2.0,
      y: middle.y - small.height / 2.0,
    },
    size: small,
  };

  Ok(over.map(|over_2| {
    let Ok(at) = centre(over_2);

    Dragged {
      address: carried.address.clone(),
      frame,
      stroke: Stroke { from: middle, at },
    }
  }))
}

pub fn chosen_window(overview: &Overview, choosing: &Choosing) -> Result<Option<String>, Never> {
  let at = match choosing {
    Choosing::Window(at) => *at,
    Choosing::Untouched | Choosing::Carrying(_) => return Ok(None),
  };

  let Ok(windows) = every_window(overview);
  let Ok(ring) = Ring::of(&windows);

  Ok(ring.and_then(|ring_2| {
    let Ok(here) = ring_2.at(at);
    let Ok(position) = index(here);

    windows
      .get(position)
      .map(|standing| standing.tile.address.clone())
  }))
}

pub struct TextMetrics;

impl Measure for TextMetrics {
  fn measure(&self, said: &str, style: TextStyle, width: u32) -> Result<Size<u32>, Never> {
    let Ok(font) = style.font();
    let Ok(weight) = style.weight();

    console_draw_painting::measure_text(
      console_draw_painting::Run {
        said,
        weight,
        width,
      },
      &font,
    )
  }
}

#[derive(Default)]
pub struct CachedMetrics {
  labels: RefCell<VecDeque<Label>>,
}

struct Label {
  said: String,
  style: TextStyle,
  width: u32,
  measured: Size<u32>,
}

impl Measure for CachedMetrics {
  fn measure(&self, said: &str, style: TextStyle, width: u32) -> Result<Size<u32>, Never> {
    let mut labels = match self.labels.try_borrow_mut() {
      Ok(labels) => labels,
      Err(_busy) => return TextMetrics.measure(said, style, width),
    };
    let found = labels
      .iter()
      .find(|item| (&item.style, item.width, item.said.as_str()) == (&style, width, said));

    match found {
      Some(item) => return Ok(item.measured),
      None => {}
    }

    Self::measure_labels(said, style, width, &mut labels)
  }
}

impl CachedMetrics {
  fn measure_labels(
    said: &str,
    style: TextStyle,
    width: u32,
    labels: &mut std::cell::RefMut<'_, VecDeque<Label>>,
  ) -> Result<Size<u32>, Never> {
    let Ok(measured) = TextMetrics.measure(said, style, width);

    match said.len() {
      0..=256 => {
        match labels.len() {
          0..=63 => {}
          _ => {
            let _oldest = labels.pop_front();
          }
        }

        labels.push_back(Label {
          said: said.to_owned(),
          style,
          width,
          measured,
        });
      }
      257.. => {}
    }

    Ok(measured)
  }
}

pub trait Measure {
  fn measure(&self, said: &str, style: TextStyle, width: u32) -> Result<Size<u32>, Never>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dragged {
  pub address: String,
  pub frame: Frame,
  pub stroke: Stroke,
}

pub struct Scene<'a> {
  pub overview: &'a Overview,
  pub front: Option<PlaceId>,
  pub held: Option<&'a Dragged>,
  pub landing: Option<Frame>,
  pub resizing: Option<(&'a Divider, Stroke)>,
  pub chosen: Option<&'a str>,
  pub pictures: &'a BTreeMap<String, Pixels>,
  pub wearing: &'a Wearing,
}

pub fn render(drawn: &Scene<'_>, measure: &dyn Measure) -> Result<Vec<Shape>, Never> {
  let Ok(plan) = compose(drawn, measure);
  plan.into_shapes()
}

pub fn compose<'a>(drawn: &Scene<'a>, measure: &dyn Measure) -> Result<Painting<'a>, Never> {
  let Ok(mut plan) = backdrop(drawn, measure);
  let Ok(guide) = resize_guide(drawn);
  plan.above.extend(guide.map(Shape::Panel));
  let Ok(lit) = highlight(drawn.landing, drawn.wearing);
  plan.above.extend(lit.map(Shape::Panel));
  let Ok(()) = append_moving(drawn, measure, &mut plan);
  Ok(plan)
}

#[doc = "Everything that stays put while a tile or a divider follows the finger."]
pub fn backdrop<'a>(drawn: &Scene<'a>, measure: &dyn Measure) -> Result<Painting<'a>, Never> {
  let ground = Frame {
    at: Point { x: 0.0, y: 0.0 },
    size: drawn.overview.room,
  };
  let Ok(night) = ground.panel(0, drawn.wearing.night, Edge::None);
  let mut plan = Painting::default();
  plan.above.push(Shape::Panel(night));

  for card in &drawn.overview.cards {
    let Ok(()) = render_card(drawn, card, measure, &mut plan);
  }

  let shapes = &mut plan.above;
  let Ok(hint_area) = backdrop_hint_area(drawn);

  match hint_area {
    Some(hint) => {
      let Ok(label) = centred(
        hint,
        "Drag a window to + to move it. Drag a divider to resize.",
        TextStyle::Callout,
        drawn.wearing.soft,
        measure,
      );
      shapes.push(label);
    }
    None => {}
  }

  match Equality::from(drawn.held.is_some()) {
    Equality::Equal => {
      let wearing = drawn.wearing;
      let close = drawn.overview.close;
      let Ok(band) = close.panel(CARD_ROUND, wearing.coral, Edge::None);
      let Ok(said) = centred(close, CLOSE, TextStyle::Headline, wearing.night, measure);
      shapes.extend([Shape::Panel(band), said]);
    }
    Equality::Unequal => {}
  }

  Ok(plan)
}

fn backdrop_hint_area<'a>(drawn: &Scene<'a>) -> Result<Option<Frame>, Never> {
  let show_hint = match &drawn.held {
    Some(_held) => false,
    None => drawn
      .overview
      .cards
      .iter()
      .any(|card| !card.tiles.is_empty()),
  };
  Ok(show_hint.then_some(Frame {
    at: Point { x: 0.0, y: MARGIN },
    size: Size {
      width: drawn.overview.room.width,
      height: CLOSE_TALL,
    },
  }))
}

pub fn resize_guide(drawn: &Scene<'_>) -> Result<Option<Panel>, Never> {
  match drawn.resizing {
    Some((divider, stroke)) => {
      let Ok(by) = divider.displacement(stroke);
      let Ok(mut guide) = divider.band.moved(by);

      match divider.axis {
        Axis::Width => {
          guide.at.x += REACH - 2.0;
          guide.size.width = 4.0;
        }
        Axis::Height => {
          guide.at.y += REACH - 2.0;
          guide.size.height = 4.0;
        }
      }

      guide.panel(2, drawn.wearing.pink, Edge::None).map(Some)
    }
    None => Ok(None),
  }
}

fn render_card<'a>(
  drawn: &Scene<'a>,
  card: &Card,
  measure: &dyn Measure,
  plan: &mut Painting<'a>,
) -> Result<(), Never> {
  let wearing = drawn.wearing;
  let Ok(panel) = render_panel(drawn, card, wearing);
  plan.above.push(Shape::Panel(panel));

  for tile in card
    .tiles
    .iter()
    .reject(|tile| !drawn.held.is_none_or(|held| held.address != tile.address))
  {
    let edge_2 = match Equality::from(drawn.chosen == Some(tile.address.as_str())) {
      Equality::Equal => Edge::Of {
        wide: CARD_EDGE,
        color: wearing.pink,
      },
      Equality::Unequal => Edge::Of {
        wide: 1,
        color: wearing.soft,
      },
    };
    let Ok(()) = render_tile(drawn, (tile.frame, edge_2), tile, measure, plan);
  }

  let Ok(handles) = controls(card, drawn);
  plan.above.extend(handles);
  let Ok(named) = render_name(card, wearing, measure);

  plan.above.extend(named);

  Ok(())
}

fn render_panel<'a>(drawn: &Scene<'a>, card: &Card, wearing: &Wearing) -> Result<Panel, Never> {
  let edge = match (card.target, drawn.front) {
    (Target::Place(id), Some(front)) => match Equality::from(id == front) {
      Equality::Equal => wearing.pink,
      Equality::Unequal => wearing.edge,
    },
    (Target::Place(_) | Target::New, None) | (Target::New, Some(_)) => wearing.edge,
  };
  card.frame.panel(
    CARD_ROUND,
    wearing.ground,
    Edge::Of {
      wide: CARD_EDGE,
      color: edge,
    },
  )
}

fn render_tile<'a>(
  drawn: &Scene<'a>,
  (frame, edge): (Frame, Edge),
  tile: &Tile,
  measure: &dyn Measure,
  plan: &mut Painting<'a>,
) -> Result<(), Never> {
  let wearing = drawn.wearing;
  let Ok(panel) = frame.panel(TILE_ROUND, wearing.panel, edge);
  plan.above.push(Shape::Panel(panel));

  match drawn.pictures.get(&tile.address) {
    Some(pixels) => {
      let Ok(part) = pictured(frame, pixels);
      plan.picture(part, pixels)
    }
    None => {
      let Ok(label) = centred(
        frame,
        &tile.class,
        TextStyle::Caption,
        wearing.text,
        measure,
      );

      plan.above.push(label);
      Ok(())
    }
  }
}

fn pictured(frame: Frame, pixels: &Pixels) -> Result<console_draw_surface::Part, Never> {
  let room = Size {
    width: frame.size.width - 2.0 * f64::from(CARD_EDGE),
    height: frame.size.height - 2.0 * f64::from(CARD_EDGE),
  };
  let wide = f64::from(pixels.width.max(1));
  let tall = f64::from(pixels.height.max(1));
  let scale = (room.width / wide).min(room.height / tall);
  let size = Size {
    width: wide * scale,
    height: tall * scale,
  };
  let Ok(x) = whole_i32(frame.at.x + (frame.size.width - size.width) / 2.0);
  let Ok(y) = whole_i32(frame.at.y + (frame.size.height - size.height) / 2.0);
  let Ok(width) = whole_u32(size.width);
  let Ok(height) = whole_u32(size.height);

  Ok(console_draw_surface::Part {
    at: Point { x, y },
    size: Size { width, height },
  })
}

fn render_name(
  card: &Card,
  wearing: &Wearing,
  measure: &dyn Measure,
) -> Result<Vec<Shape>, Never> {
  let under = Frame {
    at: Point {
      x: card.frame.at.x,
      y: card.frame.at.y + card.frame.size.height,
    },
    size: Size {
      width: card.frame.size.width,
      height: NAME_TALL,
    },
  };

  Ok(match card.target {
    Target::Place(PlaceId(id)) => {
      let Ok(name) = centred(
        under,
        &format!("Desktop {id}"),
        TextStyle::Callout,
        wearing.text,
        measure,
      );

      vec![name]
    }
    Target::New => {
      let Ok(plus) = centred(card.frame, PLUS, TextStyle::Title, wearing.soft, measure);
      let Ok(name) = centred(under, NEW, TextStyle::Callout, wearing.soft, measure);

      vec![plus, name]
    }
  })
}

pub fn highlight(landing: Option<Frame>, wearing: &Wearing) -> Result<Option<Panel>, Never> {
  landing
    .map(|area| {
      area.panel(
        TILE_ROUND,
        wearing.fill,
        Edge::Of {
          wide: CARD_EDGE,
          color: wearing.pink,
        },
      )
    })
    .transpose()
}

impl Dragged {
  pub fn following(&self) -> Result<console_draw_surface::Part, Never> {
    let Ok(by) = self.stroke.by();
    let Ok(frame) = self.frame.moved(by);
    let Ok(x) = whole_i32(frame.at.x);
    let Ok(y) = whole_i32(frame.at.y);
    let Ok(width) = whole_u32(frame.size.width);
    let Ok(height) = whole_u32(frame.size.height);
    Ok(console_draw_surface::Part {
      at: Point { x, y },
      size: Size { width, height },
    })
  }
}

pub fn moving_tile<'a>(drawn: &Scene<'a>, measure: &dyn Measure) -> Result<Painting<'a>, Never> {
  let mut plan = Painting::default();
  let Ok(()) = append_moving(drawn, measure, &mut plan);
  Ok(plan)
}

fn append_moving<'a>(
  drawn: &Scene<'a>,
  measure: &dyn Measure,
  plan: &mut Painting<'a>,
) -> Result<(), Never> {
  let held = match drawn.held {
    Some(held) => held,
    None => return Ok(()),
  };
  let wearing = drawn.wearing;
  let Ok(by) = held.stroke.by();
  let Ok(following) = held.frame.moved(by);

  let tile = drawn
    .overview
    .cards
    .iter()
    .flat_map(|card| card.tiles.iter())
    .find(|tile| tile.address == held.address);

  match tile {
    Some(tile_2) => {
      let Ok(()) = render_tile(
        drawn,
        (
          following,
          Edge::Of {
            wide: CARD_EDGE,
            color: wearing.pink,
          },
        ),
        tile_2,
        measure,
        plan,
      );
    }
    None => {}
  }

  Ok(())
}

fn centred(
  frame: Frame,
  said: &str,
  style: TextStyle,
  ink: console_core_color::Oklch,
  measure: &dyn Measure,
) -> Result<Shape, Never> {
  let Ok(font) = style.font();
  let Ok(weight) = style.weight();
  let Ok(room) = whole_u32(frame.size.width);
  let Ok(label) = measure.measure(said, style, room);
  let across = frame.at.x + (frame.size.width - f64::from(label.width)) / 2.0;
  let down = frame.at.y + (frame.size.height - f64::from(label.height)) / 2.0;
  let Ok(x) = whole_i32(across);
  let Ok(y) = whole_i32(down);

  Ok(Shape::Text(Text {
    at: Point { x, y },
    width: label.width,
    said: said.to_string(),
    weight,
    font,
    ink,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_compositor::{Filling, Floating, Pinned};

  const SCREEN: Size<u32> = Size {
    width: 1024,
    height: 640,
  };

  #[test]
  fn measurements_are_bounded_and_distinguish_label_style_and_width() {
    let mut metrics = CachedMetrics::default();

    for (style, width) in [
      (TextStyle::Callout, 125),
      (TextStyle::Title, 125),
      (TextStyle::Title, 60),
    ] {
      let Ok(expected) = TextMetrics.measure("Desktop 2", style, width);
      let Ok(actual) = metrics.measure("Desktop 2", style, width);
      let Ok(repeated) = metrics.measure("Desktop 2", style, width);
      assert_eq!(actual, expected);
      assert_eq!(repeated, expected);
    }

    assert_eq!(metrics.labels.get_mut().len(), 3);

    for id in 0..70 {
      let Ok(_size) = metrics.measure(&format!("Window {id}"), TextStyle::Caption, 125);
    }

    assert_eq!(metrics.labels.get_mut().len(), 64);
  }

  fn window(
    address: &str,
    workspace: i64,
    at: (i64, i64),
    size: (i64, i64),
  ) -> Result<Window, Never> {
    Ok(Window {
      address: address.to_string(),
      title: String::new(),
      first_class: format!("app-{address}"),
      first_title: String::new(),
      workspace,
      workspace_named: workspace.to_string(),
      monitor: Some(0),
      floating: Floating::No,
      pinned: Pinned::No,
      filling: Filling::None,
      at,
      size,
      pid: 1,
    })
  }

  fn laid_out() -> Result<Overview, Never> {
    let open: Result<Vec<Window>, Never> = [
      ("b", 1, (512, 40), (512, 600)),
      ("a", 1, (0, 40), (512, 600)),
      ("c", 3, (0, 40), (1024, 600)),
      ("scratch", -98, (0, 40), (1024, 600)),
    ]
    .into_iter()
    .map(|(address, workspace, at, size)| window(address, workspace, at, size))
    .collect();
    let Ok(open_2) = open;
    let Ok(grouped) = places(open_2);

    overview(&grouped, SCREEN)
  }

  fn middle(frame: Frame) -> Result<Point<f64>, Never> {
    Ok(Point {
      x: frame.at.x + frame.size.width / 2.0,
      y: frame.at.y + frame.size.height / 2.0,
    })
  }

  fn card(laid: &Overview, target: Target) -> Result<Option<Card>, Never> {
    Ok(
      laid
        .cards
        .iter()
        .find(|card| card.target == target)
        .cloned(),
    )
  }

  #[test]
  fn a_card_for_each_place_with_a_window_and_one_more_for_a_new_place() {
    let Ok(laid) = laid_out();
    let targets: Vec<Target> = laid.cards.iter().map(|card| card.target).collect();

    assert_eq!(
      targets,
      [
        Target::Place(PlaceId(1)),
        Target::Place(PlaceId(3)),
        Target::New
      ]
    );
  }

  #[test]
  fn windows_stand_in_a_card_the_way_they_stand_on_the_screen() -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(found) = card(&laid, Target::Place(PlaceId(1)));
    let first = found.ok_or("no card for that target")?;
    let order: Vec<&str> = first
      .tiles
      .iter()
      .map(|tile| tile.address.as_str())
      .collect();

    assert_eq!(order, ["a", "b"]);
    assert!(
      first
        .tiles
        .iter()
        .all(|tile| tile.frame.at.x >= first.frame.at.x)
    );
    assert_eq!(first.dividers.len(), 1);

    Ok(())
  }

  #[test]
  fn every_card_fits_on_the_screen_and_below_the_close_box() {
    let Ok(laid) = laid_out();

    for card in &laid.cards {
      for tile in &card.tiles {
        assert!(
          tile.frame.at.y + tile.frame.size.height
            <= card.frame.at.y + card.frame.size.height + 0.5
        );
      }

      assert!(card.frame.at.x >= 0.0);
      assert!(card.frame.at.y >= laid.close.at.y + laid.close.size.height);
      assert!(card.frame.at.x + card.frame.size.width <= 1024.0);
      assert!(card.frame.at.y + card.frame.size.height + NAME_TALL <= 640.0);
    }
  }

  #[test]
  fn many_places_wrap_into_rows_and_still_fit() {
    let open: Result<Vec<Window>, Never> = (1..=7)
      .map(|id| window(&id.to_string(), id, (0, 40), (1024, 600)))
      .collect();
    let Ok(open_2) = open;
    let Ok(grouped) = places(open_2);
    let Ok(laid) = overview(&grouped, SCREEN);

    assert_eq!(laid.cards.len(), 8);

    for card in &laid.cards {
      assert!(card.frame.size.width > 0.0);
      assert!(card.frame.at.y + card.frame.size.height + NAME_TALL <= 640.0);
    }
  }

  #[test]
  fn a_window_dropped_near_an_edge_of_another_window_goes_on_that_side_of_it()
  -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(other) = card(&laid, Target::Place(PlaceId(3)));
    let other_2 = other.ok_or("no card for that target")?;
    let first = other_2.tiles.first().ok_or("a window in that card")?;
    let there = first.frame;
    let Ok(centre) = middle(there);
    let near = |x: f64, y: f64| Point {
      x: there.at.x + there.size.width * x,
      y: there.at.y + there.size.height * y,
    };
    let beside = |side: Side| {
      Ok(Drop::Beside {
        below: Vec::new(),
        window: "c".to_string(),
        side,
      })
    };

    assert_eq!(dropped(&laid, "a", near(0.5, 0.1)), beside(Side::Above));
    assert_eq!(dropped(&laid, "a", near(0.5, 0.9)), beside(Side::Below));
    assert_eq!(dropped(&laid, "a", near(0.1, 0.5)), beside(Side::Left));
    assert_eq!(dropped(&laid, "a", near(0.9, 0.5)), beside(Side::Right));
    assert_eq!(dropped(&laid, "a", near(0.8, 0.95)), beside(Side::Below));
    assert!(matches!(
      dropped(&laid, "a", centre),
      Ok(Drop::Beside {window, ..}) if window == "c"
    ));

    Ok(())
  }

  #[test]
  fn a_window_can_move_above_its_neighbor_without_changing_desktop() -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(desktop) = card(&laid, Target::Place(PlaceId(1)));
    let own = desktop.ok_or("no desktop")?;
    let neighbor = own.tiles.get(1).ok_or("missing neighbor")?;
    let Ok(mut point) = middle(neighbor.frame);
    point.y = neighbor.frame.at.y + 20.0;
    let Ok(drop) = dropped(&laid, "a", point);
    assert_eq!(
      drop,
      Drop::Beside {
        window: "b".to_string(),
        side: Side::Above,
        below: Vec::new()
      }
    );
    let Ok(script) = carried("a", drop);
    let Ok(expected) = Script::operations(&[Operation::PlaceBeside {
      address: "a",
      anchor: "b",
      side: Direction::Up,
    }]);
    assert_eq!(script, Some(expected));
    assert_eq!(dropped(&laid, "b", point), Ok(Drop::Back));
    Ok(())
  }

  #[test]
  fn the_half_a_window_will_take_is_lit_while_it_is_held_there() -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(own) = card(&laid, Target::Place(PlaceId(1)));
    let own_2 = own.ok_or("no card for that target")?;
    let held = own_2.tiles.first().ok_or("a window to hold")?;
    let Ok(other) = card(&laid, Target::Place(PlaceId(3)));
    let other_2 = other.ok_or("no card for that target")?;
    let first = other_2.tiles.first().ok_or("a window in that card")?;
    let there = first.frame;
    let Ok(from) = middle(held.frame);
    let low = Point {
      x: there.at.x + there.size.width / 2.0,
      y: there.at.y + there.size.height * 0.9,
    };
    let dragged = Dragged {
      address: held.address.clone(),
      frame: held.frame,
      stroke: Stroke { from, at: low },
    };
    let Ok(lower) = Side::Below.half(there);

    assert_eq!(landing(&laid, &dragged), Ok(Some(lower)));

    let home = Dragged {
      stroke: Stroke { from, at: from },
      ..dragged
    };

    assert_eq!(landing(&laid, &home), Ok(None));

    Ok(())
  }

  #[test]
  fn dropping_on_the_held_window_or_on_nothing_goes_back() -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(own) = card(&laid, Target::Place(PlaceId(1)));
    let own_2 = own.ok_or("no card for that target")?;

    let tile = own_2.tiles.first().ok_or("no window")?;
    let Ok(centre) = middle(tile.frame);

    assert_eq!(dropped(&laid, "a", centre), Ok(Drop::Back));
    assert_eq!(
      dropped(&laid, "a", Point { x: 2.0, y: 638.0 }),
      Ok(Drop::Back)
    );

    Ok(())
  }

  #[test]
  fn a_window_dropped_on_the_last_card_gets_a_place_of_its_own() -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(new) = card(&laid, Target::New);
    let new_2 = new.ok_or("no card for that target")?;

    let Ok(centre) = middle(new_2.frame);

    assert_eq!(dropped(&laid, "a", centre), Ok(Drop::New));

    Ok(())
  }

  #[test]
  fn a_window_dropped_on_the_close_box_closes() {
    let Ok(laid) = laid_out();
    let Ok(centre) = middle(laid.close);

    assert_eq!(dropped(&laid, "a", centre), Ok(Drop::Close));
    assert_eq!(
      dropped(
        &laid,
        "a",
        Point {
          x: 4.0,
          y: laid.close.at.y + laid.close.size.height + 4.0
        }
      ),
      Ok(Drop::Close)
    );
    assert_eq!(
      carried("0x1", Drop::Close).map(|asked| asked.map(|script| script.to_string())),
      Ok(Some(
        r#"hl.dispatch(hl.dsp.window.close({ window = "address:0x1" }))"#.to_string()
      ))
    );
  }

  #[test]
  fn a_press_on_the_line_between_two_windows_is_the_divider_not_either_window()
  -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(first) = card(&laid, Target::Place(PlaceId(1)));
    let first_2 = first.ok_or("no card for that target")?;
    let line = first_2
      .dividers
      .first()
      .ok_or("two windows side by side have a line between them")?;
    let Ok(centre) = middle(first_2.frame);
    let on_line = Point {
      x: line.band.at.x + REACH + 2.0,
      y: centre.y,
    };

    assert_eq!(hit(&laid, on_line), Ok(Hit::Divider(line.clone())));

    Ok(())
  }

  #[test]
  fn a_press_on_a_window_is_that_window() -> Result<(), &'static str> {
    let Ok(laid) = laid_out();
    let Ok(first) = card(&laid, Target::Place(PlaceId(1)));
    let first_2 = first.ok_or("no card for that target")?;
    let right = first_2.tiles.get(1).ok_or("two tiles")?;
    let Ok(centre) = middle(right.frame);

    let Ok(found) = hit(&laid, centre);

    assert!(matches!(found, Hit::Tile { ref address, from: PlaceId(1), .. } if address == "b"));

    Ok(())
  }

  #[test]
  fn moving_a_window_names_it_and_does_not_follow_it() {
    assert_eq!(
            carried("0x1", Drop::Onto(PlaceId(3))).map(|asked| asked.map(|script| script.to_string())),
            Ok(Some(r#"hl.dispatch(hl.dsp.window.move({ window = "address:0x1", workspace = "3", follow = false }))"#.to_string()))
        );
    assert_eq!(carried("0x1", Drop::Back), Ok(None));
  }

  #[test]
  fn a_divider_dragged_in_a_card_resizes_by_the_distance_on_its_axis() -> Result<(), &'static str>
  {
    let Ok(laid) = laid_out();
    let Ok(desktop) = card(&laid, Target::Place(PlaceId(1)));
    let first = desktop.ok_or("missing desktop")?;
    let line = first.dividers.first().ok_or("missing divider")?;
    let stroke = Stroke {
      from: Point { x: 0.0, y: 0.0 },
      at: Point {
        x: 10.0 * laid.shrink.0,
        y: -14.0 * laid.shrink.0,
      },
    };
    let Ok(width) = resized(&laid, line, stroke);
    assert!(width.to_string().contains("x = 10, y = 0, relative = true"));
    let row = Divider {
      axis: Axis::Height,
      ..line.clone()
    };
    let Ok(height) = resized(&laid, &row, stroke);
    assert!(
      height
        .to_string()
        .contains("x = 0, y = -14, relative = true")
    );
    Ok(())
  }

  #[test]
  fn a_side_plus_keeps_the_whole_column_together() -> Result<(), &'static str> {
    let Ok(a) = window("a", 1, (3, 43), (506, 594));
    let Ok(b) = window("b", 1, (515, 43), (506, 294));
    let Ok(c) = window("c", 1, (515, 343), (506, 294));
    let Ok(grouped) = places(vec![a, b, c]);
    let Ok(laid) = overview(&grouped, SCREEN);
    let desktop = laid.cards.first().ok_or("missing desktop")?;
    let upper = desktop.tiles.get(1).ok_or("missing upper window")?;
    let lower = desktop.tiles.get(2).ok_or("missing lower window")?;
    let divider = desktop
      .dividers
      .iter()
      .find(|line| line.axis == Axis::Height)
      .ok_or("missing row divider")?;
    let Ok(at) = middle(divider.band);
    assert_eq!(hit(&laid, at), Ok(Hit::Divider(divider.clone())));
    let right = Point {
      x: upper.frame.at.x + upper.frame.size.width - 20.0,
      y: at.y,
    };
    assert_eq!(
      dropped(&laid, "a", right),
      Ok(Drop::Beside {
        window: "b".to_string(),
        side: Side::Right,
        below: vec!["c".to_string()],
      })
    );
    let bottom = Point {
      x: at.x,
      y: lower.frame.at.y + lower.frame.size.height - 20.0,
    };
    assert_eq!(
      dropped(&laid, "a", bottom),
      Ok(Drop::Beside {
        window: "c".to_string(),
        side: Side::Below,
        below: Vec::new(),
      })
    );
    Ok(())
  }

  #[test]
  fn a_finger_pulled_up_off_the_bottom_is_a_swipe_up_and_a_tap_is_not() {
    let up = Stroke {
      from: Point { x: 500.0, y: 638.0 },
      at: Point { x: 505.0, y: 560.0 },
    };
    let tap = Stroke {
      from: Point { x: 500.0, y: 638.0 },
      at: Point { x: 503.0, y: 634.0 },
    };
    let along = Stroke {
      from: Point { x: 100.0, y: 638.0 },
      at: Point { x: 400.0, y: 560.0 },
    };

    assert_eq!(up.swipe(), Ok(Some(Swipe::Up)));
    assert_eq!(tap.swipe(), Ok(None));
    assert_eq!(tap.wandered(), Ok(Wandered::No));
    assert_eq!(along.swipe(), Ok(Some(Swipe::Right)));
  }

  #[test]
  fn the_pad_walks_the_windows_goes_to_one_and_puts_the_overview_away() {
    let Ok(laid) = laid_out();
    let Ok((first, _)) = chose(&laid, &Choosing::Untouched, Key::Right);
    let Ok((second, stay)) = chose(&laid, &first, Key::Right);
    let Ok((_, went)) = chose(&laid, &second, Key::Choose);

    assert_eq!(first, Choosing::Window(0));
    assert_eq!(stay, Chose::Stay);
    assert_eq!(chosen_window(&laid, &second), Ok(Some("b".to_string())));
    assert!(matches!(
      went,
      Chose::AskAndPutAway(script) if script.to_string() ==
        r#"hl.dispatch(hl.dsp.focus({ window = "address:b" }))"#
    ));
    assert_eq!(
      chose(&laid, &Choosing::Window(2), Key::Right).map(|(to, _)| to),
      Ok(Choosing::Window(0))
    );
  }

  #[test]
  fn the_pad_carries_a_window_to_another_card_and_drops_it_there() {
    let Ok(laid) = laid_out();
    let Ok((held, _)) = chose(&laid, &Choosing::Window(0), Key::More);
    let Ok((aimed, _)) = chose(&laid, &held, Key::Right);
    let Ok((back, dropped_there)) = chose(&laid, &aimed, Key::Choose);

    assert_eq!(back, Choosing::Window(0));
    assert!(matches!(
      dropped_there,
      Chose::Ask(script) if script.to_string() ==
        r#"hl.dispatch(hl.dsp.window.move({ window = "address:a", workspace = "3", follow = false }))"#
    ));
    assert!(
      matches!(held_by_the_pad(&laid, &aimed), Ok(Some(Dragged { ref address, .. })) if address == "a")
    );
  }

  #[test]
  fn the_pad_closes_a_window_by_carrying_it_up_and_b_puts_it_back() {
    let Ok(laid) = laid_out();
    let Ok((held, _)) = chose(&laid, &Choosing::Window(1), Key::More);
    let Ok((up, _)) = chose(&laid, &held, Key::Up);
    let Ok((_, closed)) = chose(&laid, &up, Key::Choose);
    let Ok((put_back, nothing)) = chose(&laid, &up, Key::Back);

    assert!(matches!(
      closed,
      Chose::Ask(script) if script.to_string() ==
        r#"hl.dispatch(hl.dsp.window.close({ window = "address:b" }))"#
    ));
    assert_eq!((put_back, nothing), (Choosing::Window(1), Chose::Stay));
  }

  #[test]
  fn dropping_a_window_where_it_already_is_asks_nothing() {
    let Ok(laid) = laid_out();
    let Ok((held, _)) = chose(&laid, &Choosing::Window(0), Key::More);

    assert_eq!(
      chose(&laid, &held, Key::Choose),
      Ok((Choosing::Window(0), Chose::Stay))
    );
  }

  #[test]
  fn tapping_the_new_card_goes_to_an_empty_desktop() {
    assert_eq!(
      gone_to(&Hit::Card(Target::New)).map(|asked| asked.map(|script| script.to_string())),
      Ok(Some(
        r#"hl.dispatch(hl.dsp.focus({workspace = "empty"}))"#.to_string()
      ))
    );
  }
}
