//! The greeter as shapes: the rows of dots, the lines between the dots
//! drawn so far, Login under them, and what is happening above them, each
//! line of it centred on its own.
//!
//! The rows are laid out in its own room and scaled whole into the middle
//! of the screen, so the dots keep the shape they were drawn in on any panel.
//! A dot in the pattern is filled with the accent and joined to the dot before
//! it, and while a finger is down the last dot is joined to the finger too, so
//! the line being drawn is under the hand drawing it. The dot the cursor is on
//! wears a heavier edge in the text color, which is the one thing on the
//! screen that has to be found at a glance.
//!
//! A touch lands in the screen's own points and the pattern is decided in the
//! room's, so [`in_the_room`] is the same placing walked backwards, and
//! [`from_the_room`] is where a hand has to go to press a dot.
//!
//! The bar is drawn over all of it, at the top and at the size it is on the
//! desktop: the desktop is drawn [`DRAWN_AT`] points across whatever the panel's
//! pixels, so a screen with no compositor to scale it draws the bar into a room
//! that wide and paints it up to the pixels, and a finger on it is walked back
//! down by [`on_the_bar`]. Over a session the compositor has done that already
//! and the room is the surface. While the pad is on the bar the ring wears no
//! cursor.

use console_core_arithmetic::{WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use std::collections::BTreeSet;

use console_core_color::palette::Wearing;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32, whole_u32};
use console_core_shapes::{Edge, Font, Line, Panel, Round, Shape, Text, Weight};
use console_draw_painting::{Cannot, Frame, Run, measure_text, onto, over, wrapped};
use console_login_pattern::{DOTS, LOGIN, LOGIN_SIZE, ROOM, Target, dot};
use console_screen::DRAWN_AT;
use console_status_bar::showing::{self, Rendered};

use crate::greeting::{FINGERPRINT_BUTTON, FINGERPRINT_SIZE, Fingerprint, FingerprintFocus};

use crate::greeting::{GreeterState, Greeting, Status};

pub const FONT: &str = "Noto Sans";

const FILLS: f64 = 0.7;

const LINE: u32 = 6;

const EDGE: u32 = 2;

const CURSOR: u32 = 5;

const WORDS: u32 = 22;

const MAX_FRAME_BYTES: u64 = 512 * 1024 * 1024;

const ABOVE: i32 = -12;

const LOGGING_IN: &str = "Sign in";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cursor {
  On,
  Off,
}

fn cursor(on: Option<Target>, here: Target) -> Result<Cursor, Never> {
  Ok(match Equality::from(on == Some(here)) {
    Equality::Equal => Cursor::On,
    Equality::Unequal => Cursor::Off,
  })
}

#[derive(Debug, Clone, Copy)]
pub struct Worn<'a> {
  pub ring: &'a Wearing,
  pub bar: &'a showing::Wearing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderedFrame {
  pub pixels: Vec<u8>,
  pub bar: Rendered,
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "scale is the ratio of canvas pixels to logical room units"
  )
)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
  origin: Point<f64>,
  scale: f64,
}

impl Placed {
  fn of(canvas: Size<u32>) -> Result<Placed, Never> {
    let wide = f64::from(canvas.width);
    let tall = f64::from(canvas.height);
    let scale = (wide / f64::from(ROOM.width)).min(tall / f64::from(ROOM.height)) * FILLS;
    let origin = Point {
      x: (wide - f64::from(ROOM.width) * scale) / 2.0,
      y: (tall - f64::from(ROOM.height) * scale) / 2.0,
    };

    Ok(Placed { origin, scale })
  }

  fn room(&self, at: Point<f64>) -> Result<Point<i32>, Never> {
    let Ok(across) = toward_zero_i32((at.x - self.origin.x) / self.scale);
    let Ok(down) = toward_zero_i32((at.y - self.origin.y) / self.scale);

    Ok(Point { x: across, y: down })
  }

  fn point(&self, at: Point<i32>) -> Result<Point<i32>, Never> {
    let Ok(across) = toward_zero_i32(self.origin.x + f64::from(at.x) * self.scale);
    let Ok(down) = toward_zero_i32(self.origin.y + f64::from(at.y) * self.scale);

    Ok(Point { x: across, y: down })
  }

  fn length(&self, many: u32) -> Result<u32, Never> {
    whole_u32(f64::from(many) * self.scale)
  }

