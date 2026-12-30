//! Exercise renderer isolation and frame delivery in a hosted process.

use alloc::{string::String, vec::Vec};
use core::fmt;

use console_core_geometry::Size;
use console_core_never::Never;
use console_core_state_machine::EffectCollector;
use console_kernel::handles::{ByteCount, HandleError};

mod browser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
  Success,
  Failure(HandleError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
  pub log: Vec<String>,
  pub exit: Exit,
}

const BROWSER_SHARE: ByteCount = ByteCount(1_048_576);

pub const HOSTED_MEMORY: ByteCount = ByteCount(268_435_456);

#[derive(Default)]
struct Transcript {
  lines: Vec<String>,
}

impl EffectCollector<fmt::Arguments<'_>> for Transcript {
  fn offer(&mut self, line: fmt::Arguments<'_>) -> Result<(), Never> {
    self.lines.push(alloc::fmt::format(line));
    Ok(())
  }
}

pub fn run(memory: ByteCount) -> Result<Run, Never> {
  let mut transcript = Transcript::default();
  let Ok(exit) = run_collecting(memory, &mut transcript, &mut |_, _| {});
  Ok(Run {
    log: transcript.lines,
    exit,
  })
}

pub fn run_logging(
  memory: ByteCount,
  log: impl FnMut(fmt::Arguments<'_>),
) -> Result<Exit, Never> {
  run_with_frame(memory, log, |_, _| {})
}

pub fn run_with_frame(
  memory: ByteCount,
  mut log: impl FnMut(fmt::Arguments<'_>),
  mut present: impl FnMut(Size<u32>, &[[u8; 4]]),
) -> Result<Exit, Never> {
  run_collecting(memory, &mut log, &mut present)
}

fn run_collecting(
  memory: ByteCount,
  log: &mut impl for<'a> EffectCollector<fmt::Arguments<'a>>,
  present: &mut impl FnMut(Size<u32>, &[[u8; 4]]),
) -> Result<Exit, Never> {
  Ok(match browser::run(memory, log, present) {
    Ok(()) => Exit::Success,
    Err(error) => Exit::Failure(error),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  #[test]
  fn an_unfunded_boot_emits_no_progress() -> Result<(), Never> {
    let Ok(result) = run(ByteCount(0));
    assert_eq!(result.exit, Exit::Failure(HandleError::OverBudget));
    assert!(result.log.is_empty());
    Ok(())
  }

  #[test]
  fn every_step_holds_and_says_so_in_order() -> Result<(), Never> {
    let Ok(run) = run(HOSTED_MEMORY);

    assert_eq!(run.exit, Exit::Success);
    assert_eq!(
      run.log,
      [
        "the browser opened a site in a job with 983040 bytes",
        "a 640 by 360 plain-text page reached the browser as read-only memory",
        "the site's job refused to make memory executable even with the resource",
        "the renderer read nothing, and the browser was stopped after 64 messages: the channel holds no more",
        "the browser asked for as much memory as its whole job was given, and was refused",
        "the root took back the executable resource from the renderer",
        "the replacement renderer reopened the page in the same tab",
        "closing the last tab ended the renderer and returned the site's share",
      ]
    );

    Ok(())
  }

  #[test]
  fn the_walkthrough_displays_the_decoded_text() -> Result<(), Never> {
    let frames = core::cell::Cell::new(0_u32);
    let lines = core::cell::Cell::new(0_u32);
    let Ok(exit) = run_with_frame(
      HOSTED_MEMORY,
      |_| lines.set(lines.get().within_limits_add(1)),
      |size, pixels| {
        frames.set(frames.get().within_limits_add(1));
        assert_eq!(
          size,
          Size {
            width: 640,
            height: 360
          }
        );
        let paper = [255; 4];
        let ink = [0, 0, 0, 255];
        assert_eq!(pixels.first(), Some(&paper));

        let Ok(start) = console_core_number_conversion::index(10_256_u16);
        let scanline = [
          paper, paper, paper, paper, ink, ink, ink, ink, ink, ink, ink, ink,
        ];
        assert_eq!(
          pixels.get(start..start.within_limits_add(scanline.len())),
          Some(scanline.as_slice())
        );
        let blank = pixels.get(20_480..30_720);
        assert!(blank.is_some_and(|rows| rows.iter().all(|pixel| *pixel == paper)));
        assert_eq!(pixels.last(), Some(&paper));
      },
    );

    assert_eq!(exit, Exit::Success);
    assert_eq!(frames.get(), 2);
    assert_eq!(lines.get(), 8);

    Ok(())
  }
}
