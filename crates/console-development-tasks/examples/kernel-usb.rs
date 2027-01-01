//! Boots Console with an xHCI keyboard and types through the guest's USB path.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_core_computer_concepts::Equality;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_iteration::reject::*;
use console_core_iteration::{Step, iterate};
use console_core_number_conversion::index;
use console_operating_system_processes::pipe::LocalPipes;
use console_operating_system_processes::pipe::{TimedPipe, TimedReadPipe};
use console_core_time::Duration;
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system_waiting::clock::{Clock, LiveClock};
use console_operating_system_waiting::{Schedule, until_some_handed_result};
use serde_json::{Value, json, value::RawValue};
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use console_operating_system_waiting::clock::Instant;

#[path = "kernel-usb/distribution/mod.rs"]
mod distribution;
#[path = "kernel-usb/graphical.rs"]
mod graphical;
#[path = "kernel-usb/resolver.rs"]
mod resolver;
#[path = "kernel-usb/workspace.rs"]
mod workspace;

type Failure = Box<dyn std::error::Error>;

const POLL: Duration = Duration::from_millis(20);
const MONITOR_TIMEOUT: Duration = Duration::from_secs(120);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(25);
const SCREENSHOT: &str = "screen.ppm";
const MAX_QMP_LINE_BYTES: u32 = 65_536;

#[derive(Clone, Copy)]
enum Dma {
  Direct,
  AmdVi,
}

#[derive(Clone, Copy)]
enum Check {
  Panels,
  Appearance,
  Accounts(workspace::Accounts),
  Checkpoint(workspace::Checkpoint),
  Awake(workspace::Interval, workspace::Exercise),
  Replacement(workspace::Stage),
  Keyboard(Dma),
  Browser,
  Calculator {
    boot: CalculatorBoot,
    generation: GenerationCheck,
  },
  Launcher,
}

#[derive(Clone, Copy)]
enum CalculatorBoot {
  Save,
  Reopen,
}

#[derive(Clone, Copy)]
enum GenerationCheck {
  Firmware,
  Effect,
  ConsoleOs,
}

enum QmpMessage {
  Greeting,
  Success(Box<RawValue>),
  Error(Box<RawValue>),
  EventOrUnknown,
}

impl QmpMessage {
  fn require_greeting(self) -> Result<(), Failure> {
    match self {
      Self::Greeting => Ok(()),
      Self::Success(_) | Self::Error(_) | Self::EventOrUnknown => {
        Err(Failure::from("QEMU sent no QMP greeting"))
      }
    }
  }

  fn parse(line: &[u8]) -> Result<Self, Failure> {
    let mut members: BTreeMap<String, Box<RawValue>> = serde_json::from_slice(line)?;

    match members.remove("error") {
      Some(error) => Ok(Self::Error(error)),
      None => {
        let Ok(message) = Self::response(members);
        Ok(message)
      }
    }
  }

  fn response(
    mut members: BTreeMap<String, Box<RawValue>>,
  ) -> Result<Self, console_core_never::Never> {
    Ok(
      match (members.remove("return"), members.contains_key("QMP")) {
        (Some(value), _) => Self::Success(value),
        (None, true) => Self::Greeting,
        (None, false) => Self::EventOrUnknown,
      },
    )
  }
}

struct Monitor {
  commands: TimedPipe,
  output: TimedReadPipe,
  received: Vec<u8>,
  session_deadline: Option<Instant>,
}

impl Monitor {
  fn connect(guest: &mut BoundToParent) -> Result<Self, Failure> {
    Self::connect_until(guest, None)
  }

  fn deadline(&self) -> Result<Instant, Failure> {
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
    let request = now
      .checked_add(MONITOR_TIMEOUT)
      .ok_or("QMP deadline overflowed")?;
    Ok(match self.session_deadline {
      Some(end) => request.min(end),
      None => request,
    })
  }

  fn connect_until(
    guest: &mut BoundToParent,
    session_deadline: Option<Instant>,
  ) -> Result<Self, Failure> {
    let mut monitor = Self::pipes(guest, session_deadline)?;
    let deadline = monitor.deadline()?;
    let greeting = monitor.read_message(deadline)?;
    greeting.require_greeting()?;
    monitor.execute("qmp_capabilities", json!({}))?;
    Ok(monitor)
  }