  fn size(&self, size: Size<u32>) -> Result<Size<u32>, Never> {
    let Ok(wide) = self.length(size.width);
    let Ok(tall) = self.length(size.height);

    Ok(Size {
      width: wide,
      height: tall,
    })
  }

  fn corner(&self, centre: Point<i32>, size: Size<u32>) -> Result<Point<i32>, Never> {
    let Ok(middle) = self.point(centre);
    let Ok(scaled) = self.size(size);
    let Ok(half_wide) = toward_zero_i32(f64::from(scaled.width) / 2.0);
    let Ok(half_tall) = toward_zero_i32(f64::from(scaled.height) / 2.0);

    Ok(Point {
      x: middle.x.within_limits_subtract(half_wide),
      y: middle.y.within_limits_subtract(half_tall),
    })
  }
}

pub fn in_the_room(canvas: Size<u32>, at: Point<f64>) -> Result<Point<i32>, Never> {
  let Ok(placed) = Placed::of(canvas);

  placed.room(at)
}

pub fn from_the_room(canvas: Size<u32>, at: Point<i32>) -> Result<Point<i32>, Never> {
  let Ok(placed) = Placed::of(canvas);

  placed.point(at)
}

fn scale(canvas: Size<u32>) -> Result<f64, Never> {
  Ok(f64::from(canvas.width) / f64::from(DRAWN_AT.0.max(1)))
}

pub fn bar_room(canvas: Size<u32>) -> Result<Size<u32>, Never> {
  let Ok(scale) = scale(canvas);
  let Ok(tall) = whole_u32(f64::from(canvas.height) / scale);

  Ok(Size {
    width: DRAWN_AT.0,
    height: tall,
  })
}

pub fn on_the_bar(canvas: Size<u32>, at: Point<f64>) -> Result<Point<i32>, Never> {
  let Ok(scale) = scale(canvas);
  let Ok(across) = toward_zero_i32(at.x / scale);
  let Ok(down) = toward_zero_i32(at.y / scale);

  Ok(Point { x: across, y: down })
}

pub fn painted(
  into: Vec<u8>,
  state: &GreeterState,
  worn: Worn<'_>,
  canvas: Size<u32>,
) -> Result<Result<RenderedFrame, Cannot>, Never> {
  let bytes = u64::from(canvas.width)
    .within_limits_multiply(u64::from(canvas.height))
    .within_limits_multiply(4);

  match bytes {
    0..=MAX_FRAME_BYTES => {}
    _ => {
      return Ok(Err(Cannot::Buffer {
        device: canvas,
        bytes: MAX_FRAME_BYTES,
      }));
    }
  }

  let Ok(long) = console_core_number_conversion::index(bytes);
  let mut pixels = into;

  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "the total frame size is limited to MAX_FRAME_BYTES before it is passed to the allocator"
    )
  )]
  let allocation = pixels.try_reserve_exact(long.within_limits_subtract(pixels.len()));

  match allocation {
    Ok(()) => {}
    Err(_allocation) => {
      let Ok(available) = fitted::<_, u64>(pixels.capacity());

      return Ok(Err(Cannot::Buffer {
        device: canvas,
        bytes: available,
      }));
    }
  }

  #[cfg_attr(
    dylint_lib = "explicit088_no_arriving_length",
    expect(
      explicit088_no_arriving_length,
      reason = "the frame size is bounded and its storage has already been reserved"
    )
  )]
  pixels.resize(long, 0);

  let Ok(shapes) = under_the_bar(state, worn.ring, canvas, LOGGING_IN);
  let Ok(room) = bar_room(canvas);
  let Ok(bar) = state.bar.pictured(worn.bar, room);

  let Ok(both) = painted_both(canvas, &mut pixels, &shapes, room, &bar);

  Ok(both.map(|()| RenderedFrame { pixels, bar }))
}

fn painted_both(
  canvas: Size<u32>,
  pixels: &mut Vec<u8>,
  shapes: &[Shape],
  room: Size<u32>,
  bar: &Rendered,
) -> Result<core::result::Result<(), Cannot>, Never> {
  let ring = onto(
    pixels,
    Frame {
      device: canvas,
      points: canvas,
    },
    shapes,
  );
  Ok(match ring {
    Ok(()) => over(
      pixels,
      Frame {
        device: canvas,
        points: room,
      },
      &bar.shapes,
    ),
    Err(why) => Err(why),
  })
}

