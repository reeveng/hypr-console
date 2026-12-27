//! A line that says how far along a long thing is, for whoever is watching it.
//!
//! Two things on this device take minutes and say almost nothing while they do
//! it: an apply, and a run of the checks against the handheld. Both of them
//! used to leave the person waiting with a cursor and a guess, and the guess
//! was always the same one -- that it had hung, or that it had broken something
//! and was too far in to say so.
//!
//! # Drawn the way pacman draws
//!
//! Not because of how it looks. Pacman is the long thing everyone on an Arch
//! machine has already watched a hundred times without once wondering whether
//! it was still alive, and what earns that is not the hashes: it is that pacman
//! never says anything it does not know. Its counters come out of a transaction
//! that was decided before the first byte moved, so `(2/14)` is a fact rather
//! than an estimate. It names the thing it is on, by name, so a slow one can be
//! told from a stuck one. It ends every line it finishes, so what has already
//! happened stays on the screen and can be read back. And it never fills the
//! bar and then sits there, because the bar reaching the end is the only thing
//! it uses to say the end has come.
//!
//! Those are the four rules here, and the shape follows from them. It is
//! pacman's own, off its own format strings -- `(%*zu/%*zu) %ls%-*s`, then
//! `[%s]`, then ` %3d%%`: the counters padded to the width of their total so
//! the line does not jitter as they climb, the name on the left, the bar on the
//! right, redrawn over itself with a carriage return while it fills, and ended
//! with a newline when it is full so it becomes history.
//!
//! Fixed widths, where pacman measures the terminal. Pacman has to: a package
//! name and a version can be most of a line and it cannot know in advance. What
//! is drawn here is named by the callers, the longest of those names is known
//! where they are written, and a column wide enough for all of them is
//! arithmetic instead of an ioctl. Eighty columns is the whole budget and
//! `every_line_fits_a_terminal_eighty_wide` is what holds it.
//!
//! # Two streams, and only one of them is ever asked
//!
//! The bar is drawn on stderr and everything said on the way is printed on
//! stdout, which is where each already was, so either can be a pipe while the
//! other is a screen. What follows from that is one rule, and it was written
//! the other way round at first: **whether to erase is a question about the
//! stream the bar is on, not about the stream the message is on.** `say` asked
//! stdout, and wrote the erase there -- so a run with stdout in a log and
//! stderr on the screen put an escape sequence in the log and left the bar
//! standing, and the next thing printed landed on the end of it. What a person
//! saw was a message welded to the right-hand side of a full bar.
//!
//! So an erase is stderr's, always, and gated on stderr alone; a line said is
//! stdout's, always, and plain. Nothing writes an escape to a stream it has not
//! asked about, which is what that rule was for, and a stream that is not a
//! screen still gets a plain line per finished item and no redrawing at all.

use console_core_arithmetic::{Percent, WithinLimitsAdd, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_u16};

use std::io::IsTerminal;
use std::io::Write;

pub const CELLS: u32 = 22;

pub const AROUND: u32 = 9;

pub const WHOLE: u16 = 100;

pub const ROOM: u32 = 80;

const ERASE: &str = "\u{1b}[K";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Watched {
  Screen,
  Not,
}