  fn pipes(
    guest: &mut BoundToParent,
    session_deadline: Option<Instant>,
  ) -> Result<Self, Failure> {
    let Ok(stdin) = guest.take_stdin();
    let Ok(stdout) = guest.take_stdout();
    let command = stdin.ok_or("QEMU has no command pipe")?;
    let responses = stdout.ok_or("QEMU has no monitor output")?;
    let commands = LocalPipes::run(TimedPipe::new(OwnedFd::from(command)))?;
    let output = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(responses)))?;
    Ok(Self {
      commands,
      output,
      received: Vec::new(),
      session_deadline,
    })
  }

  fn next_line(&mut self, deadline: Instant) -> Result<Vec<u8>, Failure> {
    let mut scanned = 0_u32;

    for _ in 0..=MAX_QMP_LINE_BYTES {
      let (complete, wait) = self.pending_line(scanned, deadline)?;

      match complete {
        Some(line) => return Ok(line),
        None => {
          let total = self.receive(wait)?;
          scanned = total;
        }
      }
    }

    Err(Failure::from("QMP response line exceeds 64 KiB"))
  }

  fn pending_line(
    &mut self,
    scanned: u32,
    deadline: Instant,
  ) -> Result<(Option<Vec<u8>>, Duration), Failure> {
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
    let wait = deadline
      .checked_duration_since(now)
      .ok_or("QEMU did not answer the monitor")?;
    let line = self.take_line(scanned)?;
    Ok((line, wait))
  }

  fn take_line(&mut self, scanned: u32) -> Result<Option<Vec<u8>>, Failure> {
    let Ok(start) = index(scanned);
    let new_bytes = self
      .received
      .get(start..)
      .ok_or("invalid QMP scan position")?;

    match new_bytes.iter().position(|&byte| byte == b'\n') {
      Some(newline) => {
        let newline_offset = u32::try_from(newline)?;
        let ending = scanned
          .within_limits_add(newline_offset)
          .within_limits_add(1);
        let Ok(end) = index(ending);
        Ok(Some(self.received.drain(..end).collect()))
      }
      None => Ok(None),
    }
  }

  fn receive(&mut self, wait: Duration) -> Result<u32, Failure> {
    let total = u32::try_from(self.received.len())?;
    let remaining = MAX_QMP_LINE_BYTES.within_limits_subtract(total).min(4096);
    (remaining > 0)
      .then_some(())
      .ok_or("QMP response line exceeds 64 KiB")?;
    let mut buffer = [0; 4096];
    let Ok(capacity) = index(remaining);
    let window = buffer
      .get_mut(..capacity)
      .ok_or("invalid QMP read capacity")?;
    let received = LocalPipes::run(self.output.read_some(window, wait))?;
    (received > 0)
      .then_some(())
      .ok_or("QEMU closed the monitor")?;
    let Ok(length) = index(received);
    self.received.extend(window.iter().take(length).copied());
    Ok(total)
  }

  fn read_message(&mut self, deadline: Instant) -> Result<QmpMessage, Failure> {
    let line = self.next_line(deadline)?;
    QmpMessage::parse(&line)
  }

  fn execute(&mut self, name: &str, arguments: Value) -> Result<(), Failure> {
    let _reply = self.query(name, arguments)?;
    Ok(())
  }

  fn query(&mut self, name: &str, arguments: Value) -> Result<Box<RawValue>, Failure> {
    let deadline = self.deadline()?;
    let mut request = serde_json::to_vec(&json!({"execute": name, "arguments": arguments}))?;
    request.push(b'\n');
    self.write_request(&request, deadline)?;

    self.await_reply(name, deadline)
  }

  fn await_reply(&mut self, name: &str, deadline: Instant) -> Result<Box<RawValue>, Failure> {
    iterate(self, |monitor| {
      Ok(match monitor.read_message(deadline) {
        Ok(QmpMessage::Success(reply)) => Step::Halt(Ok(reply)),
        Ok(QmpMessage::Error(fault)) => {
          Step::Halt(Err(Failure::from(format!("QMP {name} failed: {fault}"))))
        }
        Ok(QmpMessage::Greeting | QmpMessage::EventOrUnknown) => Step::Again(monitor),
        Err(fault) => Step::Halt(Err(fault)),
      })
    })?
  }

  fn write_request(&self, request: &[u8], deadline: Instant) -> Result<(), Failure> {
    let mut remaining = request;

    for _ in request {
      match remaining {
        [] => return Ok(()),
        [_, ..] => {}
      }

      let unwritten = self.write_part(remaining, deadline)?;
      remaining = unwritten;
    }

    Ok(())
  }

  fn write_part<'a>(&self, remaining: &'a [u8], deadline: Instant) -> Result<&'a [u8], Failure> {
    let Ok(now) = console_operating_system_waiting::clock::SystemMonotonicClock::observe();
    let wait = deadline
      .checked_duration_since(now)
      .ok_or("QEMU did not read the monitor command")?;
    let written = LocalPipes::run(self.commands.write_some(remaining, wait))?;
    (written > 0)
      .then_some(())
      .ok_or("QEMU did not read the monitor command")?;
    let Ok(start) = index(written);
    remaining
      .get(start..)
      .ok_or_else(|| Failure::from("invalid QMP write length"))
  }

  fn send_keys(&mut self, keys: &[&str]) -> Result<(), Failure> {
    let codes: Vec<_> = keys
      .iter()
      .map(|key| json!({"type": "qcode", "data": key}))
      .collect();
    self.execute("send-key", json!({"keys": codes, "hold-time": 30}))
  }

  fn capture(&mut self, screenshot: &Path) -> Result<Vec<u8>, Failure> {
    self.execute("stop", json!({}))?;
    let captured = self
      .execute(
        "screendump",
        json!({"filename": SCREENSHOT, "device": "internal"}),
      )
      .and_then(|()| {
        console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
          screenshot,
        ))
        .map_err(Into::into)
      });
    let resumed = self.execute("cont", json!({}));
    let image = captured?;
    resumed?;
    Ok(image)
  }
}

fn serial_occurrences(serial: &Path, expected: &[u8]) -> Result<u32, Failure> {
  let bytes = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(serial),
  ) {
    Ok(bytes) => bytes,
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => return Ok(0),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        return Err(Failure::from(fault));
      }
    },
  };
  let Ok(count) = count_lines(&bytes, expected);
  Ok(count)
}

fn count_lines(bytes: &[u8], expected: &[u8]) -> Result<u32, console_core_never::Never> {
  let seen = bytes
    .split(|&byte| byte == b'\n')
    .reject(|line| {
      let without_cr = match line.strip_suffix(b"\r") {
        Some(stripped) => stripped,
        None => line,
      };
      without_cr != expected
    })
    .fold(0_u32, |count, _| count.within_limits_add(1));

  Ok(seen)
}

fn expect_line(
  guest: &mut BoundToParent,
  serial: &Path,
  line: &str,
  count: u32,
  timeout: Duration,
) -> Result<(), Failure> {
  let expected = format!("console-kernel: {line}");
  let Ok(patience) = Schedule::asking_every(timeout, POLL);
  let Ok(mut clock) = LiveClock::started();
  let found = console_operating_system_waiting::Effect::run(
    until_some_handed_result(patience, guest, |active| {
      let seen = serial_occurrences(serial, expected.as_bytes())?;

      match seen.cmp(&count) {
        std::cmp::Ordering::Greater | std::cmp::Ordering::Equal => return Ok(Some(())),
        std::cmp::Ordering::Less => {}
      }

      check_running(active, count, &expected)
    }),
    &mut clock,
  )?;
  found.ok_or_else(|| Failure::from(format!("expected {count} occurrence(s) of {expected:?}")))
}

