//! The bar, in numbers: how deep it is, what stands along it, and what a thumb
//! on it lands on.
//!
//! **Every measurement is a share of the em.** The stylesheet held them as
//! points -- 38 deep, 15 either side of what a slot says, 2 of margin -- and
//! they were right for one size of type and silently wrong at any other. So the
//! bar's depth is a share of the em every surface sets its words in, and
//! everything inside it is a share of the bar's depth, which is what those
//! numbers always were: 15 of padding was never fifteen of anything, it was a bit
//! under four tenths of the depth.
//!
//! It was a share of the screen's shorter side for a while, so that a denser
//! screen gave a bar the same size to a thumb. That kept the bar and the words
//! in it answering two different questions, and the words won every time
//! someone asked for bigger type: the text grew and the bar it stood in did not.
//! A bar is where things are read, so it is as deep as what is read in it
//! needs, and making the type bigger makes the bar bigger with it.
//!
//! At an em of 18 they come out at exactly the points the stylesheet held, which
//! is how the shares were chosen and is what
//! `the_shares_land_on_the_numbers_the_stylesheet_held` keeps true.
//!
//! What the shape buys is a second knob: the bar as a whole is `DEEP`, and
//! anything in it can be nudged against the bar without moving the rest.
//!
//! **A turned screen is a shorter bar, and something has to go.** The depth
//! holds because the type does not turn with the screen -- but neither does
//! anything else in here, and the edge the bar runs along is the panel's long
//! one one way up and its short one the other. So the same slots, at the same
//! size to a thumb, are asked to stand in about two thirds of the room, and
//! what they did instead was stand on top of each other: the clock painted
//! across the music, which is a bar that looks broken rather than a bar that is
//! full.
//!
//! [`shed`] is the order things go in, and it is an order rather than a
//! shrink, because everything here is already the size a thumb needs. The
//! workspaces no one is on go first -- the shoulders are what move between
//! windows on this device and the bar is where you read which one you are on,
//! so the one in front is the whole of what that row has to say when there is
//! no room for the rest. Then the readings drop what is written beside them
//! and keep their icon, which is the other half of a slot that was never the
//! half being read at a glance. If it still does not fit the middle is put
//! against the group on its right rather than in the center of the screen, so
//! what a short bar looks like is a clock off-center and not a clock over an
//! icon.
//!
//! **The strip is the last two rows of this surface rather than a bar of its
//! own.** waybar needed two windows because a module cannot be given a width
//! and a fill, so the strip was a second bar with a gradient standing in for a
//! number, one stylesheet rule per whole per cent, and a `min-width` written
//! into a file `console-scale` had to rewrite at every login because a gradient
//! measures in percentages of a box and the box was only as wide as its
//! contents. None of that survives having a surface: the room comes back from
//! the compositor, the fill is a panel that many points across, and the number
//! is the number.
//!
//! **Nothing here measures.** How wide a run of words comes out is the text engine's to
//! say and it is the one thing that needs a font in the room, so it arrives
//! measured and this places against it. That is what lets the whole arrangement
//! -- where each slab lands, what a thumb hits, whether lighting one moves the
//! rest -- be asserted with no screen anywhere near it.
//!
//! The highlight is inset on every side. The input target occupies the full
//! slot and ends where the next control's slot begins.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::Oklch;
use console_core_color::palette::{PaletteError, find_color};
use console_core_fonts::{EM, Font, ICONS, TextStyle};
use console_core_geometry::{Bounds, Containment, Point, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_panel_user_interface::ui::shapes::{Edge, Panel, Round, Shape, Text, Weight, hover_indicator};

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use crate::lock_screen::{Menu, Power, Volume};
use crate::preferences::{Placement, Thickness};
use crate::reading::Tone;
use crate::settings::Indicator;
use console_panel_user_interface::settings::SettingsTab;

pub const WHO: &str = console_device_visibility::BAR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Share(u32);

impl Share {
  pub const WHOLE: NonZeroU32 = match NonZeroU32::new(1000) {
    Some(whole) => whole,
    None => NonZeroU32::MIN,
  };

  pub fn of(thousandths: u32) -> Result<Share, Never> {
    Ok(Share(thousandths))
  }

  pub fn thousandths(self) -> Result<u32, Never> {
    Ok(self.0)
  }

  pub fn spent(self, of: u32) -> Result<u32, Never> {
    let half = Share::WHOLE.get().div_ceil(2);

    Ok(of.within_limits_multiply(self.0).within_limits_add(half) / Share::WHOLE)
  }
}

pub const DEEP: Share = Share(2111);

pub const THIN: Share = Share(111);

pub const PAD: Share = Share(395);

pub const MARGIN: Share = Share(53);

pub const ROUND: Share = Share(105);

pub const BETWEEN: Share = Share(105);

pub const ICON: Share = Share(579);

const SIDEBAR_READING: Share = Share(316);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
  Icon,
  Clock,
  SideClock,
  SideReading,
  Reading,
  Small,
}

