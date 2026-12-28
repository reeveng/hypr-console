//! Linux live usage from the aggregate processor line, available memory, and
//! the busiest graphics device whose driver reports a utilization percentage.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use std::path::Path;

use console_core_atomic_writes::{LocalFiles, Reader, filesystem, read_bounded_text};
use console_core_computer_concepts::ByteCount;
use console_core_never::Never;
use console_operating_system_resource_usage::{Memory, Percent, Portion, ResourceUsage, Usage};

#[derive(Default)]
pub struct LinuxUsage {
  previous: Option<ProcessorTime>,
}

impl ResourceUsage for LinuxUsage {
  fn usage(&mut self) -> Result<Usage, Never> {
    let Ok(current) = processor();
    let previous = std::mem::replace(&mut self.previous, current);
    let Ok(processor) = match (previous, current) {
      (Some(before), Some(now)) => now.since(before),
      (None, _) | (_, None) => Ok(None),
    };
    let Ok((memory, swap)) = memory();
    let Ok(graphics) = graphics();

    Ok(Usage {
      processor,
      memory,
      graphics,
      swap,
    })
  }
}

#[derive(Clone, Copy)]
struct ProcessorTime {
  busy: u64,
  idle: u64,
}

impl ProcessorTime {
  fn parse(line: &str) -> Result<Option<Self>, Never> {
    let mut fields = line.split_whitespace();

    Ok(match fields.next() {
      Some("cpu") => {
        let mut ticks = fields.map(str::parse::<u64>);

        match [
          ticks.next(),
          ticks.next(),
          ticks.next(),
          ticks.next(),
          ticks.next(),
          ticks.next(),
          ticks.next(),
          ticks.next(),
        ] {
          [
            Some(Ok(user)),
            Some(Ok(nice)),
            Some(Ok(system)),
            Some(Ok(idle)),
            Some(Ok(wait)),
            Some(Ok(irq)),
            Some(Ok(soft_irq)),
            Some(Ok(steal)),
          ] => Some(Self {
            busy: user
              .within_limits_add(nice)
              .within_limits_add(system)
              .within_limits_add(irq)
              .within_limits_add(soft_irq)
              .within_limits_add(steal),
            idle: idle.within_limits_add(wait),
          }),
          [_, _, _, _, _, _, _, _] => None,
        }
      }
      Some(_) | None => None,
    })
  }

  fn since(self, before: Self) -> Result<Option<Percent>, Never> {
    match (
      self.busy.checked_sub(before.busy),
      self.idle.checked_sub(before.idle),
    ) {
      (Some(busy), Some(idle)) => Percent::ratio(Portion {
        used: busy,
        total: busy.within_limits_add(idle),
      }),
      (None, _) | (_, None) => Ok(None),
    }
  }
}

fn processor() -> Result<Option<ProcessorTime>, Never> {
  let bytes = match LocalFiles.bytes_up_to(Path::new("/proc/stat"), 1024) {
    Ok(bytes) => bytes,
    Err(_unavailable) => return Ok(None),
  };
  let first = bytes
    .split_inclusive(|byte| *byte == b'\n')
    .next()
    .and_then(|line| line.strip_suffix(b"\n"));

  match first.map(std::str::from_utf8) {
    Some(Ok(line)) => ProcessorTime::parse(line),
    Some(Err(_invalid_text)) => Ok(None),
    None => Ok(None),
  }
}

fn memory() -> Result<(Option<Memory>, Option<Memory>), Never> {
  match LocalFiles::run(read_bounded_text(Path::new("/proc/meminfo"), 16_384)) {
    Ok(text) => memory_usage(&text),
    Err(_unavailable) => Ok((None, None)),
  }
}