fn check_running(
  active: &mut BoundToParent,
  count: u32,
  expected: &str,
) -> Result<Option<()>, Failure> {
  let running = console_program_lifetime::LocalChildren::run(active.try_wait())?;

  match running {
    Some(status) => Err(Failure::from(format!(
      "QEMU exited ({status}) before {count} occurrence(s) of {expected:?}"
    ))),
    None => Ok(None),
  }
}

fn wait_for_exit(guest: &mut BoundToParent) -> Result<ExitStatus, Failure> {
  wait_for_shutdown(guest, SHUTDOWN_TIMEOUT)
}

fn wait_for_shutdown(
  guest: &mut BoundToParent,
  timeout: Duration,
) -> Result<ExitStatus, Failure> {
  let Ok(patience) = Schedule::asking_every(timeout, POLL);
  let Ok(mut clock) = LiveClock::started();
  let status = console_operating_system_waiting::Effect::run(
    until_some_handed_result(patience, guest, |active| {
      console_program_lifetime::LocalChildren::run(active.try_wait())
    }),
    &mut clock,
  )?;

  status.ok_or_else(|| Failure::from("QEMU did not exit after Escape"))
}

struct Seat<'a> {
  monitor: &'a mut Monitor,
  guest: &'a mut BoundToParent,
  serial: &'a Path,
}

struct BrowserFrames {
  opened: Vec<u8>,
  scrolled: Vec<u8>,
}

impl Seat<'_> {
  fn notice(&mut self, message: &str, count: u32) -> Result<(), Failure> {
    expect_line(self.guest, self.serial, message, count, SHUTDOWN_TIMEOUT)
  }

  fn send_and_wait(&mut self, keys: &[&str], message: &str, count: u32) -> Result<(), Failure> {
    self.monitor.send_keys(keys)?;
    self.notice(message, count)
  }

  fn verify_guest(&mut self, screen: &Path, dma: Dma) -> Result<(), Failure> {
    self.keyboard_ready(dma)?;
    self.check_shift(screen)?;
    self.wrap_ring()?;
    self.send_and_wait(&["esc"], "USB keyboard test ended", 1)?;
    self.verify_dma(dma, "AMD-Vi DMA window revoked")?;
    self.kernel_exit()
  }

  fn keyboard_ready(&mut self, dma: Dma) -> Result<(), Failure> {
    expect_line(
      self.guest,
      self.serial,
      "USB keyboard ready. Press keys to see events. Escape exits.",
      1,
      Duration::from_secs(45),
    )?;
    self.notice(
      "the panel is 1600 by 2560, and boot progress is drawn on it",
      1,
    )?;
    self.verify_dma(dma, "AMD-Vi DMA window active")
  }

  fn verify_dma(&mut self, dma: Dma, message: &str) -> Result<(), Failure> {
    match dma {
      Dma::AmdVi => self.notice(message, 1),
      Dma::Direct => Ok(()),
    }
  }

  fn check_shift(&mut self, screen: &Path) -> Result<(), Failure> {
    let before = self.monitor.capture(screen)?;
    self.send_and_wait(&["shift", "a"], "key pressed: A (USB 0x04)", 1)?;
    self.notice("key released: USB 0x04", 1)?;
    let after = self.monitor.capture(screen)?;
    (before != after)
      .then_some(())
      .ok_or_else(|| Failure::from("the key events did not change the framebuffer"))
  }

  fn wrap_ring(&mut self) -> Result<(), Failure> {
    for count in 1..=35 {
      self.send_and_wait(&["b"], "key pressed: b (USB 0x05)", count)?;
      self.notice("key released: USB 0x05", count)?;
    }

    Ok(())
  }

  fn kernel_exit(&mut self) -> Result<(), Failure> {
    let status = wait_for_exit(self.guest)?;
    (status.code() == Some(1))
      .then_some(())
      .ok_or_else(|| Failure::from(format!("the kernel did not exit successfully ({status})")))
  }

  fn verify_browser(&mut self, screen: &Path) -> Result<(), Failure> {
    expect_line(
      self.guest,
      self.serial,
      "F2 opens the native browser.",
      1,
      MONITOR_TIMEOUT,
    )?;
    let frames = self.open_and_scroll(screen, "f2")?;
    self.verify_renderer_restart(screen, &frames)?;
    self.close_browser()
  }

  fn close_browser(&mut self) -> Result<(), Failure> {
    self.send_and_wait(&["esc"], "Native browser closed. F2 opens it again.", 1)?;
    self.send_and_wait(&["a"], "key pressed: a (USB 0x04)", 1)?;
    self.monitor.send_keys(&["esc"])?;
    self.kernel_exit()
  }

  fn open_and_scroll(&mut self, screen: &Path, shortcut: &str) -> Result<BrowserFrames, Failure> {
    let preview = self.monitor.capture(screen)?;
    self.send_and_wait(&[shortcut], "Native browser opened the local HTML page", 1)?;
    let opened = self.monitor.capture(screen)?;
    (opened != preview)
      .then_some(())
      .ok_or("the local HTML page did not appear")?;
    let scrolled = self.scroll_down(screen, &opened)?;
    Ok(BrowserFrames { opened, scrolled })
  }

  fn scroll_down(&mut self, screen: &Path, opened: &[u8]) -> Result<Vec<u8>, Failure> {
    self.send_and_wait(&["down"], "Native browser scrolled", 1)?;
    let scrolled = self.monitor.capture(screen)?;
    (scrolled != opened)
      .then_some(())
      .ok_or("scrolling did not change the framebuffer")?;
    Ok(scrolled)
  }

  fn verify_renderer_restart(
    &mut self,
    screen: &Path,
    frames: &BrowserFrames,
  ) -> Result<(), Failure> {
    for (count, key) in [(1, "r"), (2, "l")] {
      self.send_and_wait(
        &[key],
        "Native browser replaced the faulted renderer",
        count,
      )?;
      let restored = self.monitor.capture(screen)?;
      (restored == frames.scrolled)
        .then_some(())
        .ok_or("the replacement renderer did not restore the scrolled frame")?;
    }

    self.notice("Browser renderer allocation limited", 1)?;
    self.scroll_back(screen, &frames.opened)
  }

  fn scroll_back(&mut self, screen: &Path, opened: &[u8]) -> Result<(), Failure> {
    self.send_and_wait(&["up"], "Native browser scrolled", 2)?;
    let restored = self.monitor.capture(screen)?;
    (restored == opened)
      .then_some(())
      .ok_or_else(|| Failure::from("the replacement renderer could not scroll back"))
  }
}