impl Face {
  pub fn weight(self) -> Result<Weight, Never> {
    Ok(match self {
      Face::Clock | Face::SideClock => Weight::Bold,
      Face::Icon | Face::Reading | Face::SideReading | Face::Small => Weight::Plain,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fitting {
  pub deep: u32,
  pub thin: u32,
  pub pad: u32,
  pub margin: u32,
  pub round: u32,
  pub between: u32,
}

impl Fitting {
  pub fn of(em: u32) -> Result<Fitting, Never> {
    let Ok(deep) = DEEP.spent(em);
    let Ok(thin) = THIN.spent(em);
    let Ok(pad) = PAD.spent(deep);
    let Ok(margin) = MARGIN.spent(deep);
    let Ok(round) = ROUND.spent(deep);
    let Ok(between) = BETWEEN.spent(deep);

    Ok(Fitting {
      deep,
      thin,
      pad,
      margin,
      round,
      between,
    })
  }

  pub fn of_em() -> Result<Fitting, Never> {
    Fitting::for_thickness(Thickness::Standard)
  }

  pub fn for_thickness(thickness: Thickness) -> Result<Fitting, Never> {
    let Ok(em) = fitted::<i32, u32>(EM);
    let scale = match thickness {
      Thickness::Compact => Share(833),
      Thickness::Standard => Share(1000),
      Thickness::Large => Share(1278),
    };
    let Ok(size) = scale.spent(em);

    Fitting::of(size)
  }

  pub fn height(&self) -> Result<u32, Never> {
    Ok(self.deep.within_limits_add(self.thin))
  }

  pub fn sidebar_width(&self) -> Result<u32, Never> {
    self.height()
  }

  pub fn sidebar_content_width(&self, width: u32) -> Result<u32, Never> {
    Ok(
      width
        .within_limits_subtract(self.thin)
        .within_limits_subtract(self.margin.within_limits_multiply(2)),
    )
  }

  pub fn font(&self, face: Face) -> Result<Font, Never> {
    match face {
      Face::Icon => {
        let Ok(tall) = ICON.spent(self.deep);

        Ok(Font {
          family: ICONS.to_string(),
          height: tall,
        })
      }
      Face::Clock | Face::Reading => TextStyle::Callout.font(),
      Face::SideClock | Face::Small => TextStyle::Caption.font(),
      Face::SideReading => {
        let Ok(mut font) = TextStyle::Caption.font();
        let Ok(height) = SIDEBAR_READING.spent(self.deep);
        font.height = height.max(1);

        Ok(font)
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
  pub text: String,
  pub face: Face,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lit {
  Yes,
  No,
}

impl From<bool> for Lit {
  fn from(lit: bool) -> Self {
    match lit {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarAction {
  Calendar,
  Launcher,
  Keyboard,
  Clipboard,
  Workspace(i64),
  Settings(SettingsTab),
  Music,
  Notifications,
  Applet(u64),
  Menu(Menu),
  Volume(Volume),
  Power(Power),
}

pub(crate) enum BarCommand {
  Tool(Tool),
  Desktop(Desktop),
  Device(Device),
}

pub(crate) enum Tool {
  Calendar,
  Launcher,
  Keyboard,
  Clipboard,
}

pub(crate) enum Desktop {
  Workspace(i64),
  Settings(SettingsTab),
  Music,
  Notifications,
  Applet(u64),
}

pub(crate) enum Device {
  Menu(Menu),
  Volume(Volume),
  Power(Power),
}

impl From<BarAction> for BarCommand {
  fn from(message: BarAction) -> Self {
    match message {
      BarAction::Calendar => Self::Tool(Tool::Calendar),
      BarAction::Launcher => Self::Tool(Tool::Launcher),
      BarAction::Keyboard => Self::Tool(Tool::Keyboard),
      BarAction::Clipboard => Self::Tool(Tool::Clipboard),
      BarAction::Workspace(id) => Self::Desktop(Desktop::Workspace(id)),
      BarAction::Settings(tab) => Self::Desktop(Desktop::Settings(tab)),
      BarAction::Music => Self::Desktop(Desktop::Music),
      BarAction::Notifications => Self::Desktop(Desktop::Notifications),
      BarAction::Applet(index) => Self::Desktop(Desktop::Applet(index)),
      BarAction::Menu(menu) => Self::Device(Device::Menu(menu)),
      BarAction::Volume(volume) => Self::Device(Device::Volume(volume)),
      BarAction::Power(power) => Self::Device(Device::Power(power)),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
  pub spans: Vec<Span>,
  pub tone: Tone,
  pub lit: Lit,
  pub action: Option<BarAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measured {
  pub slot: Slot,
  pub runs: Vec<MeasuredRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeasuredRun {
  pub width: u32,
  pub twice_ink_center: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filling {
  At(u16),
  None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
  pub left: Vec<Slot>,
  pub middle: Vec<Slot>,
  pub right: Vec<Slot>,
  pub filling: Filling,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
  pub left: Vec<Measured>,
  pub middle: Vec<Measured>,
  pub right: Vec<Measured>,
  pub filling: Filling,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitRegion {
  pub action: BarAction,
  pub panel: Panel,
  target: Bounds<i32>,
}

impl HitRegion {
  pub(super) fn indicator(self, wearing: Wearing) -> Result<[Shape; 2], Never> {
    hover_indicator(
      self.panel.at,
      self.panel.size,
      (wearing.pink, wearing.night),
    )
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
  pub shapes: Vec<Shape>,
  pub room: Size<u32>,
  pub touching: Vec<HitRegion>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wearing {
  pub ground: Oklch,
  pub text: Oklch,
  pub soft: Oklch,
  pub pink: Oklch,
  pub night: Oklch,
  pub butter: Oklch,
  pub coral: Oklch,
  pub leaf: Oklch,
  pub fill: Oklch,
}

pub const SPENDS: [&str; 9] = [
  "ground", "text", "soft", "pink", "night", "butter", "coral", "leaf", "fill",
];

impl Wearing {
  pub fn out_of(spent: &BTreeMap<String, String>) -> Result<Wearing, PaletteError> {
    let ground = find_color(spent, "ground")?;
    let text = find_color(spent, "text")?;
    let soft = find_color(spent, "soft")?;
    let pink = find_color(spent, "pink")?;
    Self::out_of_with_pink(spent, ground, text, soft, pink)
  }

  fn out_of_with_pink(
    spent: &BTreeMap<String, String>,
    ground: Oklch,
    text: Oklch,
    soft: Oklch,
    pink: Oklch,
  ) -> Result<Wearing, PaletteError> {
    let night = find_color(spent, "night")?;
    let butter = find_color(spent, "butter")?;
    let coral = find_color(spent, "coral")?;
    let leaf = find_color(spent, "leaf")?;
    let fill = find_color(spent, "fill")?;

    Ok(Wearing {
      ground,
      text,
      soft,
      pink,
      night,
      butter,
      coral,
      leaf,
      fill,
    })
  }

  fn ink(&self, tone: Tone, lit: Lit) -> Result<Oklch, Never> {
    use crate::reading::Color;

    match (lit, Color::from(tone)) {
      (Lit::Yes, _) => Ok(self.night),
      (Lit::No, Color::Emphasis(value)) => self.emphasis_ink(value),
      (Lit::No, Color::Status(value)) => self.status_ink(value),
    }
  }

  fn emphasis_ink(&self, emphasis: crate::reading::Emphasis) -> Result<Oklch, Never> {
    use crate::reading::Emphasis;
    Ok(match emphasis {
      Emphasis::Plain => self.text,
      Emphasis::Secondary => self.soft,
      Emphasis::Pressed => self.pink,
    })
  }

  fn status_ink(&self, status: crate::reading::Status) -> Result<Oklch, Never> {
    use crate::reading::Status;
    Ok(match status {
      Status::Low => self.butter,
      Status::Error => self.coral,
      Status::Well => self.leaf,
    })
  }
}

fn content_width(measured: &Measured, fitting: Fitting) -> Result<u32, Never> {
  let said = measured
    .runs
    .iter()
    .map(|run| run.width)
    .fold(0_u32, u32::within_limits_add);
  let Ok(many) = fitted::<_, u32>(measured.runs.len());
  let gaps = fitting
    .between
    .within_limits_multiply(many.within_limits_subtract(1));
  Ok(said.within_limits_add(gaps))
}

pub fn slab(measured: &Measured, fitting: Fitting) -> Result<Size<u32>, Never> {
  let Ok(said) = content_width(measured, fitting);

  Ok(Size {
    width: said.within_limits_add(fitting.pad.within_limits_multiply(2)),
    height: fitting
      .deep
      .within_limits_subtract(fitting.margin.within_limits_multiply(2)),
  })
}

fn advance(measured: &Measured, fitting: Fitting) -> Result<u32, Never> {
  let Ok(slab) = slab(measured, fitting);

  Ok(
    slab
      .width
      .within_limits_add(fitting.margin.within_limits_multiply(2)),
  )
}

pub fn group(slots: &[Measured], fitting: Fitting) -> Result<u32, Never> {
  let mut wide = 0_u32;

  for one in slots {
    let Ok(step) = advance(one, fitting);

    wide = wide.within_limits_add(step);
  }

  Ok(wide)
}

pub fn filled(wide: u32, thousandths: u16) -> Result<u32, Never> {
  let held = u32::from(thousandths).min(Share::WHOLE.get());

  Ok(wide.within_limits_multiply(held) / Share::WHOLE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
  Enough,
  Short,
}

pub fn needs(bar: &Bar, fitting: Fitting) -> Result<u32, Never> {
  let Ok(left) = group(&bar.left, fitting);
  let Ok(middle) = group(&bar.middle, fitting);
  let Ok(right) = group(&bar.right, fitting);

  Ok(left.within_limits_add(middle).within_limits_add(right))
}

pub fn holds(bar: &Bar, fitting: Fitting, wide: u32) -> Result<Room, Never> {
  let Ok(needs) = needs(bar, fitting);

  Ok(
    match ::core::cmp::PartialOrd::partial_cmp(&(needs), &(wide)) {
      Some(::core::cmp::Ordering::Greater) => Room::Short,
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => Room::Enough,
    },
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retain {
  Yes,
  No,
}

fn one_of_the_workspaces_no_one_is_on(one: &Measured) -> Result<Retain, Never> {
  let action = match one.slot.action {
    Some(action) => action,
    None => return Ok(Retain::Yes),
  };

  Ok(match action {
    BarAction::Workspace(_) => {
      let Ok(selected_lit) = check_lit(one);
      selected_lit
    }
    BarAction::Calendar
    | BarAction::Launcher
    | BarAction::Keyboard
    | BarAction::Clipboard
    | BarAction::Settings(_)
    | BarAction::Music
    | BarAction::Notifications
    | BarAction::Applet(_)
    | BarAction::Menu(_)
    | BarAction::Volume(_)
    | BarAction::Power(_) => Retain::Yes,
  })
}

fn check_lit(one: &Measured) -> Result<Retain, Never> {
  Ok(match one.slot.lit {
    Lit::Yes => Retain::Yes,
    Lit::No => Retain::No,
  })
}

fn only_the_workspace_in_front(slots: &[Measured]) -> Result<Vec<Measured>, Never> {
  let mut kept = Vec::new();

  for one in slots {
    let Ok(keep) = one_of_the_workspaces_no_one_is_on(one);

    match keep {
      Retain::Yes => kept.push(one.clone()),
      Retain::No => {}
    }
  }

  Ok(kept)
}

fn the_icon_alone(one: &Measured) -> Result<Measured, Never> {
  let mut spans = Vec::new();
  let mut runs = Vec::new();

  for (one_2, run) in one.slot.spans.iter().zip(&one.runs) {
    match one_2.face {
      Face::Small => {}
      Face::Icon | Face::Clock | Face::SideClock | Face::SideReading | Face::Reading => {
        spans.push(one_2.clone());
        runs.push(*run);
      }
    }
  }

  Ok(Measured {
    slot: Slot {
      spans,
      ..one.slot.clone()
    },
    runs,
  })
}

fn icons_alone(slots: &[Measured]) -> Result<Vec<Measured>, Never> {
  let mut kept = Vec::new();

  for one in slots {
    let Ok(alone) = the_icon_alone(one);

    kept.push(alone);
  }

  Ok(kept)
}

pub fn shed(bar: &Bar, fitting: Fitting, wide: u32) -> Result<Bar, Never> {
  let Ok(room) = holds(bar, fitting, wide);

  match room {
    Room::Enough => return Ok(bar.clone()),
    Room::Short => {}
  }

  let Ok(left) = only_the_workspace_in_front(&bar.left);
  let folded = Bar {
    left,
    ..bar.clone()
  };
  let Ok(room_2) = holds(&folded, fitting, wide);

  match room_2 {
    Room::Enough => return Ok(folded),
    Room::Short => {}
  }

  let Ok(right) = icons_alone(&folded.right);

  Ok(Bar { right, ..folded })
}

pub fn along(bar: &Bar, wearing: &Wearing, room: Size<u32>) -> Result<Rendered, Never> {
  along_with_applets(bar, &[], wearing, room, Placement::Top)
}

pub fn along_with_applets(
  bar: &Bar,
  applets: &[Measured],
  wearing: &Wearing,
  room: Size<u32>,
  placement: Placement,
) -> Result<Rendered, Never> {
  let Ok(fitting) = Fitting::of_em();
  let wide = room.width;
  let Ok(mut bar_2) = shed(bar, fitting, wide);
  let Ok(built_in_width) = needs(&bar_2, fitting);
  let mut available = wide.within_limits_subtract(built_in_width);
  let mut additions = Vec::new();

  for applet in applets {
    let Ok(width) = advance(applet, fitting);

    match ::core::cmp::PartialOrd::partial_cmp(&(width), &(available)) {
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
        additions.push(applet.clone());
        available = available.within_limits_subtract(width);
      }
      Some(::core::cmp::Ordering::Greater) | None => {}
    }
  }

  match additions.len() {
    1.. => {
      additions.append(&mut bar_2.right);
      bar_2.right = additions;
    }
    0 => {}
  }

  draw_along(&bar_2, wearing, wide, placement, fitting)
}

pub(crate) fn along_arranged(
  bar: &mut Bar,
  wearing: &Wearing,
  width: u32,
  placement: Placement,
  fitting: Fitting,
) -> Result<Rendered, Never> {
  let Ok(room) = holds(bar, fitting, width);

  match room {
    Room::Enough => return draw_along(bar, wearing, width, placement, fitting),
    Room::Short => {}
  }

  let Ok(full_width) = required_width(bar, fitting);

  match full_width.cmp(&width) {
    std::cmp::Ordering::Greater => {
      for group in [&mut bar.left, &mut bar.middle, &mut bar.right] {
        group.retain(|one| one_of_the_workspaces_no_one_is_on(one) == Ok(Retain::Yes));
      }
    }
    std::cmp::Ordering::Equal | std::cmp::Ordering::Less => {}
  }

  along_arranged_required_width(bar, wearing, width, placement, fitting)
}

fn along_arranged_required_width(
  bar: &mut Bar,
  wearing: &Wearing,
  width: u32,
  placement: Placement,
  fitting: Fitting,
) -> Result<Rendered, Never> {
  let Ok(folded_width) = required_width(bar, fitting);

  match folded_width.cmp(&width) {
    std::cmp::Ordering::Greater => {
      for one in bar
        .left
        .iter_mut()
        .chain(&mut bar.middle)
        .chain(&mut bar.right)
      {
        let Ok(priority) = priority(one);

        match priority {
          Priority::Required => {
            let Ok(icon) = the_icon_alone(one);
            *one = icon;
          }
          Priority::Optional => {}
        }
      }
    }
    std::cmp::Ordering::Equal | std::cmp::Ordering::Less => {}
  }

  let Ok(core) = required_width(bar, fitting);
  let Ok(()) = fit_optional(bar, width.within_limits_subtract(core), |one| {
    advance(one, fitting)
  });

  draw_along(bar, wearing, width, placement, fitting)
}

#[derive(PartialEq, Eq)]
enum Priority {
  Required,
  Optional,
}

fn priority(one: &Measured) -> Result<Priority, Never> {
  Ok(match one.slot.action {
    Some(BarAction::Settings(tab)) => {
      let Ok(indicator) = tab.indicator();

      match indicator {
        Some(_built_in) => Priority::Required,
        None => Priority::Optional,
      }
    }
    Some(BarAction::Applet(_)) | None => Priority::Optional,
    Some(
      BarAction::Launcher
      | BarAction::Calendar
      | BarAction::Keyboard
      | BarAction::Clipboard
      | BarAction::Workspace(_)
      | BarAction::Music
      | BarAction::Notifications
      | BarAction::Menu(_)
      | BarAction::Volume(_)
      | BarAction::Power(_),
    ) => Priority::Required,
  })
}

fn required_width(bar: &Bar, fitting: Fitting) -> Result<u32, Never> {
  Ok(
    bar
      .left
      .iter()
      .chain(&bar.middle)
      .chain(&bar.right)
      .reject(|one| priority(one) != Ok(Priority::Required))
      .fold(0_u32, |width, one| {
        let Ok(advance) = advance(one, fitting);
        width.within_limits_add(advance)
      }),
  )
}

fn fit_optional(
  bar: &mut Bar,
  mut available: u32,
  measure: impl Fn(&Measured) -> Result<u32, Never>,
) -> Result<(), Never> {
  for group in [&mut bar.left, &mut bar.middle, &mut bar.right] {
    let Ok(left) = fit_group(group, available, &measure);
    available = left;
  }

  Ok(())
}

fn fit_group(
  group: &mut Vec<Measured>,
  mut available: u32,
  measure: &impl Fn(&Measured) -> Result<u32, Never>,
) -> Result<u32, Never> {
  for one in std::mem::take(group) {
    let Ok(importance) = priority(&one);
    let remaining = match importance {
      Priority::Required => Some(available),
      Priority::Optional => {
        let Ok(cost) = measure(&one);

        available.checked_sub(cost)
      }
    };

    match remaining {
      Some(left) => {
        available = left;
        group.push(one);
      }
      None => {}
    }
  }

  Ok(available)
}

fn draw_along(
  bar: &Bar,
  wearing: &Wearing,
  wide: u32,
  placement: Placement,
  fitting: Fitting,
) -> Result<Rendered, Never> {
  let Ok(tall) = fitting.height();
  let (body_y, strip_y) = match placement {
    Placement::Bottom => (fitting.thin, 0),
    Placement::Top | Placement::Left | Placement::Right => (0, fitting.deep),
  };
  let Ok(body_y_2) = fitted::<u32, i32>(body_y);
  let mut shapes = vec![Shape::Panel(Panel {
    at: Point { x: 0, y: 0 },
    size: Size {
      width: wide,
      height: tall,
    },
    round: Round(0),
    fill: wearing.ground,
    edge: Edge::None,
  })];
  let mut touching = Vec::new();

  let Ok(along_the_left) = group(&bar.left, fitting);
  let Ok(middle) = group(&bar.middle, fitting);
  let Ok(right) = group(&bar.right, fitting);
  let free = wide
    .within_limits_subtract(right)
    .within_limits_subtract(middle);
  let halfway = wide.within_limits_subtract(middle).div_ceil(2);
  let Ok(center) = fitted::<u32, i32>(halfway.min(free).max(along_the_left.min(free)));
  let Ok(ends) = fitted::<u32, i32>(wide.within_limits_subtract(right));

  let mut drawing = SlotDrawing {
    fitting,
    wearing,
    shapes: &mut shapes,
    touching: &mut touching,
  };

  for (slots, across) in [(&bar.left, 0), (&bar.middle, center), (&bar.right, ends)] {
    let Ok(()) = drawing.layout(
      slots,
      Point {
        x: across,
        y: body_y_2,
      },
    );
  }

  match bar.filling {
    Filling::None => {}
    Filling::At(thousandths) => {
      let Ok(filled) = filled(wide, thousandths);
      let Ok(down) = fitted::<u32, i32>(strip_y);

      shapes.push(Shape::Panel(Panel {
        at: Point { x: 0, y: down },
        size: Size {
          width: filled,
          height: fitting.thin,
        },
        round: Round(0),
        fill: wearing.fill,
        edge: Edge::None,
      }));
    }
  }

  Ok(Rendered {
    shapes,
    room: Size {
      width: wide,
      height: tall,
    },
    touching,
  })
}

pub fn sidebar(
  bar: &Bar,
  applets: &[Measured],
  wearing: &Wearing,
  room: Size<u32>,
  placement: Placement,
) -> Result<Rendered, Never> {
  let Ok(fitting) = Fitting::of_em();
  draw_sidebar((bar, applets), wearing, room, placement, fitting)
}

pub(crate) fn sidebar_arranged(
  bar: &mut Bar,
  wearing: &Wearing,
  room: Size<u32>,
  placement: Placement,
  fitting: Fitting,
) -> Result<Rendered, Never> {
  let capacity = room.height.within_limits_divide(fitting.deep.max(1));
  let Ok(count) = fitted::<_, u32>(
    bar
      .left
      .len()
      .within_limits_add(bar.middle.len())
      .within_limits_add(bar.right.len()),
  );

  match count.cmp(&capacity) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
      return draw_sidebar((bar, &[]), wearing, room, placement, fitting);
    }
    std::cmp::Ordering::Greater => {}
  }

  let Ok(full_count) = essential(bar, Retain::No);
  let core = match full_count.cmp(&capacity) {
    std::cmp::Ordering::Greater => {
      let Ok(retained) = essential(bar, Retain::Yes);

      for group in [&mut bar.left, &mut bar.middle, &mut bar.right] {
        group.retain(|one| one_of_the_workspaces_no_one_is_on(one) == Ok(Retain::Yes));
      }

      retained
    }
    std::cmp::Ordering::Equal | std::cmp::Ordering::Less => full_count,
  };
  let Ok(()) = fit_optional(bar, capacity.within_limits_subtract(core), |_| Ok(1));

  draw_sidebar((bar, &[]), wearing, room, placement, fitting)
}

fn essential(bar: &Bar, compact: Retain) -> Result<u32, Never> {
  let measured = bar
    .left
    .iter()
    .chain(&bar.middle)
    .chain(&bar.right)
    .reject(|one| {
      let Ok(priority) = priority(one);

      match (priority, compact) {
        (Priority::Optional, _) => true,
        (Priority::Required, Retain::No) => false,
        (Priority::Required, Retain::Yes) => {
          one_of_the_workspaces_no_one_is_on(one) == Ok(Retain::No)
        }
      }
    });
  fitted::<_, u32>(measured.count())
}

fn draw_sidebar(
  (bar, applets): (&Bar, &[Measured]),
  wearing: &Wearing,
  room: Size<u32>,
  placement: Placement,
  fitting: Fitting,
) -> Result<Rendered, Never> {
  let body = room.width.within_limits_subtract(fitting.thin);
  let Ok(inner_x) = draw_inner_x(placement, fitting);
  let capacity = room.height.within_limits_divide(fitting.deep.max(1));
  let Ok([left, middle, right]) = sidebar_slots(bar, applets, capacity);
  let heights = [left.len(), middle.len(), right.len()].map(|length| {
    let Ok(count) = fitted::<_, u32>(length);

    fitting.deep.within_limits_multiply(count)
  });
  let [first, center, last] = heights;
  let end = room.height.within_limits_subtract(last);
  let halfway = room.height.within_limits_subtract(center).div_ceil(2);
  let middle_y = halfway.clamp(first, end.within_limits_subtract(center).max(first));

  let mut shapes = vec![Shape::Panel(Panel {
    at: Point { x: 0, y: 0 },
    size: room,
    round: Round(0),
    fill: wearing.ground,
    edge: Edge::None,
  })];
  let mut touching = Vec::new();
  let Ok(panel_x) = fitted::<u32, i32>(inner_x.within_limits_add(fitting.margin));
  let width = body.within_limits_subtract(fitting.margin.within_limits_multiply(2));
  let height = fitting
    .deep
    .within_limits_subtract(fitting.margin.within_limits_multiply(2));

  let mut drawing = SlotDrawing {
    fitting,
    wearing,
    shapes: &mut shapes,
    touching: &mut touching,
  };

  for (slots, mut y) in [(left, 0), (middle, middle_y), (right, end)] {
    for one in slots {
      let Ok(panel_y) = fitted::<u32, i32>(y.within_limits_add(fitting.margin));
      let panel = Panel {
        at: Point {
          x: panel_x,
          y: panel_y,
        },
        size: Size { width, height },
        round: Round(fitting.round),
        fill: wearing.pink,
        edge: Edge::None,
      };
      let Ok(text_width) = content_width(one, fitting);
      let Ok(pad) = fitted::<u32, i32>(width.within_limits_subtract(text_width).div_ceil(2));
      let Ok(flow) = draw_slots(one, pad);
      let Ok(()) = drawing.draw_slot(one, panel, flow);
      y = y.within_limits_add(fitting.deep);
    }
  }

  match bar.filling {
    Filling::At(thousandths) => {
      let Ok(height_2) = filled(room.height, thousandths);
      let Ok(strip_x) = draw_thousandths(placement, body);
      let Ok(x) = fitted::<u32, i32>(strip_x);

      shapes.push(Shape::Panel(Panel {
        at: Point { x, y: 0 },
        size: Size {
          width: fitting.thin,
          height: height_2,
        },
        round: Round(0),
        fill: wearing.fill,
        edge: Edge::None,
      }));
    }
    Filling::None => {}
  }

  Ok(Rendered {
    shapes,
    room,
    touching,
  })
}

fn draw_inner_x(placement: Placement, fitting: Fitting) -> Result<u32, Never> {
  Ok(match placement {
    Placement::Right => fitting.thin,
    Placement::Top | Placement::Bottom | Placement::Left => 0,
  })
}

fn draw_slots(one: &Measured, pad: i32) -> Result<Flow, Never> {
  Ok(match one.slot.spans.first().map(|span| span.face) {
    Some(Face::SideClock | Face::SideReading) => {
      let Ok(count) = fitted::<_, u32>(one.runs.len());
      Flow::Down(count)
    }
    Some(Face::Icon | Face::Clock | Face::Reading | Face::Small) | None => Flow::Across(pad),
  })
}

fn draw_thousandths(placement: Placement, body: u32) -> Result<u32, Never> {
  Ok(match placement {
    Placement::Right => 0,
    Placement::Top | Placement::Bottom | Placement::Left => body,
  })
}

fn sidebar_slots<'a>(
  bar: &'a Bar,
  applets: &'a [Measured],
  capacity: u32,
) -> Result<[Vec<&'a Measured>; 3], Never> {
  let Ok(left_count) = fitted::<_, u32>(bar.left.len());
  let Ok(middle_count) = fitted::<_, u32>(bar.middle.len());
  let Ok(right_count) = fitted::<_, u32>(bar.right.len());
  let built_in = left_count
    .within_limits_add(middle_count)
    .within_limits_add(right_count);
  let Ok(max_left) = index(capacity);
  let left: Vec<_> = bar
    .left
    .iter()
    .reject(|one| {
      let Ok(keep) = one_of_the_workspaces_no_one_is_on(one);

      matches!(
        (built_in.cmp(&capacity), keep),
        (std::cmp::Ordering::Greater, Retain::No)
      )
    })
    .take(max_left)
    .collect();
  let Ok(shown_left) = fitted::<_, u32>(left.len());
  let after_left = capacity.within_limits_subtract(shown_left);
  let Ok(max_middle) = index(after_left);
  let middle: Vec<_> = bar.middle.iter().take(max_middle).collect();
  let Ok(shown_middle) = fitted::<_, u32>(middle.len());
  let after_middle = after_left.within_limits_subtract(shown_middle);
  let kept_right = right_count.min(after_middle);
  let Ok(max_applets) = index(after_middle.within_limits_subtract(kept_right));
  let Ok(max_right) = index(kept_right);
  let right = applets
    .iter()
    .take(max_applets)
    .chain(bar.right.iter().take(max_right))
    .collect();

  Ok([left, middle, right])
}

pub fn beneath(row: &[Measured], wearing: &Wearing, room: Size<u32>) -> Result<Rendered, Never> {
  let Ok(fitting) = Fitting::of_em();
  let Ok(tall) = fitting.height();
  let Ok(wide) = group(row, fitting);
  let mut shapes = Vec::new();
  let mut touching = Vec::new();

  match row.len() {
    0 => {
      return Ok(Rendered {
        shapes,
        room: Size {
          width: 0,
          height: 0,
        },
        touching,
      });
    }
    1.. => {}
  }

  let Ok(across) = fitted::<u32, i32>(room.width.within_limits_subtract(wide));
  let Ok(down) = fitted::<u32, i32>(tall);
  let under = Point { x: across, y: down };

  shapes.push(Shape::Panel(Panel {
    at: under,
    size: Size {
      width: wide,
      height: fitting.deep,
    },
    round: Round(fitting.round),
    fill: wearing.fill,
    edge: Edge::None,
  }));

  let mut drawing = SlotDrawing {
    fitting,
    wearing,
    shapes: &mut shapes,
    touching: &mut touching,
  };
  let Ok(()) = drawing.layout(row, under);

  Ok(Rendered {
    shapes,
    room: Size {
      width: wide,
      height: fitting.deep,
    },
    touching,
  })
}

enum Flow {
  Across(i32),
  Down(u32),
}

struct SlotDrawing<'a> {
  fitting: Fitting,
  wearing: &'a Wearing,
  shapes: &'a mut Vec<Shape>,
  touching: &'a mut Vec<HitRegion>,
}

impl SlotDrawing<'_> {
  fn layout(&mut self, slots: &[Measured], from: Point<i32>) -> Result<(), Never> {
    let fitting = self.fitting;
    let wearing = self.wearing;
    let Ok(margin) = fitted::<u32, i32>(fitting.margin);
    let Ok(pad) = fitted::<u32, i32>(fitting.pad);
    let mut across = from.x;

    for one in slots {
      let Ok(size) = slab(one, fitting);
      let panel = Panel {
        at: Point {
          x: across.within_limits_add(margin),
          y: from.y.within_limits_add(margin),
        },
        size,
        round: Round(fitting.round),
        fill: wearing.pink,
        edge: Edge::None,
      };

      let Ok(()) = self.draw_slot(one, panel, Flow::Across(pad));
      let Ok(step) = advance(one, fitting);
      let Ok(step_2) = fitted::<u32, i32>(step);

      across = across.within_limits_add(step_2);
    }

    Ok(())
  }

  fn draw_slot(&mut self, measured: &Measured, panel: Panel, flow: Flow) -> Result<(), Never> {
    let fitting = self.fitting;
    let Ok(()) = draw_lit(measured, panel, self.shapes);

    match measured.slot.action {
      Some(action) => {
        let Ok(bounds) = panel.bounds();
        let Ok(margin) = fitted::<u32, i32>(fitting.margin);
        let target = Bounds {
          x0: bounds.x0.within_limits_subtract(margin),
          y0: bounds.y0.within_limits_subtract(margin),
          x1: bounds.x1.within_limits_add(margin),
          y1: bounds.y1.within_limits_add(margin),
        };
        self.touching.push(HitRegion {
          action,
          panel,
          target,
        });
      }
      None => {}
    }

    let Ok(ink) = self.wearing.ink(measured.slot.tone, measured.slot.lit);
    let mut offset = match flow {
      Flow::Across(pad) => pad,
      Flow::Down(_) => 0,
    };

    for (span, run) in measured.slot.spans.iter().zip(&measured.runs) {
      let Ok(font) = fitting.font(span.face);
      let Ok(weight) = span.face.weight();
      let Ok((at, step)) = run_position(panel, *run, &flow, offset, fitting);

      self.shapes.push(Shape::Text(Text {
        at,
        width: run.width,
        said: span.text.clone(),
        weight,
        font,
        ink,
      }));

      offset = offset.within_limits_add(step);
    }

    Ok(())
  }
}

fn draw_lit(measured: &Measured, panel: Panel, shapes: &mut Vec<Shape>) -> Result<(), Never> {
  match measured.slot.lit {
    Lit::Yes => shapes.push(Shape::Panel(panel)),
    Lit::No => {}
  }

  Ok(())
}

fn run_position(
  panel: Panel,
  run: MeasuredRun,
  flow: &Flow,
  offset: i32,
  fitting: Fitting,
) -> Result<(Point<i32>, i32), Never> {
  match flow {
    Flow::Across(_) => {
      let Ok(y) = centered(panel, run);
      let Ok(step) = fitted::<u32, i32>(run.width.within_limits_add(fitting.between));
      Ok((
        Point {
          x: panel.at.x.within_limits_add(offset),
          y,
        },
        step,
      ))
    }
    Flow::Down(count) => {
      let height = panel.size.height.within_limits_divide((*count).max(1));
      let Ok(step) = fitted::<u32, i32>(height);
      let band = Panel {
        at: Point {
          y: panel.at.y.within_limits_add(offset),
          ..panel.at
        },
        size: Size {
          height,
          ..panel.size
        },
        ..panel
      };
      let Ok(y) = centered(band, run);
      let Ok(padding) = fitted::<u32, i32>(
        panel
          .size
          .width
          .within_limits_subtract(run.width)
          .div_ceil(2),
      );
      Ok((
        Point {
          x: panel.at.x.within_limits_add(padding),
          y,
        },
        step,
      ))
    }
  }
}

fn centered(panel: Panel, run: MeasuredRun) -> Result<i32, Never> {
  let Ok(height) = fitted::<u32, i32>(panel.size.height);
  let spare = height
    .within_limits_subtract(run.twice_ink_center)
    .within_limits_add(1)
    .div_euclid(2);

  Ok(panel.at.y.within_limits_add(spare))
}

impl Rendered {
  pub fn on(&self, at: Point<i32>) -> Result<Option<BarAction>, Never> {
    let Ok(hit) = self.hit_at(Some(at));

    Ok(hit.map(|region| region.action))
  }

  pub fn hit_at(&self, at: Option<Point<i32>>) -> Result<Option<&HitRegion>, Never> {
    Ok(at.and_then(|point| {
      self
        .touching
        .iter()
        .find(|hit| hit.target.contains(point) == Ok(Containment::Inside))
    }))
  }

  pub fn show_hover(
    &mut self,
    at: Option<Point<i32>>,
    wearing: Wearing,
  ) -> Result<Option<HitRegion>, Never> {
    let Ok(hit) = self.hit_at(at);
    let target = hit.copied();

    match target {
      Some(region) => {
        let Ok(indicator) = region.indicator(wearing);
        self.shapes.extend(indicator);
      }
      None => {}
    }

    Ok(target)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
  use std::error::Error;

  const SPENT: &str = "ground=2b2029\ntext=f7e7f3\nsoft=e5cde0\npink=ff9ecb\nnight=231b26\nbutter=f2d692\ncoral=ff8f8f\nleaf=9fd88f\nfill=723b5f";

  const SCREEN: Size<u32> = Size {
    width: 1024,
    height: 640,
  };

  const ACROSS: u32 = SCREEN.width;

  fn fitting() -> Result<Fitting, Never> {
    Fitting::of(18)
  }

  fn sample_palette() -> Result<Wearing, PaletteError> {
    let Ok(spent) = console_core_color::palette::read(SPENT);

    Wearing::out_of(&spent)
  }

  fn slot(spans: Vec<Span>, action: Option<BarAction>) -> Result<Measured, Never> {
    let runs = spans
      .iter()
      .map(|one| match one.face {
        Face::Icon => MeasuredRun {
          width: 14,
          twice_ink_center: 26,
        },
        Face::Clock | Face::Reading => MeasuredRun {
          width: 40,
          twice_ink_center: 18,
        },
        Face::SideClock | Face::SideReading | Face::Small => MeasuredRun {
          width: 24,
          twice_ink_center: 11,
        },
      })
      .collect();

    Ok(Measured {
      slot: Slot {
        spans,
        tone: Tone::Plain,
        lit: Lit::No,
        action,
      },
      runs,
    })
  }

  fn icon(icon: &str, action: Option<BarAction>) -> Result<Measured, Never> {
    slot(
      vec![Span {
        text: String::from(icon),
        face: Face::Icon,
      }],
      action,
    )
  }

  fn lit(measured: Measured) -> Result<Measured, Never> {
    Ok(Measured {
      slot: Slot {
        lit: Lit::Yes,
        ..measured.slot
      },
      ..measured
    })
  }

  fn bar(left: Vec<Measured>, middle: Vec<Measured>, right: Vec<Measured>) -> Result<Bar, Never> {
    Ok(Bar {
      left,
      middle,
      right,
      filling: Filling::None,
    })
  }

  fn render(bar: &Bar) -> Result<Rendered, PaletteError> {
    let wearing = sample_palette()?;
    let Ok(drawn) = along(bar, &wearing, SCREEN);

    Ok(drawn)
  }

  fn panels(drawn: &Rendered) -> Result<Vec<Panel>, Never> {
    console_panel_user_interface::ui::shapes::panels(&drawn.shapes)
  }

  fn words(drawn: &Rendered) -> Result<Vec<Text>, Never> {
    console_panel_user_interface::ui::shapes::texts(&drawn.shapes)
  }

  fn far(panel: &Panel) -> Result<i32, Never> {
    let Ok(wide) = fitted::<u32, i32>(panel.size.width);

    Ok(panel.at.x.within_limits_add(wide))
  }

  fn workspace(named: &str, id: i64, lit: Lit) -> Result<Measured, Never> {
    let Ok(one) = slot(
      vec![Span {
        text: String::from(named),
        face: Face::Reading,
      }],
      Some(BarAction::Workspace(id)),
    );

    Ok(Measured {
      slot: Slot { lit, ..one.slot },
      ..one
    })
  }

  fn reading((icon, beside): (&str, &str), tab: SettingsTab) -> Result<Measured, Never> {
    slot(
      vec![
        Span {
          text: String::from(icon),
          face: Face::Icon,
        },
        Span {
          text: String::from(beside),
          face: Face::Small,
        },
      ],
      Some(BarAction::Settings(tab)),
    )
  }

  fn a_bar_of_everything() -> Result<Bar, Never> {
    let Ok(launcher) = icon("\u{f003b}", Some(BarAction::Launcher));
    let Ok(keyboard) = icon("\u{f030c}", Some(BarAction::Keyboard));
    let Ok(first) = workspace("1", 1, Lit::No);
    let Ok(second) = workspace("2", 2, Lit::No);
    let Ok(third) = workspace("3", 3, Lit::Yes);
    let Ok(another) = workspace("+", 4, Lit::No);
    let Ok(clock) = slot(
      vec![Span {
        text: String::from("Sun 20 Sep  02:15"),
        face: Face::Clock,
      }],
      Some(BarAction::Calendar),
    );
    let Ok(music) = icon("\u{f075a}", Some(BarAction::Music));
    let Ok(sound) = reading(("\u{f057e}", "60%"), SettingsTab::Sound);
    let Ok(bluetooth) = icon(
      "\u{f00af}",
      Some(BarAction::Settings(SettingsTab::Bluetooth)),
    );
    let Ok(battery) = reading(("\u{f0079}", "95%"), SettingsTab::Battery);
    let Ok(notifications) = icon("\u{f009c}", Some(BarAction::Notifications));

    bar(
      vec![launcher, keyboard, first, second, third, another],
      vec![clock],
      vec![music, sound, bluetooth, battery, notifications],
    )
  }

  fn does_of(slots: &[Measured]) -> Result<Vec<Option<BarAction>>, Never> {
    Ok(slots.iter().map(|one| one.slot.action).collect())
  }

  fn runs_of(slots: &[Measured]) -> Result<Vec<u32>, Never> {
    Ok(
      slots
        .iter()
        .map(|one| {
          let Ok(runs) = fitted(one.runs.len());

          runs
        })
        .collect(),
    )
  }

  #[test]
  fn a_bar_with_the_room_for_everything_sheds_nothing() {
    let Ok(whole) = a_bar_of_everything();
    let Ok(fitting) = fitting();
    let Ok(shed) = shed(&whole, fitting, ACROSS);

    assert_eq!(shed, whole);
  }

  #[test]
  fn a_bar_with_no_room_keeps_the_workspace_you_are_on_and_drops_the_rest() {
    let Ok(whole) = a_bar_of_everything();
    let Ok(fitting) = fitting();
    let Ok(needs) = needs(&whole, fitting);
    let Ok(shed) = shed(&whole, fitting, needs.within_limits_subtract(100));
    let Ok(kept) = does_of(&shed.left);
    let Ok(shed_runs) = runs_of(&shed.right);
    let Ok(whole_runs) = runs_of(&whole.right);
    let Ok(shed_middle) = does_of(&shed.middle);
    let Ok(whole_middle) = does_of(&whole.middle);

    assert_eq!(
      kept,
      [
        Some(BarAction::Launcher),
        Some(BarAction::Keyboard),
        Some(BarAction::Workspace(3))
      ],
      "the workspaces no one is on should have gone first"
    );
    assert_eq!(shed_runs, whole_runs, "a reading lost its words too soon");
    assert_eq!(shed_middle, whole_middle, "the clock was taken away");
  }

  #[test]
  fn a_bar_with_still_less_room_keeps_the_readings_and_drops_what_they_say() {
    let Ok(whole) = a_bar_of_everything();
    let Ok(fitting) = fitting();
    let Ok(folded) = shed(&whole, fitting, 0);
    let Ok(folded_right) = does_of(&folded.right);
    let Ok(whole_right) = does_of(&whole.right);
    let Ok(folded_runs) = runs_of(&folded.right);
    let Ok(folded_middle) = does_of(&folded.middle);
    let Ok(whole_middle) = does_of(&whole.middle);

    assert_eq!(folded_right, whole_right, "a reading was taken away");
    assert_eq!(folded_runs, [1, 1, 1, 1, 1], "a reading kept its words");
    assert_eq!(folded_middle, whole_middle, "the clock was taken away");
  }

  #[test]
  fn nothing_on_a_turned_screens_bar_is_drawn_over_anything_else() -> Result<(), Box<dyn Error>> {
    let Ok(whole) = a_bar_of_everything();
    let wearing = sample_palette()?;

    for wide in [800_u32, 1024, 1280, 2048, 2560] {
      let room = Size {
        width: wide,
        height: wide.within_limits_multiply(2),
      };
      let Ok(drawn) = along(&whole, &wearing, room);

      for pair in drawn.touching.windows(2) {
        match (pair.first(), pair.get(1)) {
          (Some(one), Some(next)) => {
            let Ok(far) = fitted::<u32, i32>(one.panel.size.width);

            assert!(
              one.panel.at.x.within_limits_add(far) <= next.panel.at.x,
              "at {wide} across, {:?} is drawn over {:?}",
              one.action,
              next.action
            );
          }
          (_one, _next) => {}
        }
      }
    }

    Ok(())
  }

  #[test]
  fn the_shares_land_on_the_numbers_the_stylesheet_held() {
    let Ok(one) = fitting();
    let Ok(tall) = one.height();
    let size = |face| {
      let Ok(font) = one.font(face);

      font.height
    };

    assert_eq!(one.deep, 38, "the bar was 38 points deep on this screen");
    assert_eq!(one.thin, 2, "the strip was a row");
    assert_eq!(
      one.pad, 15,
      "the padding a thumb lands on was 15 either side"
    );
    assert_eq!(one.margin, 2);
    assert_eq!(one.round, 4);
    assert_eq!(one.between, 4);
    assert_eq!(
      tall, 40,
      "the bar and the strip reserved 40 points between them"
    );
    assert_eq!(size(Face::Icon), 22);
    assert_eq!(size(Face::Clock), 16);
    assert_eq!(size(Face::Reading), 16);
    assert_eq!(size(Face::Small), 12);
  }

  #[test]
  fn a_bigger_em_is_a_bigger_bar_in_proportion_and_the_icons_still_fit_in_it() {
    let Ok(one) = Fitting::of(18);
    let Ok(twice) = Fitting::of(36);

    assert!(
      twice.deep.abs_diff(one.deep.within_limits_multiply(2)) <= 1,
      "twice the type should be twice the bar: {} against {}",
      twice.deep,
      one.deep
    );
    assert!(
      twice.pad.abs_diff(one.pad.within_limits_multiply(2)) <= 1,
      "{twice:?} against {one:?}"
    );

    for em in [12_u32, 18, 24, 36] {
      let Ok(fitting) = Fitting::of(em);
      let Ok(icon) = fitting.font(Face::Icon);
      let room = fitting
        .deep
        .within_limits_subtract(fitting.margin.within_limits_multiply(2));

      assert!(
        icon.height <= room,
        "at an em of {em} an icon {} tall is in {room}",
        icon.height
      );
    }
  }

  #[test]
  fn a_share_of_nothing_is_nothing_and_a_share_of_everything_is_everything() {
    let share = |thousandths| {
      let Ok(share) = Share::of(thousandths);

      share
    };

    assert_eq!(share(0).spent(640), Ok(0));
    assert_eq!(share(1000).spent(640), Ok(640));
    assert_eq!(share(500).spent(640), Ok(320));
    assert_eq!(share(59).spent(0), Ok(0));
  }

  #[test]
  fn a_slab_is_what_it_says_and_the_padding_a_thumb_lands_on() {
    let Ok(one) = fitting();
    let Ok(bluetooth) = icon("\u{f00af}", None);
    let Ok(size) = slab(&bluetooth, one);

    assert_eq!(
      size.width,
      one.pad.within_limits_multiply(2).within_limits_add(14)
    );
    assert_eq!(
      size.height,
      one
        .deep
        .within_limits_subtract(one.margin.within_limits_multiply(2))
    );
  }

  #[test]
  fn a_slot_saying_two_things_puts_a_gap_between_them_and_pads_the_pair() {
    let Ok(both) = slot(
      vec![
        Span {
          text: String::from("\u{f0079}"),
          face: Face::Icon,
        },
        Span {
          text: String::from("64%"),
          face: Face::Small,
        },
      ],
      None,
    );
    let Ok(fitting) = fitting();
    let Ok(one) = slab(&both, fitting);
    let padded = fitting
      .pad
      .within_limits_multiply(2)
      .within_limits_add(fitting.between);

    assert_eq!(
      one.width,
      padded.within_limits_add(14).within_limits_add(24)
    );
  }

  #[test]
  fn nothing_that_can_be_pressed_is_smaller_than_a_thumb() -> Result<(), Box<dyn Error>> {
    let Ok(launcher) = icon("\u{f0004}", Some(BarAction::Launcher));
    let Ok(bar) = bar(vec![launcher], vec![], vec![]);
    let drawn = render(&bar)?;

    for touching in &drawn.touching {
      assert!(
        touching.panel.size.width.min(touching.panel.size.height) >= 30,
        "{:?} is smaller than a thumb at arm's length",
        touching.panel.size
      );
    }

    assert_eq!(drawn.touching.len(), 1);

    Ok(())
  }

  #[test]
  fn the_left_group_starts_at_the_left_edge_and_the_right_group_ends_at_the_right()
  -> Result<(), Box<dyn Error>> {
    let Ok(launcher) = icon("\u{f0004}", Some(BarAction::Launcher));
    let Ok(notifications) = icon("\u{f009c}", Some(BarAction::Notifications));
    let Ok(launcher_2) = lit(launcher);
    let Ok(notifications_2) = lit(notifications);
    let Ok(bar) = bar(vec![launcher_2], vec![], vec![notifications_2]);
    let drawn = render(&bar)?;
    let Ok(fitting) = fitting();
    let round = Round(fitting.round);
    let Ok(panels) = panels(&drawn);
    let slabs: Vec<Panel> = panels
      .into_iter()
      .reject(|panel| panel.round != round)
      .collect();
    let Ok(margin) = fitted::<u32, i32>(fitting.margin);
    let Ok(across) = fitted::<u32, i32>(ACROSS);

    match slabs.as_slice() {
      [left, right] => {
        let Ok(far) = far(right);

        assert_eq!(
          left.at.x, margin,
          "the first slab is not against the left edge"
        );
        assert_eq!(
          far,
          across.within_limits_subtract(margin),
          "the last slab is not against the right edge"
        );

        Ok(())
      }
      other => Err(Box::from(format!(
        "two lit slabs should be drawn: {other:?}"
      ))),
    }
  }

  #[test]
  fn the_middle_is_the_middle_however_wide_the_screen_is() -> Result<(), Box<dyn Error>> {
    let Ok(clock) = slot(
      vec![Span {
        text: String::from("14:30"),
        face: Face::Clock,
      }],
      None,
    );
    let one = [clock.clone()];
    let Ok(bar) = bar(vec![], vec![clock], vec![]);
    let wearing = sample_palette()?;

    for wide in [640_u32, 1024, 1280] {
      let room = Size {
        width: wide,
        height: SCREEN.height,
      };
      let Ok(fitting) = Fitting::of_em();
      let Ok(drawn) = along(&bar, &wearing, room);
      let Ok(one_2) = group(&one, fitting);
      let Ok(words) = words(&drawn);
      let run = words.first().ok_or("the clock should be drawn")?;
      let Ok(from) = fitted::<u32, i32>(wide.within_limits_subtract(one_2).div_ceil(2));
      let Ok(into) = fitted::<u32, i32>(fitting.margin.within_limits_add(fitting.pad));

      assert_eq!(run.at.x, from.within_limits_add(into), "at {wide} across");
    }

    Ok(())
  }

  #[test]
  fn lighting_a_slot_moves_nothing_along_the_bar() -> Result<(), Box<dyn Error>> {
    let Ok(launcher) = icon("\u{f0004}", Some(BarAction::Launcher));
    let Ok(keyboard) = icon("\u{f0311}", Some(BarAction::Keyboard));
    let Ok(lit_launcher) = lit(launcher.clone());
    let Ok(dark) = bar(vec![launcher, keyboard.clone()], vec![], vec![]);
    let Ok(alight) = bar(vec![lit_launcher, keyboard], vec![], vec![]);
    let dark_2 = render(&dark)?;
    let alight_2 = render(&alight)?;
    let Ok(dark_words) = words(&dark_2);
    let Ok(alight_words) = words(&alight_2);

    let placed = |drawn: &Rendered| {
      drawn
        .touching
        .iter()
        .map(|touching| touching.panel.at)
        .collect::<Vec<_>>()
    };

    assert_eq!(placed(&dark_2), placed(&alight_2));
    assert_eq!(
      dark_words.iter().map(|run| run.at).collect::<Vec<_>>(),
      alight_words.iter().map(|run| run.at).collect::<Vec<_>>()
    );

    Ok(())
  }

  #[test]
  fn an_unlit_slot_draws_no_slab_and_the_bar_shows_through() -> Result<(), Box<dyn Error>> {
    let Ok(launcher) = icon("\u{f0004}", Some(BarAction::Launcher));
    let Ok(lit_launcher) = lit(launcher.clone());
    let Ok(dark) = bar(vec![launcher], vec![], vec![]);
    let Ok(alight) = bar(vec![lit_launcher], vec![], vec![]);
    let dark_2 = render(&dark)?;
    let alight_2 = render(&alight)?;
    let Ok(dark_3) = panels(&dark_2);
    let Ok(alight_3) = panels(&alight_2);

    assert_eq!(dark_3.len(), 1, "an unlit slot drew something under itself");
    assert_eq!(alight_3.len(), 2, "a lit slot drew no slab");

    Ok(())
  }

  #[test]
  fn a_lit_slot_wears_the_deepest_ink_because_it_is_standing_on_pink()
  -> Result<(), Box<dyn Error>> {
    let Ok(launcher) = icon("\u{f0004}", Some(BarAction::Launcher));
    let Ok(launcher_2) = lit(launcher);
    let Ok(bar) = bar(vec![launcher_2], vec![], vec![]);
    let alight = render(&bar)?;
    let worn = sample_palette()?;
    let Ok(words) = words(&alight);

    assert_eq!(words.first().map(|run| run.ink), Some(worn.night));

    Ok(())
  }

  #[test]
  fn a_reading_and_a_thing_that_is_pressed_are_not_the_same_color_at_rest()
  -> Result<(), Box<dyn Error>> {
    let worn = sample_palette()?;
    let ink = |tone| {
      let Ok(ink) = worn.ink(tone, Lit::No);

      ink
    };

    assert_eq!(ink(Tone::Plain), worn.text);
    assert_eq!(ink(Tone::Pressed), worn.pink);
    assert_eq!(ink(Tone::Secondary), worn.soft);
    assert_ne!(ink(Tone::Plain), ink(Tone::Pressed));
    assert_ne!(ink(Tone::Plain), ink(Tone::Secondary));

    Ok(())
  }

  #[test]
  fn every_run_a_slot_says_is_drawn_and_not_only_the_first() -> Result<(), Box<dyn Error>> {
    let Ok(charge) = reading(("\u{f0079}", "64%"), SettingsTab::Battery);
    let Ok(bar) = bar(vec![], vec![], vec![charge]);
    let drawn = render(&bar)?;
    let Ok(words) = words(&drawn);
    let said: Vec<String> = words.into_iter().map(|run| run.said).collect();

    assert_eq!(said, [String::from("\u{f0079}"), String::from("64%")]);

    Ok(())
  }

  #[test]
  fn what_a_slot_says_is_centred_down_the_bar_whatever_height_it_came_out()
  -> Result<(), Box<dyn Error>> {
    let Ok(charge) = slot(
      vec![
        Span {
          text: String::from("\u{f0079}"),
          face: Face::Icon,
        },
        Span {
          text: String::from("64%"),
          face: Face::Small,
        },
      ],
      None,
    );
    let Ok(bar) = bar(vec![charge], vec![], vec![]);
    let drawn = render(&bar)?;
    let Ok(words) = words(&drawn);
    let middles: Vec<u32> = words
      .iter()
      .zip([26_u32, 11])
      .map(|(run, tall)| {
        let Ok(down) = fitted::<i32, u32>(run.at.y);

        down.within_limits_multiply(2).within_limits_add(tall)
      })
      .collect();

    match middles.as_slice() {
      [icon, beside] => {
        assert!(
          icon.abs_diff(*beside) <= 1,
          "the icon and the reading beside it sit on different lines: {icon} and {beside}"
        );

        Ok(())
      }
      other => Err(Box::from(format!("two runs should be drawn: {other:?}"))),
    }
  }

  #[test]
  fn a_thumb_on_the_second_icon_is_on_the_second_icon() -> Result<(), Box<dyn Error>> {
    let Ok(launcher) = icon("\u{f0004}", Some(BarAction::Launcher));
    let Ok(keyboard) = icon("\u{f0311}", Some(BarAction::Keyboard));
    let Ok(bar) = bar(vec![launcher, keyboard], vec![], vec![]);
    let drawn = render(&bar)?;
    let second = drawn
      .touching
      .get(1)
      .ok_or("two slots should answer a tap")?;
    let Ok(found) = drawn.on(Point {
      x: second.panel.at.x.within_limits_add(2),
      y: 20,
    });

    assert_eq!(found, Some(BarAction::Keyboard));

    use console_panel_user_interface::ui::surface::{
      KeyboardFocus,
      layer_focus::{Command, Selection},
    };
    let actions: Vec<_> = drawn.touching.iter().map(|region| region.action).collect();
    let mut selected = Selection::Idle;
    let Ok(now) =
      console_operating_system_waiting::clock::SystemMonotonicClock::run(console_core_time::monotonic_time());
    let Ok(()) = selected.enter(&actions, now);
    let Ok(()) = selected.observe(KeyboardFocus::Here, now);
    assert_eq!(selected.pressed(Command::Next, &actions), Ok(None));
    assert_eq!(selected.pressed(Command::Activate, &actions), Ok(found));

    Ok(())
  }

  #[test]
  fn every_reachable_point_in_a_settings_slot_opens_its_own_tab() -> Result<(), Box<dyn Error>> {
    let tabs = [
      SettingsTab::Sound,
      SettingsTab::Bluetooth,
      SettingsTab::Wifi,
      SettingsTab::Battery,
    ];
    let slots = tabs.map(|tab| {
      let Ok(slot) = icon("x", Some(BarAction::Settings(tab)));
      slot
    });
    let Ok(bar) = bar(vec![], vec![], slots.to_vec());
    let wearing = sample_palette()?;
    let Ok(edge) = fitted::<u32, i32>(console_device_visibility::CONTROL_CENTER_EDGE);

    for &thickness in Thickness::VARIANTS {
      let Ok(fitting) = Fitting::for_thickness(thickness);
      let Ok(margin) = fitted::<u32, i32>(fitting.margin);
      let Ok(depth) = fitted::<u32, i32>(fitting.deep);
      let Ok(drawn) = draw_along(&bar, &wearing, 1000, Placement::Top, fitting);
      assert!(
        edge <= margin,
        "Control Center intercepts the painted button"
      );
      assert_eq!(drawn.touching.len(), tabs.len());

      for (hit, tab) in drawn.touching.iter().zip(tabs) {
        let Ok(bounds) = hit.panel.bounds();

        for x in bounds.x0.within_limits_subtract(margin)..bounds.x1.within_limits_add(margin) {
          for y in edge..depth {
            assert_eq!(drawn.on(Point { x, y }), Ok(Some(BarAction::Settings(tab))));
          }
        }
      }
    }

    Ok(())
  }

  #[test]
  fn a_thumb_on_the_bar_itself_is_on_nothing() -> Result<(), Box<dyn Error>> {
    let Ok(launcher) = icon("\u{f0004}", Some(BarAction::Launcher));
    let Ok(bar) = bar(vec![launcher], vec![], vec![]);
    let drawn = render(&bar)?;
    let Ok(middle) = drawn.on(Point { x: 500, y: 20 });
    let Ok(under) = drawn.on(Point { x: 20, y: 38 });

    assert_eq!(middle, None, "the empty middle of the bar opened something");
    assert_eq!(under, None, "the strip under the bar opened something");

    Ok(())
  }

  #[test]
  fn a_slot_that_only_reads_answers_no_tap_at_all() -> Result<(), Box<dyn Error>> {
    let Ok(clock) = slot(
      vec![Span {
        text: String::from("14:30"),
        face: Face::Clock,
      }],
      None,
    );
    let Ok(bar) = bar(vec![], vec![clock], vec![]);
    let drawn = render(&bar)?;

    assert!(drawn.touching.is_empty(), "the clock answered a tap");

    Ok(())
  }

  #[test]
  fn the_strip_is_the_last_rows_of_the_bar_and_is_drawn_nowhere_else()
  -> Result<(), Box<dyn Error>> {
    let Ok(fitting) = fitting();
    let Ok(tall) = fitting.height();
    let Ok(empty) = bar(vec![], vec![], vec![]);
    let running = Bar {
      filling: Filling::At(500),
      ..empty
    };
    let drawn = render(&running)?;
    let Ok(down) = fitted::<u32, i32>(fitting.deep);
    let Ok(panels) = panels(&drawn);

    assert_eq!(
      drawn.room,
      Size {
        width: ACROSS,
        height: tall
      }
    );

    match panels.as_slice() {
      [ground, strip] => {
        assert_eq!(
          ground.size.height, tall,
          "the bar's own ground is not the whole surface"
        );
        assert_eq!(strip.at.y, down);
        assert_eq!(strip.size.height, fitting.thin);

        Ok(())
      }
      other => Err(Box::from(format!(
        "a ground and a fill should be drawn: {other:?}"
      ))),
    }
  }

  #[test]
  fn nothing_fills_the_strip_while_nothing_is_running() -> Result<(), Box<dyn Error>> {
    let Ok(bar) = bar(vec![], vec![], vec![]);
    let drawn = render(&bar)?;
    let Ok(panels) = panels(&drawn);

    assert_eq!(
      panels.len(),
      1,
      "something filled the strip with no apply running"
    );

    Ok(())
  }

  #[test]
  fn the_strip_only_reaches_the_end_when_the_thing_does() {
    let whole = Share::WHOLE.get();
    let Ok(whole_2) = fitted::<u32, u16>(whole);

    assert_eq!(filled(ACROSS, 0), Ok(0));
    assert_eq!(filled(ACROSS, whole_2), Ok(ACROSS));
    assert_eq!(filled(ACROSS, u16::MAX), Ok(ACROSS));

    for thousandth in 1..whole_2 {
      let Ok(filled) = filled(ACROSS, thousandth);

      assert!(
        (1..ACROSS).contains(&filled),
        "{thousandth} of a thousand filled {filled} of {ACROSS}"
      );
    }
  }

  #[test]
  fn a_palette_that_does_not_spend_what_the_bar_wears_names_it() {
    let mut spent = BTreeMap::new();

    spent.insert(String::from("ground"), String::from("2b2029"));

    assert_eq!(Wearing::out_of(&spent), Err(PaletteError::Absent("text")));
  }

  #[test]
  fn the_bar_wears_nothing_the_palette_is_not_asked_for() -> Result<(), PaletteError> {
    let mut spent = BTreeMap::new();

    for named in SPENDS {
      spent.insert(String::from(named), String::from("2b2029"));
    }

    let _dressed = Wearing::out_of(&spent)?;

    Ok(())
  }
}