fn memory_usage(text: &str) -> Result<(Option<Memory>, Option<Memory>), Never> {
  let mut total = None;
  let mut available = None;
  let mut swap_total = None;
  let mut swap_free = None;

  for line in text.lines() {
    let mut fields = line.split_whitespace();
    let target = match fields.next() {
      Some("MemTotal:") => &mut total,
      Some("MemAvailable:") => &mut available,
      Some("SwapTotal:") => &mut swap_total,
      Some("SwapFree:") => &mut swap_free,
      Some(_) | None => continue,
    };

    let Ok(()) = memory_usage_for_line(&mut fields, target);
  }

  let Ok(memory) = used_memory(total.zip(available));
  let Ok(swap) = used_memory(swap_total.zip(swap_free));

  Ok((memory, swap))
}

fn memory_usage_for_line(
  fields: &mut std::str::SplitWhitespace<'_>,
  target: &mut Option<u64>,
) -> Result<(), Never> {
  *target = match (fields.next(), fields.next()) {
    (Some(amount), Some("kB")) => match amount.parse::<u64>() {
      Ok(kibibytes) => kibibytes.checked_mul(1024),
      Err(_invalid_amount) => None,
    },
    (Some(_), Some(_) | None) | (None, _) => None,
  };
  Ok(())
}

fn used_memory(amounts: Option<(u64, u64)>) -> Result<Option<Memory>, Never> {
  Ok(match amounts {
    Some((total @ 1.., free)) => Some(Memory {
      used: ByteCount(total.within_limits_subtract(free)),
      total: ByteCount(total),
    }),
    Some((0, _)) | None => None,
  })
}

fn graphics() -> Result<Option<Percent>, Never> {
  let cards = match LocalFiles::run(filesystem::read_directory("/sys/class/drm")) {
    Ok(cards) => cards,
    Err(_unavailable) => return Ok(None),
  };

  let busiest = cards
    .flatten()
    .flat_map(|card| {
      let name = card.file_name();
      let text = name.to_str()?;
      let number = text.strip_prefix("card")?;

      match number.parse::<u32>() {
        Ok(_card_index) => {}
        Err(_not_a_card) => return None,
      }

      let Ok(percent) = graphics_busy(&card.path().join("device"));

      percent
    })
    .max();

  Ok(busiest)
}

fn graphics_busy(link: &Path) -> Result<Option<Percent>, Never> {
  let Ok(device) = super::kernel_device(link);
  let path = match device {
    Some(resolved) => resolved,
    None => return Ok(None),
  };
  let word = match LocalFiles::run(read_bounded_text(&path.join("gpu_busy_percent"), 32)) {
    Ok(word) => word,
    Err(_unavailable) => return Ok(None),
  };

  graphics_busy_with_word(&word)
}

fn graphics_busy_with_word(word: &str) -> Result<Option<Percent>, Never> {
  match word.trim().parse::<u8>() {
    Ok(percent) => Percent::of(percent),
    Err(_invalid_percentage) => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn processor_uses_interval_ticks_and_excludes_guest_ticks_already_counted_in_user()
  -> Result<(), Box<dyn std::error::Error>> {
    let Ok(first) = ProcessorTime::parse("cpu  10 5 5 80 10 0 0 0 4 2");
    let Ok(second) = ProcessorTime::parse("cpu  35 5 5 100 15 0 0 0 29 2");
    let before = first.ok_or("expected initial processor times")?;
    let after = second.ok_or("expected later processor times")?;
    let Ok(half) = Percent::of(50);

    assert_eq!(after.since(before), Ok(half));
    assert_eq!(before.since(after), Ok(None));
    assert_eq!(after.since(after), Ok(None));

    Ok(())
  }

  #[test]
  fn memory_uses_available_bytes_and_reports_swap_independently() {
    let Ok((memory, swap)) = memory_usage(
      "MemTotal: 1000 kB\nMemFree: 100 kB\nMemAvailable: 600 kB\nSwapTotal: 200 kB\nSwapFree: 150 kB",
    );
    assert_eq!(
      memory,
      Some(Memory {
        used: ByteCount(409_600),
        total: ByteCount(1_024_000)
      })
    );
    assert_eq!(
      swap,
      Some(Memory {
        used: ByteCount(51_200),
        total: ByteCount(204_800)
      })
    );
    assert_eq!(
      memory_usage("SwapTotal: 0 kB\nSwapFree: 0 kB"),
      Ok((None, None))
    );
  }
}