#[doc = "Allow QMP to send the key release after its hold interval."]
fn wait_for_escape_release() -> Result<(), console_core_never::Never> {
  LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(50)))
}

#[doc = "Read doubled font dots from the rotated QEMU portrait capture independently of the guest renderer."]
fn visible_lines(frame: &[u8], text: &str) -> Result<u32, Failure> {
  let pixels = frame
    .strip_prefix(b"P6\n1600 2560\n255\n")
    .ok_or("expected the portrait RGB framebuffer")?;
  let columns = pixels.rchunks_exact(4800);
  (columns.len() == 2560)
    .then_some(())
    .ok_or("incomplete framebuffer")?;
  columns
    .remainder()
    .is_empty()
    .then_some(())
    .ok_or("incomplete framebuffer")?;
  let mut count = 0_u32;

  for top in (0_u32..4800).step_by(48) {
    let matched = line_matches(columns.clone(), top, text)?;
    count = count.within_limits_add(u32::from(matched == Equality::Equal));
  }

  let graphical = graphical::count(pixels, graphical::Panel::Rotated, text)?;
  Ok(count.within_limits_add(graphical))
}

fn line_matches(
  mut line: std::slice::RChunksExact<'_, u8>,
  top: u32,
  text: &str,
) -> Result<Equality, Failure> {
  let mut matches = true;

  for code in text.bytes() {
    let matched = glyph_matches(&mut line, top, code)?;
    matches &= matched == Equality::Equal;
  }

  Ok(Equality::from(matches))
}

fn glyph_matches(
  line: &mut std::slice::RChunksExact<'_, u8>,
  top: u32,
  code: u8,
) -> Result<Equality, Failure> {
  let Ok(start) = index(top);
  let Ok(position) = index(code);
  let glyph = console_core_bitmap_font::legacy::BASIC_LEGACY
    .get(position)
    .ok_or("missing test glyph")?;
  let mut matches = true;

  for dot in [1, 2, 4, 8, 16, 32, 64, 128] {
    let expected = glyph
      .iter()
      .flat_map(|row| [u8::from(row & dot != 0).within_limits_multiply(255); 6]);

    for _copy in 0..2 {
      let cell = line
        .next()
        .and_then(|column| column.get(start..))
        .and_then(|tail| tail.get(..48))
        .ok_or("line exceeds screen")?;
      matches &= cell.iter().copied().eq(expected.clone());
    }
  }

  Ok(Equality::from(matches))
}

fn expect_visible(
  monitor: &mut Monitor,
  serial: &Path,
  text: &str,
  count: u32,
) -> Result<(), Failure> {
  let frame = monitor.capture(&serial.with_file_name(SCREENSHOT))?;
  let seen = visible_lines(&frame, text)?;
  (seen == count).then_some(()).ok_or_else(|| {
    Failure::from(format!(
      "expected {count} visible lines starting with {text:?}, saw {seen}"
    ))
  })
}