impl From<bool> for Watched {
  fn from(terminal: bool) -> Self {
    match terminal {
      true => Self::Screen,
      false => Self::Not,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
  Stays,
  Again,
}

pub fn detect_terminal() -> Result<Watched, Never> {
  Ok(Watched::from(std::io::stderr().is_terminal()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Escaping {
  Yes,
  No,
}

pub fn plain(line: &str) -> Result<String, Never> {
  let mut said = String::new();
  let mut escaping = Escaping::No;

  for one in line.chars() {
    match (escaping, one) {
      (Escaping::No, '\u{1b}') => escaping = Escaping::Yes,
      (Escaping::No, one_2) => said.push(one_2),
      (Escaping::Yes, 'a'..='z' | 'A'..='Z') => escaping = Escaping::No,
      (Escaping::Yes, _inside_escape) => {}
    }
  }

  Ok(said)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
  pub done: u32,
  pub many: u32,
}

pub fn fraction(far: Progress) -> Result<f64, Never> {
  Ok(match far.many {
    0 => 0.0,
    many => f64::from(far.done) / f64::from(many),
  })
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "part is a dimensionless fraction of the whole; percent converts it to the integer scale used by the bar"
  )
)]
pub fn percent(part: f64) -> Result<u16, Never> {
  let Ok(points) = toward_zero_u16(part * f64::from(WHOLE));
  let Ok(level) = Percent::clamped(points);
  let Ok(value) = level.get();
  Ok(u16::from(value))
}

pub fn format_count(far: Progress) -> Result<String, Never> {
  let Progress { done, many } = far;

  Ok(format!(
    "({done:>wide$}/{many})",
    wide = many.to_string().len()
  ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now<'a>(pub &'a str);

pub fn caption(doing: &str, now: Now<'_>) -> Result<String, Never> {
  Ok(match now.0 {
    "" => doing.to_string(),
    detail => format!("{doing} {detail}"),
  })
}

pub fn room(many: u32) -> Result<u32, Never> {
  let Ok(widest) = format_count(Progress { done: many, many });
  let Ok(widest_2) = fitted::<_, u32>(widest.chars().count());

  Ok(
    ROOM
      .within_limits_subtract(widest_2)
      .within_limits_subtract(CELLS)
      .within_limits_subtract(AROUND),
  )
}

pub fn truncate(said: &str, room: u32) -> Result<String, Never> {
  let Ok(long) = fitted::<_, u32>(said.chars().count());
  let over = long.within_limits_subtract(room);

  Ok(match over {
    0 => said.to_string(),
    over_2 => {
      let Ok(past) = index(over_2.within_limits_add(1));
      let tail: String = said.chars().skip(past).collect();

      format!("…{tail}")
    }
  })
}

pub fn line(far: Progress, said: &str, into: u16) -> Result<String, Never> {
  let Ok(level) = Percent::clamped(into);
  progress_line(far, said, level)
}

fn progress_line(far: Progress, said: &str, level: Percent) -> Result<String, Never> {
  let Ok(counted) = format_count(far);
  let Ok(caption_width) = room(far.many);
  let Ok(caption) = truncate(said, caption_width);
  let Ok(full) = level.scale_floor(u64::from(CELLS));
  let empty = u64::from(CELLS).within_limits_subtract(full);
  let Ok(padding) = index(caption_width);
  let Ok(filled_cells) = index(full);
  let Ok(empty_cells) = index(empty);

  Ok(format!(
    "{counted} {caption:<padding$} [{}{}] {:>3}%",
    "#".repeat(filled_cells),
    "-".repeat(empty_cells),
    level
  ))
}

fn write_output(out: &mut impl Write, line: std::fmt::Arguments<'_>) -> Result<(), Never> {
  let written = out.write_fmt(line);
  #[cfg_attr(
    dylint_lib = "explicit060_no_reasonless_discard",
    expect(
      explicit060_no_reasonless_discard,
      reason = "the progress display is advisory; a closed output stream must not abort a running system apply or device test"
    )
  )]
  let _ = match written {
    Ok(()) => out.flush(),
    Err(fault) => Err(fault),
  };

  Ok(())
}

#[derive(Debug)]
pub struct Bar {
  watched: Watched,
  at: u32,
  many: u32,
  into: Percent,
  doing: String,
  now: String,
}

impl Bar {
  pub fn of(many: u32) -> Result<Self, Never> {
    let Ok(watched) = detect_terminal();

    Ok(Bar {
      watched,
      at: 0,
      many,
      into: Percent::ZERO,
      doing: String::new(),
      now: String::new(),
    })
  }

  pub fn without_terminal(many: u32) -> Result<Self, Never> {
    Ok(Bar {
      watched: Watched::Not,
      at: 0,
      many,
      into: Percent::ZERO,
      doing: String::new(),
      now: String::new(),
    })
  }

  pub fn many(&mut self, many: u32) -> Result<(), Never> {
    self.many = many;

    Ok(())
  }

  pub fn on(&mut self, doing: &str) -> Result<(), Never> {
    self.at = self.at.within_limits_add(1);
    self.into = Percent::ZERO;
    self.doing = doing.to_string();
    self.now = String::new();

    self.redraw()
  }

  pub fn onto(&mut self, doing: &str, into: u16) -> Result<(), Never> {
    self.at = self.at.within_limits_add(1);
    let Ok(level) = Percent::clamped(into);
    self.into = level;
    self.doing = doing.to_string();
    self.now = String::new();

    self.redraw()
  }

  pub fn set_progress(&mut self, into: u16, now: &str) -> Result<(), Never> {
    let Ok(level) = Percent::clamped(into);
    self.into = self.into.max(level);
    self.now = now.to_string();

    self.redraw()
  }

  pub fn full(&mut self) -> Result<(), Never> {
    self.into = Percent::FULL;
    self.now = String::new();

    self.draw(Ending::Stays)
  }

  pub fn stays(&mut self, doing: &str) -> Result<(), Never> {
    self.doing = doing.to_string();
    self.into = Percent::FULL;
    self.now = String::new();

    self.draw(Ending::Stays)
  }

  pub fn say(&self, line: &str) -> Result<(), Never> {
    let Ok(()) = self.wiped();

    let Ok(()) = write_output(&mut std::io::stdout().lock(), format_args!("{line}\n"));

    self.redraw()
  }

  pub fn wiped(&self) -> Result<(), Never> {
    match self.watched {
      Watched::Screen => write_output(&mut std::io::stderr().lock(), format_args!("\r{ERASE}")),
      Watched::Not => Ok(()),
    }
  }

  pub fn line(&self) -> Result<String, Never> {
    let Ok(said) = caption(&self.doing, Now(&self.now));

    progress_line(
      Progress {
        done: self.at,
        many: self.many,
      },
      &said,
      self.into,
    )
  }

  fn redraw(&self) -> Result<(), Never> {
    match self.watched {
      Watched::Screen => self.draw(Ending::Again),
      Watched::Not => Ok(()),
    }
  }

  fn draw(&self, ending: Ending) -> Result<(), Never> {
    let Ok(drawn) = self.line();
    let mut out = std::io::stderr().lock();

    match (self.watched, ending) {
      (Watched::Screen, Ending::Stays) => {
        write_output(&mut out, format_args!("\r{ERASE}{drawn}\n"))
      }
      (Watched::Screen, Ending::Again) => {
        write_output(&mut out, format_args!("\r{ERASE}{drawn}"))
      }
      (Watched::Not, Ending::Stays) => {
        let Ok(said) = caption(&self.doing, Now(&self.now));
        let Ok(counted) = format_count(Progress {
          done: self.at,
          many: self.many,
        });

        write_output(&mut out, format_args!("  {counted} {said}\n"))
      }
      (Watched::Not, Ending::Again) => Ok(()),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::error::Error;
  use std::num::TryFromIntError;

  fn columns(said: &str) -> Result<u32, TryFromIntError> {
    u32::try_from(said.chars().count())
  }

  #[test]
  fn the_counter_is_padded_to_the_width_of_its_total_so_it_does_not_jitter() {
    assert_eq!(
      format_count(Progress { done: 1, many: 14 }),
      Ok("( 1/14)".to_string())
    );
    assert_eq!(
      format_count(Progress { done: 14, many: 14 }),
      Ok("(14/14)".to_string())
    );
    assert_eq!(
      format_count(Progress { done: 3, many: 9 }),
      Ok("(3/9)".to_string())
    );
    assert_eq!(
      format_count(Progress { done: 7, many: 120 }),
      Ok("(  7/120)".to_string())
    );
  }

  #[test]
  fn a_line_is_the_counter_the_name_the_bar_and_the_number() {
    let Ok(said) = line(
      Progress { done: 2, many: 14 },
      "installing console-fonts",
      50,
    );

    assert!(
      said.starts_with("( 2/14) installing console-fonts"),
      "{said}"
    );
    assert!(said.contains(&"#".repeat(11)), "{said}");
    assert!(
      said.contains(" ["),
      "the bar is not set off from the name: {said}"
    );
    assert!(said.ends_with("]  50%"), "{said}");
  }

  #[test]
  fn every_line_fits_a_terminal_eighty_wide() -> Result<(), Box<dyn Error>> {
    for (at, many, into) in [
      (1_u32, 9_u32, 0_u16),
      (14, 14, 100),
      (120, 120, 7),
      (7, 1000, 50),
    ] {
      let Ok(said) = caption(
        "keeping the release",
        Now("home/@user@/.config/console/palette.css"),
      );
      let Ok(drawn) = line(Progress { done: at, many }, &said, into);
      let wide = columns(&drawn)?;

      assert_eq!(wide, ROOM, "{wide} columns rather than {ROOM}: {drawn}");
    }

    Ok(())
  }

  #[test]
  fn a_short_name_is_padded_so_the_bar_stands_in_the_same_column_all_run() {
    let Ok(one) = line(Progress { done: 1, many: 14 }, "sweeping", 0);
    let Ok(other) = line(
      Progress { done: 2, many: 14 },
      "installing console-fonts",
      50,
    );

    assert_eq!(one.find('['), other.find('['), "{one}\n{other}");
  }

  #[test]
  fn a_name_too_long_for_the_column_keeps_its_tail() -> Result<(), Box<dyn Error>> {
    let Ok(room) = room(14);
    let Ok(said) = truncate(
      "writing files home/@user@/.config/console/a/long/way/palette.css",
      room,
    );

    assert!(said.starts_with('…'), "{said}");
    assert!(said.ends_with("palette.css"), "{said}");
    let wide = columns(&said)?;

    assert!(wide <= room, "{said}");

    Ok(())
  }

  #[test]
  fn a_thing_with_nothing_to_say_about_itself_is_named_by_its_own_name() {
    assert_eq!(caption("sweeping", Now("")), Ok("sweeping".to_string()));
  }

  #[test]
  fn a_bar_never_runs_backwards_inside_one_item() {
    let Ok(mut bar) = Bar::without_terminal(3);
    let Ok(()) = bar.on("building");
    let Ok(()) = bar.set_progress(40, "console-panel");
    let Ok(()) = bar.set_progress(10, "console-panel");
    let Ok(drawn) = bar.line();

    assert!(drawn.contains(" 40%"), "{drawn}");
  }

  #[test]
  fn the_next_item_starts_the_bar_empty_again() {
    let Ok(mut bar) = Bar::without_terminal(3);
    let Ok(()) = bar.on("building");
    let Ok(()) = bar.set_progress(90, "console-panel");
    let Ok(()) = bar.on("writing files");
    let Ok(drawn) = bar.line();

    assert!(drawn.starts_with("(2/3) writing files"), "{drawn}");
    assert!(drawn.ends_with("]   0%"), "{drawn}");
  }

  #[test]
  fn an_item_that_carries_the_fill_over_never_draws_an_empty_frame_first() {
    let Ok(mut bar) = Bar::without_terminal(3);
    let Ok(()) = bar.on("one");
    let Ok(()) = bar.set_progress(60, "");
    let Ok(()) = bar.onto("two", 60);
    let Ok(drawn) = bar.line();

    assert!(drawn.starts_with("(2/3) two"), "{drawn}");
    assert!(drawn.ends_with("]  60%"), "{drawn}");
  }

  #[test]
  fn an_item_that_is_finished_is_full() -> Result<(), Box<dyn Error>> {
    let Ok(mut bar) = Bar::without_terminal(3);
    let Ok(()) = bar.on("building");
    let Ok(()) = bar.set_progress(40, "console-panel");
    let Ok(()) = bar.full();
    let Ok(drawn) = bar.line();

    assert!(drawn.ends_with("] 100%"), "{drawn}");
    let filled = columns(&drawn.replace(|one| one != '#', ""))?;

    assert_eq!(filled, CELLS, "{drawn}");

    Ok(())
  }

  #[test]
  fn a_number_past_the_end_fills_the_bar_and_no_further() -> Result<(), Box<dyn Error>> {
    let Ok(said) = line(Progress { done: 1, many: 1 }, "done", 400);

    assert!(said.ends_with("] 100%"), "{said}");
    let filled = columns(&said.replace(|one| one != '#', ""))?;

    assert_eq!(filled, CELLS);

    Ok(())
  }

  #[test]
  fn the_color_a_program_writes_is_not_part_of_what_it_said() {
    assert_eq!(
      plain("\u{1b}[0m\u{1b}[1m\u{1b}[32m   Compiling\u{1b}[0m console-panel v0.1.0"),
      Ok("   Compiling console-panel v0.1.0".to_string())
    );
    assert_eq!(
      plain("\u{1b}[1;34m::\u{1b}[0m plain"),
      Ok(":: plain".to_string())
    );
    assert_eq!(
      plain("nothing to strip"),
      Ok("nothing to strip".to_string())
    );
    assert_eq!(plain("\u{1b}[K"), Ok(String::new()));
  }

  #[test]
  fn nothing_is_divided_by_a_total_of_nothing() {
    assert_eq!(fraction(Progress { done: 0, many: 0 }), Ok(0.0));
    assert_eq!(fraction(Progress { done: 1, many: 4 }), Ok(0.25));
    assert_eq!(fraction(Progress { done: 4, many: 4 }), Ok(1.0));
  }

  #[test]
  fn a_part_of_a_whole_is_a_number_between_none_of_it_and_all_of_it() {
    assert_eq!(percent(0.0), Ok(0));
    assert_eq!(percent(0.5), Ok(50));
    assert_eq!(percent(1.0), Ok(WHOLE));
    assert_eq!(percent(-3.0), Ok(0));
    assert_eq!(percent(9.0), Ok(WHOLE));
    assert_eq!(percent(0.999), Ok(99));
    assert_eq!(percent(f64::NAN), Ok(0));
    assert_eq!(percent(f64::INFINITY), Ok(WHOLE));
  }
}