pub fn over_a_session(
  state: &GreeterState,
  worn: Worn<'_>,
  logical: Size<u32>,
  button: &str,
) -> Result<(Vec<Shape>, Rendered), Never> {
  let Ok(mut shapes) = under_the_bar(state, worn.ring, logical, button);
  let Ok(bar) = state.bar.pictured(worn.bar, logical);

  shapes.extend(bar.shapes.iter().cloned());

  Ok((shapes, bar))
}

pub fn picture(
  greeting: &Greeting,
  wearing: &Wearing,
  canvas: Size<u32>,
) -> Result<Vec<Shape>, Never> {
  render(greeting, wearing, canvas, LOGGING_IN)
}

pub fn under_the_bar(
  state: &GreeterState,
  wearing: &Wearing,
  canvas: Size<u32>,
  button: &str,
) -> Result<Vec<Shape>, Never> {
  let focus = match (state.bar.focus, state.fingerprint_focus) {
    (Some(_), _) => RingFocus::Bar,
    (None, FingerprintFocus::Focused) => RingFocus::Fingerprint,
    (None, FingerprintFocus::Initial | FingerprintFocus::Elsewhere) => {
      RingFocus::Pattern(state.greeting.pattern.at)
    }
  };

  ring(
    &state.greeting,
    wearing,
    canvas,
    Looks {
      button,
      focus,
      fingerprint: state.fingerprint,
    },
  )
}

pub fn render(
  greeting: &Greeting,
  wearing: &Wearing,
  canvas: Size<u32>,
  button: &str,
) -> Result<Vec<Shape>, Never> {
  ring(
    greeting,
    wearing,
    canvas,
    Looks {
      button,
      focus: RingFocus::Pattern(greeting.pattern.at),
      fingerprint: Fingerprint::Hidden,
    },
  )
}

#[derive(Debug, Clone, Copy)]
struct Looks<'a> {
  button: &'a str,
  focus: RingFocus,
  fingerprint: Fingerprint,
}

#[derive(Debug, Clone, Copy)]
enum RingFocus {
  Bar,
  Pattern(Target),
  Fingerprint,
}

fn trace_pattern(
  greeting: &Greeting,
  placed: &Placed,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let dot_at = |at_2: &u32| {
    let Ok(dot) = dot(*at_2);

    dot
  };

  for pair in greeting.pattern.path.windows(2) {
    let ends = (pair.first().and_then(dot_at), pair.get(1).and_then(dot_at));

    match ends {
      (Some(from), Some(to)) => {
        let Ok(from_2) = placed.point(from.centre);
        let Ok(to_2) = placed.point(to.centre);
        let Ok(wide) = placed.length(LINE);

        shapes.push(Shape::Line(Line {
          from: from_2,
          to: to_2,
          width: wide,
          color: wearing.pink,
        }));
      }
      (Some(_), None) | (None, _) => {}
    }
  }

  let last = greeting.pattern.path.last().and_then(dot_at);

  match (last, greeting.pattern.finger) {
    (Some(last_2), Some(finger)) => {
      let Ok(from) = placed.point(last_2.centre);
      let Ok(to) = placed.point(finger);
      let Ok(wide) = placed.length(LINE);

      shapes.push(Shape::Line(Line {
        from,
        to,
        width: wide,
        color: wearing.pink,
      }));
    }
    (Some(_), None) | (None, _) => {}
  }

  Ok(())
}

enum DotFill {
  Visited,
  Bare,
}

impl From<bool> for DotFill {
  fn from(visited: bool) -> Self {
    match visited {
      true => Self::Visited,
      false => Self::Bare,
    }
  }
}

fn ring(
  greeting: &Greeting,
  wearing: &Wearing,
  canvas: Size<u32>,
  looks: Looks<'_>,
) -> Result<Vec<Shape>, Never> {
  let at = match looks.focus {
    RingFocus::Pattern(target) => Some(target),
    RingFocus::Bar | RingFocus::Fingerprint => None,
  };
  let Ok(placed) = Placed::of(canvas);
  let mut shapes = vec![Shape::Panel(Panel {
    at: Point { x: 0, y: 0 },
    size: canvas,
    round: Round(0),
    fill: wearing.ground,
    edge: Edge::None,
  })];

  let Ok(()) = trace_pattern(greeting, &placed, wearing, &mut shapes);

  let Ok(()) = draw_dots(&greeting.pattern.path, at, &placed, wearing, &mut shapes);
  let Ok(on) = cursor(at, Target::Login);
  let Ok(tall) = placed.length(WORDS);
  let font = Font {
    family: FONT.to_string(),
    height: tall,
  };
  let Ok(login) = action(&placed, wearing, &font, Action::Submit(looks.button), on);
  shapes.extend(login);
  let Ok(()) = draw_fingerprint(looks, &placed, wearing, &font, &mut shapes);
  let Ok(message) = message(greeting);

  match message {
    Some(text) => {
      let Ok(above) = placed.point(Point {
        x: LOGIN.x,
        y: ABOVE,
      });
      let Ok(wide) = whole_u32(f64::from(canvas.width) * FILLS);
      let run = Run {
        said: text,
        weight: Weight::Plain,
        width: wide,
      };
      let Ok(()) = draw_message(run, above, &font, wearing, &mut shapes);
    }
    None => {}
  }

  Ok(shapes)
}