impl Seat<'_> {
  fn verify_generation(
    &mut self,
    calculator: Option<(CalculatorBoot, GenerationCheck)>,
  ) -> Result<(), Failure> {
    self.ready()?;
    self.notice("Console launcher", 1)?;
    self.monitor.send_keys(&["c"])?;

    match calculator {
      Some((boot, generation)) => self.calculate(boot, generation),
      None => self.verify_launcher(),
    }
  }

  fn verify_launcher(&mut self) -> Result<(), Failure> {
    self.exit_generation()?;
    let printed = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(self.serial),
    )?;
    (!printed.contains("Calculator"))
      .then_some(())
      .ok_or_else(|| Failure::from("a disabled Calculator appeared in the session"))
  }

  fn exit_generation(&mut self) -> Result<(), Failure> {
    self.monitor.send_keys(&["esc"])?;
    let status = wait_for_exit(self.guest)?;
    (status.code() == Some(65)).then_some(()).ok_or_else(|| {
      Failure::from(format!(
        "the generation did not exit successfully ({status})"
      ))
    })
  }

  fn calculate(
    &mut self,
    boot: CalculatorBoot,
    generation: GenerationCheck,
  ) -> Result<(), Failure> {
    self.check_generation(boot, generation)?;
    let answer = self.number_format(boot)?;
    self.calculation_keys(answer)?;
    self.close_calculator(boot)?;
    self.check_workspace(boot, generation, answer)?;
    let Ok(()) = wait_for_escape_release();
    self.exit_generation()
  }

  fn check_generation(
    &mut self,
    boot: CalculatorBoot,
    generation: GenerationCheck,
  ) -> Result<(), Failure> {
    match generation {
      GenerationCheck::Effect => self.notice("Native Effect scoped retry completed", 1),
      GenerationCheck::ConsoleOs => self.notice(
        match boot {
          CalculatorBoot::Save => "ConsoleOS opened the installed generation (Fresh)",
          CalculatorBoot::Reopen => "ConsoleOS opened the installed generation (Resume)",
        },
        1,
      ),
      GenerationCheck::Firmware => Ok(()),
    }
  }

  fn number_format(&mut self, boot: CalculatorBoot) -> Result<&'static str, Failure> {
    self.notice("C: Calculator | Esc: Exit", 1)?;
    self.notice(
      "Calculator opened. Type a calculation and press Enter. Esc returns.",
      1,
    )?;
    let (format, answer) = match boot {
      CalculatorBoot::Save => ("Number format: decimal", "12+34 = 46"),
      CalculatorBoot::Reopen => ("Number format: scientific", "12+34 = 4.6e1"),
    };
    self.notice(format, 1)?;
    Ok(answer)
  }

  fn calculation_keys(&mut self, answer: &str) -> Result<(), Failure> {
    const INPUT: &str = "Calculator input updated";
    let sequence: &[(&[&str], &str, &str, u32)] = &[
      (&["1"], "1", INPUT, 1),
      (&["2"], "12", INPUT, 2),
      (&["shift", "equal"], "12+", INPUT, 3),
      (&["3"], "12+3", INPUT, 4),
      (&["4"], "12+34", INPUT, 5),
      (&["ret"], answer, "Calculator result displayed", 1),
      (&["9"], "9", INPUT, 6),
      (&["slash"], "9/", INPUT, 7),
      (&["0"], "9/0", INPUT, 8),
      (&["ret"], "9/0 = Error", "Calculator error displayed", 1),
    ];

    for &(keys, shown, notice, count) in sequence {
      self.send_and_wait(keys, notice, count)?;
      self.private_display(shown)?;
    }

    Ok(())
  }

  fn private_display(&mut self, shown: &str) -> Result<(), Failure> {
    expect_visible(self.monitor, self.serial, shown, 1)?;
    let leaked = format!("console-kernel: {shown}");
    let count = serial_occurrences(self.serial, leaked.as_bytes())?;
    (count == 0)
      .then_some(())
      .ok_or_else(|| Failure::from("Calculator copied private content to the serial log"))
  }

  fn close_calculator(&mut self, boot: CalculatorBoot) -> Result<(), Failure> {
    match boot {
      CalculatorBoot::Save => self.send_and_wait(&["f"], "Number format: scientific", 1)?,
      CalculatorBoot::Reopen => {}
    }

    self.send_and_wait(&["esc"], "Console launcher", 2)
  }

  fn check_workspace(
    &mut self,
    boot: CalculatorBoot,
    generation: GenerationCheck,
    answer: &str,
  ) -> Result<(), Failure> {
    match generation {
      GenerationCheck::ConsoleOs => {
        expect_visible(self.monitor, self.serial, "ConsoleOS", 1)?;
        println!("P0-01 verified rotated framebuffer for {answer}, error and launcher");
        workspace::verify(self, boot)
      }
      GenerationCheck::Effect | GenerationCheck::Firmware => Ok(()),
    }
  }
}

enum FirmwareImage {
  Combined,
  Code,
  Variables,
}

fn ovmf(image: FirmwareImage) -> Result<&'static Path, Failure> {
  let locations = match image {
    FirmwareImage::Code => [
      "/usr/share/edk2/x64/OVMF_CODE.4m.fd",
      "/usr/share/OVMF/OVMF_CODE_4M.fd",
    ],
    FirmwareImage::Variables => [
      "/usr/share/edk2/x64/OVMF_VARS.4m.fd",
      "/usr/share/OVMF/OVMF_VARS_4M.fd",
    ],
    FirmwareImage::Combined => ["/usr/share/edk2/x64/OVMF.4m.fd", "/usr/share/OVMF/OVMF.fd"],
  };
  let found = locations.into_iter().map(Path::new).find(|at| {
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::open_read_only(at),
    )
    .and_then(|file| {
      console_operating_system_atomic_writes::run_shared(
        console_operating_system_atomic_writes::filesystem::file_metadata(),
        &file,
      )
    })
    .is_ok_and(|metadata| metadata.is_file())
  });

  found.ok_or_else(|| Failure::from("the required OVMF firmware image is unavailable"))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BootMedia {
  Usb,
  FirmwareSettings,
  SessionDisk(&'static str),
}

impl From<Check> for BootMedia {
  fn from(check: Check) -> Self {
    match check {
      Check::Replacement(workspace::Stage::Full) => Self::SessionDisk(workspace::FULL_DISK),
      Check::Appearance
      | Check::Panels
      | Check::Checkpoint(_)
      | Check::Accounts(_)
      | Check::Awake(..)
      | Check::Replacement(workspace::Stage::Published | workspace::Stage::Reopened)
      | Check::Calculator {
        generation: GenerationCheck::ConsoleOs,
        ..
      } => Self::SessionDisk("if=none,id=preview,format=raw,file=session.img"),
      Check::Calculator {
        generation: GenerationCheck::Effect | GenerationCheck::Firmware,
        ..
      } => Self::FirmwareSettings,
      Check::Keyboard(_) | Check::Browser | Check::Launcher => Self::Usb,
    }
  }
}

impl BootMedia {
  fn drive(self, esp: &Path) -> Result<(String, &'static str), Failure> {
    let text = esp.to_str().ok_or("the ESP path must be UTF-8")?;

    Ok(match self {
      Self::SessionDisk(image) => (
        String::from(image),
        "virtio-blk-pci,drive=preview,disable-modern=on,disable-legacy=off,queue-size=8,num-queues=1,request-merging=off,bootindex=1",
      ),
      Self::Usb | Self::FirmwareSettings => (
        format!(
          "if=none,id=preview,format=raw,file=fat:{},readonly=on",
          text.replace(',', ",,")
        ),
        "usb-storage,bus=xhci.0,drive=preview,removable=on,bootindex=1",
      ),
    })
  }

  #[doc = "Keep the settings store across reboots. Session disks get fresh firmware variables at each boot."]
  fn prepare(self, esp: &Path, work: &Path) -> Result<(), Failure> {
    match self {
      Self::SessionDisk(_) => {
        let _bytes = console_operating_system_atomic_writes::LocalFiles::run(
          console_operating_system_atomic_writes::filesystem::copy(esp, work.join("session.img")),
        )?;
        Ok(())
      }
      Self::FirmwareSettings => fresh_variables(work),
      Self::Usb => Ok(()),
    }
  }

  fn firmware(self, work: &Path, command: &mut std::process::Command) -> Result<(), Failure> {
    match self {
      Self::Usb => {
        let firmware = ovmf(FirmwareImage::Combined)?;
        command.arg("-bios").arg(firmware);
        Ok(())
      }
      Self::SessionDisk(_) => {
        fresh_variables(work)?;
        attach_flash(command)
      }
      Self::FirmwareSettings => attach_flash(command),
    }
  }
}

fn fresh_variables(work: &Path) -> Result<(), Failure> {
  let template = ovmf(FirmwareImage::Variables)?;
  let _bytes = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::copy(template, work.join("vars.fd")),
  )?;
  Ok(())
}

fn attach_flash(command: &mut std::process::Command) -> Result<(), Failure> {
  let code = ovmf(FirmwareImage::Code)?;
  let firmware = format!("if=pflash,format=raw,readonly=on,file={}", code.display());
  command.args([
    "-drive",
    &firmware,
    "-drive",
    "if=pflash,format=raw,file=vars.fd",
  ]);
  Ok(())
}

#[derive(Clone, Copy)]
enum Devices {
  Keyboard,
  Remapped,
  Network,
  Resume,
  Desktop,
}

impl From<Check> for Devices {
  fn from(check: Check) -> Self {
    match check {
      Check::Checkpoint(workspace::Checkpoint::Resume) => Self::Resume,
      Check::Keyboard(Dma::AmdVi) => Self::Remapped,
      Check::Panels => Self::Desktop,
      Check::Accounts(workspace::Accounts::Trace)
      | Check::Checkpoint(workspace::Checkpoint::Save)
      | Check::Awake(
        workspace::Interval::Active,
        workspace::Exercise::Cycles | workspace::Exercise::LongRun,
      )
      | Check::Calculator {
        generation: GenerationCheck::ConsoleOs,
        boot: CalculatorBoot::Save,
      } => Self::Network,
      Check::Appearance
      | Check::Accounts(workspace::Accounts::Recovery)
      | Check::Keyboard(Dma::Direct)
      | Check::Awake(..)
      | Check::Replacement(_)
      | Check::Browser
      | Check::Calculator { .. }
      | Check::Launcher => Self::Keyboard,
    }
  }
}

impl Devices {
  fn firmware(
    self,
    media: BootMedia,
    work: &Path,
    command: &mut std::process::Command,
  ) -> Result<(), Failure> {
    match self {
      Self::Resume => {
        attach_flash(command)?;
        command.args(["-incoming", "defer"]);
        Ok(())
      }
      Self::Keyboard | Self::Remapped | Self::Network | Self::Desktop => {
        media.firmware(work, command)
      }
    }
  }

  fn peripherals(self, work: &Path, command: &mut std::process::Command) -> Result<(), Failure> {
    match self {
      Self::Desktop => {
        workspace::volume_fixture(work)?;
        command.args([
          "-device",
          "qemu-xhci,id=volume,addr=0a.0,p2=2,p3=0",
          "-blockdev",
          "driver=file,node-name=source,read-only=on,filename=stick.bin",
          "-device",
          "qemu-xhci,id=touch,addr=09.0",
          "-device",
          "usb-tablet,bus=touch.0",
          "-audiodev",
          "wav,id=speaker,path=tone.wav",
          "-machine",
          "pcspk-audiodev=speaker",
          "-audiodev",
          "wav,id=pcm,path=pcm.wav,out.frequency=48000",
          "-device",
          "AC97,addr=0b.0,audiodev=pcm",
        ]);

        workspace::network(work, command)
      }
      Self::Network | Self::Resume => workspace::network(work, command),
      Self::Keyboard | Self::Remapped => Ok(()),
    }
  }

  fn keyboard(
    self,
    command: &mut std::process::Command,
  ) -> Result<(), console_core_never::Never> {
    match self {
      Self::Remapped => command.args([
        "-device",
        "amd-iommu,dma-remap=on,intremap=off",
        "-device",
        "pcie-root-port,id=usb-root,chassis=1,slot=1",
        "-device",
        "qemu-xhci,id=xhci,bus=usb-root",
      ]),

      Self::Keyboard | Self::Network | Self::Resume | Self::Desktop => {
        command.args(["-device", "qemu-xhci,id=xhci"])
      }
    };

    Ok(())
  }

  fn external(
    self,
    command: &mut std::process::Command,
  ) -> Result<(), console_core_never::Never> {
    match self {
      Self::Desktop => {
        command.args([
          "-device",
          "pcie-root-port,id=external,chassis=1,slot=1,addr=0c.0",
          "-device",
          "bochs-display,id=monitor,bus=external,addr=0.0",
        ]);
      }
      Self::Keyboard | Self::Remapped | Self::Network | Self::Resume => {}
    }

    Ok(())
  }
}