fn draw_dots(
  path: &[u32],
  at: Option<Target>,
  placed: &Placed,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let walked: BTreeSet<u32> = path.iter().copied().collect();

  for (number, dot) in (0..).zip(DOTS.iter()) {
    let fill = match DotFill::from(walked.contains(&number)) {
      DotFill::Visited => wearing.pink,
      DotFill::Bare => wearing.panel,
    };
    let Ok(on) = cursor(at, Target::Dot(number));
    let Ok(edge) = edge(on, wearing, placed);
    let Ok(corner) = placed.corner(dot.centre, dot.size);
    let Ok(size) = placed.size(dot.size);

    shapes.push(Shape::Panel(Panel {
      at: corner,
      size,
      round: Round(size.width.min(size.height).within_limits_divide(2)),
      fill,
      edge,
    }));
  }

  Ok(())
}

fn fingerprint_label(fingerprint: Fingerprint) -> Result<Option<&'static str>, Never> {
  Ok(match fingerprint {
    Fingerprint::Hidden => None,
    Fingerprint::Available => Some("Fingerprint"),
    Fingerprint::Scanning => Some("Scan finger"),
    Fingerprint::Retry => Some("Retry scan"),
  })
}

fn draw_fingerprint(
  looks: Looks<'_>,
  placed: &Placed,
  wearing: &Wearing,
  font: &Font,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(available) = fingerprint_label(looks.fingerprint);
  let label = match available {
    Some(text) => text,
    None => return Ok(()),
  };
  let on = match looks.focus {
    RingFocus::Fingerprint => Cursor::On,
    RingFocus::Bar | RingFocus::Pattern(_) => Cursor::Off,
  };
  let Ok(button) = action(placed, wearing, font, Action::Fingerprint(label), on);
  shapes.extend(button);
  Ok(())
}

fn draw_message(
  run: Run<'_>,
  above: Point<i32>,
  font: &Font,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(lines) = wrapped(run, font);
  let mut bottom = above.y;

  for line in lines.into_iter().rev() {
    let Ok(ink) = measure_text(Run { said: &line, ..run }, font);
    let Ok(tall) = fitted::<u32, i32>(ink.height);
    let Ok(half_wide) = fitted::<u32, i32>(ink.width.within_limits_divide(2));

    bottom = bottom.within_limits_subtract(tall);
    shapes.push(Shape::Text(Text {
      at: Point {
        x: above.x.within_limits_subtract(half_wide),
        y: bottom,
      },
      width: run.width,
      said: line,
      weight: run.weight,
      font: font.clone(),
      ink: wearing.soft,
    }));
  }

  Ok(())
}