fn configure(esp: &Path, work: &Path, check: Check) -> Result<std::process::Command, Failure> {
  let profile = Devices::from(check);
  let media = BootMedia::from(check);
  let (drive, device) = media.drive(esp)?;
  let Ok(mut command) = Program::QemuX86_64.command();

  command.current_dir(work).args([
    "-machine", "q35", "-cpu", "qemu64", "-m", "256M", "-drive", &drive,
  ]);
  profile.firmware(media, work, &mut command)?;
  profile.peripherals(work, &mut command)?;
  let Ok(()) = profile.keyboard(&mut command);
  command
    .args([
      "-device",
      device,
      "-device",
      "usb-kbd,bus=xhci.0,id=keyboard",
      "-serial",
      "file:serial.log",
      "-display",
      "none",
      "-qmp",
      "stdio",
      "-nic",
      "none",
      "-vga",
      "none",
      "-device",
      "VGA,id=internal,vgamem_mb=32,xres=1600,yres=2560,xmax=1600,ymax=2560",
      "-device",
      "isa-debug-exit,iobase=0xf4,iosize=0x04",
      "-no-reboot",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
  let Ok(()) = profile.external(&mut command);
  Ok(command)
}

fn run(esp: &Path, work: &Path, check: Check) -> Result<(), Failure> {
  let command = configure(esp, work, check)?;
  let serial = work.join("serial.log");
  let result = resolver::with_guest(command, |guest| exercise(guest, work, &serial, check));

  match result {
    Ok(()) => Ok(()),
    Err(fault) => {
      let Ok(()) = report(&serial);
      Err(fault)
    }
  }
}

fn report(serial: &Path) -> Result<(), console_core_never::Never> {
  match console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
    serial,
  )) {
    Ok(bytes) => match std::io::stderr().write_all(&bytes) {
      Ok(()) => {}
      Err(output) => eprintln!("could not display QEMU serial log: {output}"),
    },
    Err(read) => eprintln!("could not read QEMU serial log: {read}"),
  }

  Ok(())
}

fn exercise(
  guest: &mut BoundToParent,
  work: &Path,
  serial: &Path,
  check: Check,
) -> Result<(), Failure> {
  let mut monitor = Monitor::connect(guest)?;
  let mut seat = Seat {
    monitor: &mut monitor,
    guest,
    serial,
  };
  seat.exercise(work, check)
}

impl Seat<'_> {
  fn exercise(&mut self, work: &Path, check: Check) -> Result<(), Failure> {
    match check {
      Check::Appearance
      | Check::Panels
      | Check::Checkpoint(_)
      | Check::Accounts(_)
      | Check::Awake(..)
      | Check::Replacement(_) => workspace::exercise(self, check),
      Check::Keyboard(dma) => self.keyboard_test(work, dma),
      Check::Browser => self.browser_test(work),
      Check::Calculator { boot, generation } => self.generation_test(Some((boot, generation))),
      Check::Launcher => self.generation_test(None),
    }
  }

  fn keyboard_test(&mut self, work: &Path, dma: Dma) -> Result<(), Failure> {
    self.verify_guest(&work.join(SCREENSHOT), dma)?;
    println!(
      "USB keyboard press and release reached Console, changed the portrait framebuffer, and survived ring wrap."
    );
    Ok(())
  }

  fn browser_test(&mut self, work: &Path) -> Result<(), Failure> {
    self.verify_browser(&work.join(SCREENSHOT))?;
    println!("The native HTML page scrolled and kept its viewport across renderer faults.");
    Ok(())
  }

  fn generation_test(
    &mut self,
    calculator: Option<(CalculatorBoot, GenerationCheck)>,
  ) -> Result<(), Failure> {
    self.verify_generation(calculator)?;
    println!("The native generation booted and honored programs.calculator.enable.");
    Ok(())
  }
}

const USAGE: &str = "usage: kernel-usb IMAGE [consoleos | consoleos-checkpoint | consoleos-accounts | consoleos-homes | consoleos-panels | consoleos-awake | consoleos-cycles | consoleos-long-run | consoleos-recovery] | ESP_DIRECTORY [amd-vi | browser | calculator | calculator-effect | launcher]";

fn main() -> Result<(), Failure> {
  let mut args = std::env::args_os().skip(1);
  let esp_argument = args
    .next()
    .ok_or_else(|| Error::new(ErrorKind::InvalidInput, USAGE))?;

  match esp_argument.to_str() {
    Some("--distribution") => run_distribution(args),
    Some(_) | None => {
      let esp = console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::canonicalize(esp_argument),
      )?;
      let check = parse_check(args)?;
      run_private(&esp, check)
    }
  }
}

fn run_distribution(args: impl Iterator<Item = std::ffi::OsString>) -> Result<(), Failure> {
  let arguments = args
    .map(|word| {
      word
        .into_string()
        .map_err(|_| Error::new(ErrorKind::InvalidInput, USAGE))
    })
    .collect::<Result<Vec<_>, _>>()?;
  distribution::run(&arguments)
}