enum Action<'a> {
  Submit(&'a str),
  Fingerprint(&'a str),
}

fn action(
  placed: &Placed,
  wearing: &Wearing,
  font: &Font,
  action: Action<'_>,
  on: Cursor,
) -> Result<[Shape; 2], Never> {
  let (label, centre, size, fill, ink) = match action {
    Action::Submit(label) => (label, LOGIN, LOGIN_SIZE, wearing.pink, wearing.night),
    Action::Fingerprint(label) => (
      label,
      FINGERPRINT_BUTTON,
      FINGERPRINT_SIZE,
      wearing.panel,
      wearing.text,
    ),
  };
  let Ok(edge) = edge(on, wearing, placed);
  let Ok(corner) = placed.corner(centre, size);
  let Ok(size_2) = placed.size(size);
  let Ok(middle) = placed.point(centre);
  let Ok(at) = centred(
    Run {
      said: label,
      weight: Weight::Bold,
      width: size_2.width,
    },
    font,
    middle,
  );

  Ok([
    Shape::Panel(Panel {
      at: corner,
      size: size_2,
      round: Round(size_2.height.within_limits_divide(2)),
      fill,
      edge,
    }),
    Shape::Text(Text {
      at,
      width: size_2.width,
      said: label.to_owned(),
      weight: Weight::Bold,
      font: font.clone(),
      ink,
    }),
  ])
}

fn centred(run: Run<'_>, font: &Font, middle: Point<i32>) -> Result<Point<i32>, Never> {
  let Ok(ink) = measure_text(run, font);
  let Ok(half_wide) = fitted::<u32, i32>(ink.width.within_limits_divide(2));
  let Ok(half_tall) = fitted::<u32, i32>(ink.height.within_limits_divide(2));

  Ok(Point {
    x: middle.x.within_limits_subtract(half_wide),
    y: middle.y.within_limits_subtract(half_tall),
  })
}

fn edge(on: Cursor, wearing: &Wearing, placed: &Placed) -> Result<Edge, Never> {
  let (wide, color) = match on {
    Cursor::On => (CURSOR, wearing.text),
    Cursor::Off => (EDGE, wearing.edge),
  };
  let Ok(wide_2) = placed.length(wide);

  Ok(Edge::Of {
    wide: wide_2.max(1),
    color,
  })
}

fn message(greeting: &Greeting) -> Result<Option<&str>, Never> {
  Ok(match (&greeting.status, greeting.pattern.path.as_slice()) {
    (Status::Waiting, _) | (Status::Fell | Status::Failed(_), [_, ..]) => None,
    (Status::Fell, []) => Some("Desktop stopped. Sign in again."),
    (Status::Checking, _) => Some("Checking…"),
    (Status::Failed(why), []) => Some(why),
    (Status::Message(text), _) => Some(text),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
  use console_core_iteration::reject::*;

  use console_core_color::Oklch;
  use console_login_pattern::Pattern;
  use console_status_bar::lock_screen::{LockScreenBar, Menu};
  use console_status_bar::showing::BarAction;

  use crate::turn::{Rows, changed, drawn_at};

  fn flat_palette() -> Result<Wearing, Never> {
    let color = |lightness| Oklch {
      lightness,
      ..Oklch::BLACK
    };

    Ok(Wearing {
      panel: color(0.3),
      text: color(0.9),
      edge: color(0.5),
      soft: color(0.7),
      coral: color(0.6),
      ground: color(0.1),
      fill: color(0.4),
      night: color(0.05),
      pink: color(0.85),
    })
  }

  fn flat_bar_palette() -> Result<showing::Wearing, Never> {
    let color = |lightness| Oklch {
      lightness,
      ..Oklch::BLACK
    };

    Ok(showing::Wearing {
      ground: color(0.1),
      text: color(0.9),
      soft: color(0.7),
      pink: color(0.85),
      night: color(0.05),
      butter: color(0.8),
      coral: color(0.6),
      leaf: color(0.75),
      fill: color(0.4),
    })
  }

  fn standing(greeting: Greeting) -> Result<GreeterState, Never> {
    Ok(GreeterState {
      greeting,
      bar: LockScreenBar {
        clock: String::from("14:30"),
        ..LockScreenBar::default()
      },
      fingerprint: Fingerprint::Hidden,
      fingerprint_focus: FingerprintFocus::Initial,
    })
  }

  #[test]
  fn every_dot_and_login_are_on_the_screen() {
    let Ok(palette) = flat_palette();
    let canvas = Size {
      width: 2560,
      height: 1600,
    };
    let Ok(pattern) = Pattern::new();
    let Ok(shapes) = picture(
      &Greeting {
        pattern,
        status: Status::Waiting,
      },
      &palette,
      canvas,
    );
    let inside = |panel: &Panel| {
      let right = i64::from(panel.at.x).within_limits_add(i64::from(panel.size.width));
      let bottom = i64::from(panel.at.y).within_limits_add(i64::from(panel.size.height));
      [
        matches!((panel.at.x, panel.at.y), (0.., 0..)),
        right <= i64::from(canvas.width),
        bottom <= i64::from(canvas.height),
      ]
      .into_iter()
      .all(|fits| fits)
    };

    let Ok(drawn) = console_core_shapes::panels(&shapes);

    assert_eq!(drawn.len(), DOTS.len().within_limits_add(2));
    assert!(drawn.iter().all(inside));
  }

  fn middle_of(text: &Text) -> Result<i64, Never> {
    let Ok(ink) = measure_text(
      Run {
        said: &text.said,
        weight: text.weight,
        width: text.width,
      },
      &text.font,
    );

    Ok(i64::from(text.at.x).within_limits_add(i64::from(ink.width).div_euclid(2)))
  }

  #[test]
  fn fingerprint_actions_fit_on_one_line_below_sign_in() -> Result<(), &'static str> {
    let Ok(palette) = flat_palette();
    let Ok(pattern) = Pattern::new();
    let Ok(mut state) = standing(Greeting {
      pattern,
      status: Status::Waiting,
    });

    for (width, height) in [(800, 480), (1280, 800), (2560, 1600)] {
      let canvas = Size { width, height };

      for fingerprint in [
        Fingerprint::Available,
        Fingerprint::Scanning,
        Fingerprint::Retry,
      ] {
        state.fingerprint = fingerprint;
        let Ok(shapes) = under_the_bar(&state, &palette, canvas, LOGGING_IN);
        let Ok(panels) = console_core_shapes::panels(&shapes);
        let Ok(texts) = console_core_shapes::texts(&shapes);
        let (submit, scan, sign_in, label) = match (panels.as_slice(), texts.as_slice()) {
          ([.., submit, scan], [sign_in, label]) => (submit, scan, sign_in, label),
          _ => return Err("expected two labelled actions"),
        };

        assert_eq!(submit.at.x, scan.at.x);
        assert_eq!(submit.size.width, scan.size.width);
        assert!(scan.at.y > submit.at.y);
        assert!(submit.at.y.abs_diff(scan.at.y) > submit.size.height);

        for (text, panel) in [(sign_in, submit), (label, scan)] {
          let run = Run {
            said: &text.said,
            weight: text.weight,
            width: text.width,
          };
          let Ok(lines) = wrapped(run, &text.font);
          assert_eq!(lines.len(), 1, "wrapped {:?}", text.said);
          let Ok(size) = measure_text(run, &text.font);
          assert!(size.height < panel.size.height);
          assert!(size.width < panel.size.width);
        }
      }
    }

    Ok(())
  }

  #[test]
  fn drawing_again_hides_old_feedback_but_keeps_setup_instructions() {
    let Ok(pattern) = Pattern::new();
    let mut greeting = Greeting {
      pattern,
      status: Status::Failed("Incorrect pattern".to_owned()),
    };
    assert_eq!(message(&greeting), Ok(Some("Incorrect pattern")));
    greeting.pattern.path.push(0);
    assert_eq!(message(&greeting), Ok(None));
    greeting.status = Status::Fell;
    assert_eq!(message(&greeting), Ok(None));
    greeting.status = Status::Message("Draw it again".to_owned());
    assert_eq!(message(&greeting), Ok(Some("Draw it again")));
  }

  #[test]
  fn the_button_and_every_line_above_the_ring_are_centred() {
    let Ok(palette) = flat_palette();
    let canvas = Size {
      width: 1280,
      height: 800,
    };
    let Ok(pattern) = Pattern::new();
    let long = "That did not work: the pattern was drawn, the session was asked for, and nothing answered before the screen went dark again.";

    for (button, said) in [
      ("Login", "Checking..."),
      ("Next", "Draw a new pattern, then Next."),
      ("Save", long),
    ] {
      let greeting = Greeting {
        pattern: pattern.clone(),
        status: Status::Message(String::from(said)),
      };
      let Ok(shapes) = render(&greeting, &palette, canvas, button);
      let Ok(placed) = Placed::of(canvas);
      let Ok(centre) = placed.point(LOGIN);
      let Ok(ring) = placed.point(Point { x: 0, y: 0 });
      let Ok(texts) = console_core_shapes::texts(&shapes);
      let apart = |text: &Text, from: i64| {
        let Ok(middle) = middle_of(text);

        middle.within_limits_subtract(from).abs()
      };
      let lines: Vec<&Text> = texts.iter().skip(1).collect();

      assert!(
        texts
          .first()
          .is_some_and(|label| apart(label, i64::from(centre.x)) <= 2),
        "{button} is off the middle of its button"
      );
      assert!(!lines.is_empty(), "nothing says {said:?}");
      assert!(
        lines
          .iter()
          .all(|line| apart(line, i64::from(canvas.width).div_euclid(2)) <= 2),
        "a line of {said:?} is off the middle of the screen"
      );
      assert!(
        lines.iter().all(|line| (0..ring.y).contains(&line.at.y)),
        "a line of {said:?} is not above the ring"
      );
    }

    let greeting = Greeting {
      pattern: pattern.clone(),
      status: Status::Message(String::from(long)),
    };
    let Ok(shapes) = render(&greeting, &palette, canvas, "Save");
    let Ok(texts) = console_core_shapes::texts(&shapes);

    assert!(
      texts.len() > 2,
      "the long message did not wrap, so it proves nothing about wrapped lines"
    );
  }

  #[test]
  fn a_drawn_pattern_is_one_line_fewer_than_its_dots() {
    let Ok(palette) = flat_palette();
    let pattern = Pattern {
      at: Target::Login,
      path: vec![0, 2, 5],
      finger: None,
    };
    let Ok(shapes) = picture(
      &Greeting {
        pattern,
        status: Status::Waiting,
      },
      &palette,
      Size {
        width: 1280,
        height: 800,
      },
    );
    assert_eq!(
      shapes
        .iter()
        .reject(|shape| !matches!(shape, Shape::Line(_)))
        .count(),
      2
    );
  }

  #[test]
  fn a_finger_down_draws_the_line_on_from_the_last_dot_to_it() {
    let Ok(palette) = flat_palette();
    let finger = Point { x: 300, y: 200 };
    let pattern = Pattern {
      at: Target::Dot(5),
      path: vec![0, 2, 5],
      finger: Some(finger),
    };
    let canvas = Size {
      width: 1280,
      height: 800,
    };
    let Ok(shapes) = picture(
      &Greeting {
        pattern,
        status: Status::Waiting,
      },
      &palette,
      canvas,
    );
    let Ok(placed) = Placed::of(canvas);
    let Ok(under) = placed.point(finger);
    let lines: Vec<&Line> = shapes
      .iter()
      .flat_map(|shape| match shape {
        Shape::Line(line) => Some(line),
        Shape::Panel(_)
        | Shape::Text(_)
        | Shape::Picture(_)
        | Shape::Cropped(_)
        | Shape::Clip(_) => None,
      })
      .collect();

    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|line| line.color == palette.pink));
    assert_eq!(
      shapes
        .iter()
        .reject(|shape| !matches!(shape, Shape::Panel(panel) if panel.fill == palette.pink))
        .count(),
      4,
      "three visited dots and the primary action use the accent"
    );
    assert!(lines.last().is_some_and(|line| line.to == under));
  }

  #[test]
  fn a_point_on_the_screen_is_found_again_in_the_room() {
    let canvas = Size {
      width: 2560,
      height: 1600,
    };
    let Ok(placed) = Placed::of(canvas);

    for dot in DOTS {
      let Ok(on_screen) = placed.point(dot.centre);
      let Ok(back) = in_the_room(
        canvas,
        Point {
          x: f64::from(on_screen.x),
          y: f64::from(on_screen.y),
        },
      );

      assert!(
        back
          .x
          .abs_diff(dot.centre.x)
          .max(back.y.abs_diff(dot.centre.y))
          <= 1,
        "{} came back at {back:?}",
        dot.key
      );
    }
  }

  #[test]
  fn the_cursor_is_the_one_edge_in_the_text_color() {
    let Ok(palette) = flat_palette();
    let Ok(pattern) = Pattern::new();
    let Ok(shapes) = picture(
      &Greeting {
        pattern,
        status: Status::Waiting,
      },
      &palette,
      Size {
        width: 1280,
        height: 800,
      },
    );
    let Ok(drawn) = console_core_shapes::panels(&shapes);

    assert_eq!(
      drawn
        .iter()
        .reject(|panel| !match panel.edge {
          Edge::Of { color, .. } => color == palette.text,
          Edge::None => false,
        })
        .count(),
      1
    );
  }

  const PANEL: Size<u32> = Size {
    width: 1600,
    height: 2560,
  };

  fn dragging(nudged: i32) -> Result<Option<Greeting>, Never> {
    let Ok(first) = dot(0);
    let Ok(second) = dot(1);
    let Ok(pattern) = Pattern::new();

    Ok(first.zip(second).map(|(first_2, second_2)| {
      let middle = Point {
        x: first_2
          .centre
          .x
          .within_limits_add(second_2.centre.x)
          .within_limits_divide(2)
          .within_limits_add(nudged),
        y: first_2
          .centre
          .y
          .within_limits_add(second_2.centre.y)
          .within_limits_divide(2),
      };

      Greeting {
        pattern: Pattern {
          path: vec![0],
          finger: Some(middle),
          ..pattern
        },
        status: Status::Waiting,
      }
    }))
  }

  #[test]
  fn a_finger_moving_between_two_dots_changes_a_narrow_band_of_rows() -> Result<(), &'static str>
  {
    let Ok(wearing) = flat_palette();
    let Ok(bar) = flat_bar_palette();
    let worn = Worn {
      ring: &wearing,
      bar: &bar,
    };
    let Ok(canvas) = drawn_at(PANEL);
    let Ok(before) = dragging(0);
    let Ok(after) = dragging(6);
    let before_2 = before.ok_or("the pattern has fewer than two dots")?;
    let after_2 = after.ok_or("the pattern has fewer than two dots")?;
    let Ok(before_3) = standing(before_2);
    let Ok(after_3) = standing(after_2);
    let Ok(was) = painted(Vec::new(), &before_3, worn, canvas);
    let Ok(is) = painted(Vec::new(), &after_3, worn, canvas);
    let was_2 = was.map_err(|_cannot| "the first frame would not paint")?;
    let is_2 = is.map_err(|_cannot| "the second frame would not paint")?;
    let Ok(band) = changed(&was_2.pixels, &is_2.pixels, canvas);
    let Rows { from, to } = band.ok_or("moving the finger changed nothing on the screen")?;

    assert!(
      to.within_limits_subtract(from) <= canvas.height.within_limits_divide(8),
      "a move changed rows {from} to {to} of {}",
      canvas.height
    );

    Ok(())
  }

  #[test]
  fn the_ring_wears_no_cursor_while_the_pad_is_on_the_bar() -> Result<(), &'static str> {
    let Ok(palette) = flat_palette();
    let Ok(pattern) = Pattern::new();
    let Ok(state) = standing(Greeting {
      pattern,
      status: Status::Waiting,
    });
    let on_the_bar = GreeterState {
      bar: LockScreenBar {
        focus: Some(BarAction::Menu(Menu::Power)),
        ..state.bar.clone()
      },
      ..state.clone()
    };
    let cursors = |state_2: &GreeterState| {
      let Ok(shapes) = under_the_bar(
        state_2,
        &palette,
        Size {
          width: 1280,
          height: 800,
        },
        LOGGING_IN,
      );
      let Ok(drawn) = console_core_shapes::panels(&shapes);

      drawn
        .iter()
        .reject(|panel| !match panel.edge {
          Edge::Of { color, .. } => color == palette.text,
          Edge::None => false,
        })
        .count()
    };

    assert_eq!(cursors(&state), 1);
    assert_eq!(
      cursors(&on_the_bar),
      0,
      "the ring kept a cursor with the pad on the bar"
    );

    Ok(())
  }

  #[test]
  fn the_bar_is_drawn_the_desktop_s_width_in_points_and_a_finger_on_it_lands_on_what_is_under_it()
  -> Result<(), &'static str> {
    let Ok(wearing) = flat_palette();
    let Ok(bar) = flat_bar_palette();
    let Ok(canvas) = drawn_at(PANEL);
    let Ok(pattern) = Pattern::new();
    let Ok(state) = standing(Greeting {
      pattern,
      status: Status::Waiting,
    });
    let opened = GreeterState {
      bar: LockScreenBar {
        menu: Some(Menu::Power),
        ..state.bar.clone()
      },
      ..state
    };
    let Ok(room) = bar_room(canvas);
    let Ok(rendering) = painted(
      Vec::new(),
      &opened,
      Worn {
        ring: &wearing,
        bar: &bar,
      },
      canvas,
    );
    let painted = rendering.map_err(|_cannot| "the frame would not paint")?;
    let Ok(scale) = scale(canvas);

    assert_eq!(room.width, DRAWN_AT.0);
    assert_eq!(
      room.height, 640,
      "a 2560 by 1600 panel is not 1024 by 640 points"
    );
    assert!(
      !painted.bar.touching.is_empty(),
      "nothing on the bar can be pressed"
    );

    for region in &painted.bar.touching {
      let middle = Point {
        x: (f64::from(region.panel.at.x) + f64::from(region.panel.size.width) / 2.0) * scale,
        y: (f64::from(region.panel.at.y) + f64::from(region.panel.size.height) / 2.0) * scale,
      };
      let Ok(bar_point) = on_the_bar(canvas, middle);
      let Ok(landed) = painted.bar.on(bar_point);

      assert_eq!(
        landed,
        Some(region.action),
        "a finger on {:?} landed on something else",
        region.action
      );
    }

    Ok(())
  }
}