fn parse_check(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Check, Failure> {
  const MODES: &[(&str, Check)] = &[
    ("amd-vi", Check::Keyboard(Dma::AmdVi)),
    ("browser", Check::Browser),
    ("consoleos-panels", Check::Panels),
    (
      "consoleos-checkpoint",
      Check::Checkpoint(workspace::Checkpoint::Save),
    ),
    (
      "consoleos-accounts",
      Check::Accounts(workspace::Accounts::Trace),
    ),
    (
      "consoleos-homes",
      Check::Accounts(workspace::Accounts::Recovery),
    ),
    ("consoleos-awake", {
      Check::Awake(workspace::Interval::Active, workspace::Exercise::Awake)
    }),
    ("consoleos-cycles", {
      Check::Awake(workspace::Interval::Active, workspace::Exercise::Cycles)
    }),
    ("consoleos-long-run", {
      Check::Awake(workspace::Interval::Active, workspace::Exercise::LongRun)
    }),
    (
      "consoleos-recovery",
      Check::Replacement(workspace::Stage::Reopened),
    ),
    (
      "consoleos",
      Check::Calculator {
        boot: CalculatorBoot::Save,
        generation: GenerationCheck::ConsoleOs,
      },
    ),
    (
      "calculator",
      Check::Calculator {
        boot: CalculatorBoot::Save,
        generation: GenerationCheck::Firmware,
      },
    ),
    (
      "calculator-effect",
      Check::Calculator {
        boot: CalculatorBoot::Save,
        generation: GenerationCheck::Effect,
      },
    ),
    ("launcher", Check::Launcher),
  ];
  let usage = || Error::new(ErrorKind::InvalidInput, USAGE);

  match (args.next(), args.next()) {
    (_, Some(_)) => Err(Failure::from(usage())),
    (None, None) => Ok(Check::Keyboard(Dma::Direct)),
    (Some(name), None) => MODES
      .iter()
      .find(|(key, _)| name == *key)
      .map(|(_, check)| *check)
      .ok_or_else(|| Failure::from(usage())),
  }
}

fn run_private(esp: &Path, check: Check) -> Result<(), Failure> {
  let Ok(configured) = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::configured_root(),
  );
  let scratch_root = match configured {
    Some(path) => path,
    None => PathBuf::from("target/kernel"),
  };
  let canonical_root = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::canonicalize(scratch_root),
  )?;
  let directory = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::private_under(&canonical_root, "usb"),
  )?;
  let Ok(scratch) = TemporaryPath::directory(directory, |_, fault| {
    eprintln!("removing kernel test directory: {fault}")
  });

  let outcome = check_in(esp, &scratch, check);
  let Ok(()) = console_operating_system_atomic_writes::LocalFiles::run(scratch.cleanup());

  outcome
}

fn check_in(esp: &Path, scratch: &Path, check: Check) -> Result<(), Failure> {
  BootMedia::from(check).prepare(esp, scratch)?;

  run(esp, scratch, check)?;
  after_boot(esp, scratch, check)
}

fn after_boot(esp: &Path, scratch: &Path, check: Check) -> Result<(), Failure> {
  match check {
    Check::Calculator { generation, .. } => reopen(esp, scratch, generation),
    Check::Awake(_, exercise) => run(
      esp,
      scratch,
      Check::Awake(workspace::Interval::Reboot, exercise),
    ),
    Check::Panels => run(esp, scratch, Check::Appearance),
    Check::Checkpoint(_) => run(
      esp,
      scratch,
      Check::Checkpoint(workspace::Checkpoint::Resume),
    ),
    Check::Appearance
    | Check::Accounts(_)
    | Check::Replacement(_)
    | Check::Keyboard(_)
    | Check::Browser
    | Check::Launcher => Ok(()),
  }
}

fn reopen(esp: &Path, scratch: &Path, generation: GenerationCheck) -> Result<(), Failure> {
  run(
    esp,
    scratch,
    Check::Calculator {
      boot: CalculatorBoot::Reopen,
      generation,
    },
  )?;
  println!("Calculator reopened the saved number format after reboot.");

  verify_replacement(esp, scratch, generation)
}

fn verify_replacement(
  esp: &Path,
  scratch: &Path,
  generation: GenerationCheck,
) -> Result<(), Failure> {
  match generation {
    GenerationCheck::ConsoleOs => {
      workspace::check_directory(scratch)?;

      for stage in [
        workspace::Stage::Full,
        workspace::Stage::Published,
        workspace::Stage::Reopened,
      ] {
        run(esp, scratch, Check::Replacement(stage))?;
      }
    }
    GenerationCheck::Effect | GenerationCheck::Firmware => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::ffi::OsString;

  fn monitor_with(replies: &[u8]) -> Result<Monitor, Failure> {
    let (reader, mut writer) = std::io::pipe()?;
    writer.write_all(replies)?;
    let output = LocalPipes::run(TimedReadPipe::new(OwnedFd::from(reader)))?;
    let commands = LocalPipes::run(TimedPipe::new(OwnedFd::from(writer)))?;
    Ok(Monitor {
      commands,
      output,
      received: Vec::new(),
      session_deadline: None,
    })
  }

  #[test]
  fn monitor_preserves_replies_and_skips_events() -> Result<(), Failure> {
    let mut monitor =
      monitor_with(b"{\"QMP\":{}}\r\n{\"event\":\"RESET\"}\n{\"return\":42}\n{\"error\":{}}\n")?;
    let deadline = monitor.deadline()?;
    let greeting = monitor.read_message(deadline)?;
    greeting.require_greeting()?;
    let result = monitor.await_reply("first", deadline)?;
    assert_eq!(result.get(), "42");
    assert!(monitor.await_reply("next", deadline).is_err());
    Ok(())
  }

  #[test]
  fn monitor_requires_a_newline_within_the_limit() -> Result<(), Failure> {
    let mut monitor = monitor_with(b"\n")?;
    let deadline = monitor.deadline()?;
    monitor.received = vec![b' '; 65535];
    let full = monitor.next_line(deadline)?;
    assert_eq!(full.len(), 65536);
    monitor.received = vec![b' '; 65536];
    assert!(monitor.next_line(deadline).is_err());
    Ok(())
  }

  #[test]
  fn mode_is_optional_and_rejects_extra_arguments() {
    assert!(matches!(
      parse_check(std::iter::empty()),
      Ok(Check::Keyboard(Dma::Direct))
    ));
    assert!(matches!(
      parse_check([OsString::from("consoleos-checkpoint")].into_iter()),
      Ok(Check::Checkpoint(workspace::Checkpoint::Save))
    ));
    assert!(parse_check([OsString::from("unknown")].into_iter()).is_err());
    assert!(parse_check(["launcher", "extra"].into_iter().map(OsString::from)).is_err());
  }
}
