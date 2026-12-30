//! Only display pixels and input events cross the viewer boundary.
//! The guest repaints the shared framebuffer during presentation. The
//! viewer receives a stable read-only snapshot. A delta requires consecutive
//! publications. A seat change invalidates the snapshot even during a delay.
//! Submit input immediately and delay only capture. QEMU holds a key for
//! 30 ms, and the tablet needs time to sample a press before its release.
use super::*;
use console_core_arithmetic::WithinLimitsMultiply;
use console_core_computer_concepts::Equality;
use console_core_external_programs::{Program, command_for};
use console_core_number_conversion::{fixed_index, index, indices};
use console_core_places::{Base, LocalPlaces};
use console_core_time::ElapsedTime;
use console_defaults::input::{self, Field, ViewerDelay};
use console_operating_system::Effect;
use console_program_contract::services::desktop::viewer_input::{self, ContactState, KeyShift};
use console_waiting::clock::{Clock, LiveClock};
use std::cmp::Ordering;
use std::ops::Range;
use std::os::fd::{AsFd, BorrowedFd};
mod events;
mod privacy;
mod transport;
use console_core_state_machine::SingleEffectMachine;
use console_program_contract::services::desktop::VIEWER_SEAT_EPOCH;
use transport::Transport;

#[derive(Clone, Copy)]
pub(super) enum Viewer {
  Installed,
  Reuse,
  Build,
}

enum Ethernet<'a> {
  Offline,
  Adapter { work: &'a Path, connected: bool },
}

enum Pointer {
  Released,
  Dragging(Instant),
  Queued(u16, u16),
}

impl Pointer {
  fn submit(
    &mut self,
    cursor: &mut viewer_input::Cursor,
    page: &File,
    contact: Option<(viewer_input::Event, Self)>,
  ) -> Result<()> {
    let (input, next) = match contact {
      None => return Ok(()),
      Some(transition) => transition,
    };
    transport::send(cursor, page, input)?;
    *self = next;
    Ok(())
  }

  fn contact(
    &mut self,
    event: &str,
    args: &[&str],
  ) -> Result<Option<(viewer_input::Event, Self)>> {
    match (event, args, &*self) {
      ("up", [], Self::Queued(x, y)) => Ok(Some((
        viewer_input::Event::Contact {
          x: *x,
          y: *y,
          state: ContactState::Up,
        },
        Self::Released,
      ))),
      ("up", [], Self::Released) => Ok(None),
      ("down" | "move", [x, y], _) => self.position(event, [x, y]),
      _ => Err(Failure::from("invalid pointer event")),
    }
  }

  fn position(
    &mut self,
    event: &str,
    [column, row]: [&str; 2],
  ) -> Result<Option<(viewer_input::Event, Self)>> {
    let x = column.parse::<u16>()?;
    let y = row.parse::<u16>()?;

    match (x, y, event) {
      (32768.., _, _) | (_, 32768.., _) => Err(Failure::from("invalid pointer coordinate")),
      (_, _, "move") => {
        *self = Self::Queued(x, y);
        Ok(None)
      }
      _ => Ok(Some((
        viewer_input::Event::Contact {
          x,
          y,
          state: ContactState::Down,
        },
        Self::Queued(x, y),
      ))),
    }
  }
}

fn coordinates(events: &mut Vec<serde_json::Value>, event: &str, args: &[&str]) -> Result<()> {
  match (event, args) {
    ("up", _) => {}
    (_, [x, y]) => {
      for (axis, coordinate) in [("x", x), ("y", y)] {
        let value = coordinate_value(coordinate)?;
        events.push(json!({"type":"abs","data":{"axis":axis,"value":value}}));
      }
    }
    _ => return Err(Failure::from("missing coordinates")),
  }

  Ok(())
}

fn coordinate_value(text: &str) -> Result<u16> {
  let value = text.parse::<u16>()?;
  (value <= 32767)
    .then_some(value)
    .ok_or_else(|| Failure::from("invalid pointer coordinate"))
}

fn separate(previous: Instant, minimum: Duration) -> std::result::Result<(), Never> {
  let Ok(elapsed) = SystemMonotonicClock::elapsed_since(previous);

  match minimum.checked_sub(elapsed) {
    Some(remaining) => LiveClock::run(|clock: &mut LiveClock| clock.pause(remaining)),
    None => Ok(()),
  }
}

struct Key {
  code: u32,
  modifiers: u32,
}

fn shift(code: u32) -> std::result::Result<KeyShift, Never> {
  Ok(match code {
    43 | 42 | 0xffab | 0xffaa | 65..=90 => KeyShift::Held,
    _ => KeyShift::Clear,
  })
}

fn key(code: u32) -> std::result::Result<Option<(String, KeyShift)>, Never> {
  let Ok(shifted) = shift(code);

  match code {
    0xffb0..=0xffb9 => {
      return Ok(
        code
          .checked_sub(0xffb0)
          .map(|digit| (digit.to_string(), KeyShift::Clear)),
      );
    }
    0xffbe..=0xffc9 => {
      return Ok(
        code
          .checked_sub(0xffbd)
          .map(|number| (format!("f{number}"), KeyShift::Clear)),
      );
    }
    48..=57 | 65..=90 | 97..=122 => {
      return Ok(
        char::from_u32(code).map(|letter| (letter.to_ascii_lowercase().to_string(), shifted)),
      );
    }
    _ => {}
  }

  let mapping = KEY_NAMES.iter().find(|(symbol, _)| *symbol == code);
  Ok(mapping.map(|(_, name)| (String::from(*name), shifted)))
}

const KEY_NAMES: &[(u32, &str)] = &[
  (0xff1b, "esc"),
  (0xff08, "backspace"),
  (0xff09, "tab"),
  (0xff0d, "ret"),
  (0xff8d, "ret"),
  (0xff14, "scroll_lock"),
  (0xff50, "home"),
  (0xff51, "left"),
  (0xff52, "up"),
  (0xff53, "right"),
  (0xff54, "down"),
  (0xff55, "pgup"),
  (0xff56, "pgdn"),
  (0xff57, "end"),
  (0xff63, "insert"),
  (0xffff, "delete"),
  (0xffab, "equal"),
  (43, "equal"),
  (61, "equal"),
  (0xffaa, "8"),
  (42, "8"),
  (0xffad, "minus"),
  (45, "minus"),
  (0xffaf, "slash"),
  (47, "slash"),
  (96, "grave_accent"),
  (32, "spc"),
  (46, "dot"),
];

pub(super) mod latency;

fn viewer_delay() -> std::result::Result<Duration, Never> {
  let Ok(root) = LocalPlaces::run(Base::Configuration.ours());
  let Ok(setting) = match root {
    Some(folder) => {
      let Ok(profile) = LocalFiles::run(input::INPUT.selected(&folder, &[Field::Delay]));
      profile.viewer_delay()
    }
    None => Ok(ViewerDelay::default()),
  };
  let Ok(ms) = setting.milliseconds();
  Ok(Duration::from_millis(ms))
}

#[doc = "QEMU migrates the sealed display region with the rest of a prepared machine."]
pub(super) fn surface(command: &mut Command) -> Result<File> {
  let memory =
    console_operating_system_descriptors::memory::fixed_size("consoleos-pixels", 4_194_304)?;
  let shared = memory.try_clone()?;
  let fd = BoundToParent::inherit(command, shared)?;
  let file = File::from(memory);
  Effect::run(filesystem::write_all_at(0, b"COS1"), &mut &file)?;
  Effect::run(
    filesystem::write_all_at(viewer_input::REQUEST, &viewer_input::VERSION.to_le_bytes()),
    &mut &file,
  )?;
  command.args([
    "-object",
    &format!("memory-backend-file,id=surface,size=4M,mem-path=/proc/self/fd/{fd},share=on"),
    "-device",
    "ivshmem-plain,memdev=surface,addr=0e.0,master=on",
  ]);
  Ok(file)
}

const BGRX_BYTES: u64 = 1280 * 800 * 4;

fn snapshot(viewer: &mut Command) -> Result<File> {
  use std::os::fd::OwnedFd;
  let memory = console_operating_system_descriptors::memory::fixed_size(
    "consoleos-presentation",
    BGRX_BYTES,
  )?;
  let path = console_operating_system::files::transactions::descriptor_path(&memory)?;
  let reader = LocalFiles::run(filesystem::open_read_only(path))?;
  let fd = BoundToParent::inherit(viewer, OwnedFd::from(reader))?;
  viewer.args(["--snapshot", &fd.to_string()]);
  Ok(File::from(memory))
}

#[derive(Clone, Copy)]
enum Delivery<'a> {
  Inline,
  Shared(&'a File),
  Bands(&'a File),
}

#[derive(Debug, PartialEq, Eq)]
enum Snapshot {
  Stale,
  Current,
}

fn publish_frame(out: &mut impl Write, snapshot: Delivery<'_>, frame: &[u8]) -> Result<Snapshot> {
  let Ok(length) = fixed_index(frame.len());
  publish_span(snapshot, frame, 0..length).run(out)
}

#[must_use]
fn publish_span<W: Write>(
  snapshot: Delivery<'_>,
  frame: &[u8],
  range: Range<u64>,
) -> impl Effect<Snapshot, Failure, W> {
  move |out: &mut W| -> Result<Snapshot> {
    let Ok(length) = fixed_index(frame.len());

    match (length, snapshot) {
      (BGRX_BYTES, Delivery::Shared(file) | Delivery::Bands(file)) => {
        write_snapshot(file, frame, range.clone())?;
        notify(out, snapshot, range)?;
        Ok(Snapshot::Current)
      }
      (_, _) => {
        inline(out, frame, length)?;
        Ok(Snapshot::Stale)
      }
    }
  }
}

fn inline(out: &mut impl Write, frame: &[u8], length: u64) -> io::Result<()> {
  let tag = match length {
    BGRX_BYTES => b"B",
    _ => b"F",
  };
  out.write_all(tag)?;
  out.write_all(frame)
}

fn write_snapshot(mut file: &File, frame: &[u8], range: Range<u64>) -> Result<()> {
  let start = range.start;
  let Ok(span) = indices(range);
  let bytes = frame.get(span).ok_or("invalid snapshot range")?;
  Effect::run(filesystem::write_all_at(start, bytes), &mut file)?;
  Ok(())
}

fn notify(out: &mut impl Write, delivery: Delivery<'_>, range: Range<u64>) -> Result<()> {
  match (
    delivery,
    range.start,
    range.end,
    range.start.cmp(&range.end),
  ) {
    (Delivery::Bands(_), 0, BGRX_BYTES, _) => out.write_all(b"S")?,
    (Delivery::Bands(_), start, limit, Ordering::Less) => return notify_band(out, start..limit),
    _ => out.write_all(b"S")?,
  }

  Ok(())
}

fn notify_band(out: &mut impl Write, range: Range<u64>) -> Result<()> {
  const STRIDE: u64 = 1280 * 4;
  let first = u16::try_from(range.start.div_euclid(STRIDE))?;
  let end = u16::try_from(range.end.div_ceil(STRIDE))?;
  let [a, b] = first.to_le_bytes();
  let [c, d] = end.to_le_bytes();
  out.write_all(&[b'D', a, b, c, d])?;
  Ok(())
}

fn delivery<'a>(parts: &[&str], snapshot: &'a File) -> std::result::Result<Delivery<'a>, Never> {
  Ok(match parts {
    ["frame", "bands"] => Delivery::Bands(snapshot),
    ["frame", "shared"] => Delivery::Shared(snapshot),
    _ => Delivery::Inline,
  })
}

struct Capture {
  shared: File,
  framebuffer: File,
  filename: String,
}

impl Capture {
  fn attach(command: &mut Command) -> Result<Self> {
    let surface = surface(command)?;
    let memory = console_operating_system_descriptors::memory::anonymous("consoleos-display")?;
    let shared = memory.try_clone()?;
    let fd = BoundToParent::inherit(command, shared)?;
    let filename = format!("/proc/self/fd/{fd}");
    Ok(Self {
      shared: surface,
      framebuffer: File::from(memory),
      filename,
    })
  }

  fn display(
    self,
    monitor: Monitor,
    lan: Ethernet<'_>,
  ) -> std::result::Result<Display<'_>, Never> {
    let Ok(now) = SystemMonotonicClock::observe();
    let Ok(input_delay) = viewer_delay();
    Ok(Display {
      input_delay,
      monitor,
      lan,
      pointer: Pointer::Released,
      transport: Transport::Negotiating,
      last_key: None,
      capture: self,
      last: Vec::new(),
      generation: None,
      seat_epoch: 0,
      visibility: privacy::Visibility::default(),
      snapshot: Snapshot::Stale,
      incoming: vec![0; 3_072_000],
      last_change: now,
      schedule: Schedule::Ready,
    })
  }
}

enum Frame {
  Drawing,
  Unchanged,
  Updated,
}

#[derive(Debug, PartialEq, Eq)]
enum Schedule {
  Ready,
  Idle(Instant),
  Input(Instant),
}

impl Schedule {
  #[doc = "Wake an idle display on input and preserve the first deadline in a burst."]
  fn press(&mut self, deadline: Instant) -> std::result::Result<(), Never> {
    let first = match self {
      Self::Ready | Self::Idle(_) => deadline,
      Self::Input(previous) => deadline.min(*previous),
    };
    *self = Self::Input(first);
    Ok(())
  }

  fn advance(&mut self, now: Instant) -> std::result::Result<(), Never> {
    let deadline = match self {
      Self::Ready => return Ok(()),
      Self::Idle(at) | Self::Input(at) => *at,
    };

    match now.cmp(&deadline) {
      Ordering::Less => {}
      Ordering::Equal | Ordering::Greater => *self = Self::Ready,
    }

    Ok(())
  }
}

fn control_word(mut shared: &File, offset: u64) -> Result<u32> {
  let mut bytes = [0; 4];
  Effect::run(filesystem::read_exact_at(offset, &mut bytes), &mut shared)?;
  Ok(u32::from_le_bytes(bytes))
}

fn damage(
  previous: Option<u32>,
  current: u32,
  tag: &[u8; 4],
  pixels: Range<u32>,
) -> std::result::Result<Range<u64>, Never> {
  let last = match (tag, previous) {
    (b"SPAN", Some(last)) => last,
    _ => return Ok(0..BGRX_BYTES),
  };

  match current.wrapping_sub(last) {
    0 => return Ok(0..0),
    2 => return pixel_bytes(pixels),
    _ => {}
  }

  Ok(0..BGRX_BYTES)
}

fn pixel_bytes(pixels: Range<u32>) -> std::result::Result<Range<u64>, Never> {
  match (pixels.start.cmp(&pixels.end), pixels.end) {
    (Ordering::Less | Ordering::Equal, ..=1_024_000) => Ok(
      u64::from(pixels.start).within_limits_multiply(4)
        ..u64::from(pixels.end).within_limits_multiply(4),
    ),
    _ => Ok(0..BGRX_BYTES),
  }
}

struct Display<'a> {
  input_delay: Duration,
  monitor: Monitor,
  lan: Ethernet<'a>,
  pointer: Pointer,
  transport: Transport,
  last_key: Option<Instant>,
  capture: Capture,
  last: Vec<u8>,
  generation: Option<u32>,
  seat_epoch: u32,
  visibility: privacy::Visibility,
  snapshot: Snapshot,
  incoming: Vec<u8>,
  last_change: Instant,
  schedule: Schedule,
}

impl Display<'_> {
  fn press(&mut self, input: Key) -> Result<()> {
    let Ok(mapped) = key(input.code);
    let (name, shifted) = match mapped {
      Some(keypress) => keypress,
      None => return Ok(()),
    };

    self.shortcut(input.modifiers, &name, shifted)
  }

  fn shortcut(&mut self, modifiers: u32, name: &str, shifted: KeyShift) -> Result<()> {
    match (modifiers, name, &mut self.lan) {
      (2.., _, _) => return Ok(()),
      (1, "f9", _) => return self.monitor.execute("system_powerdown", json!({})),
      (1, "f6", Ethernet::Adapter { connected, .. }) => {
        *connected = !*connected;
        println!("Test Ethernet connected {connected}");
        return self
          .monitor
          .execute("set_link", json!({"name":"adapter","up":*connected}));
      }
      (0, "f6", Ethernet::Adapter { work, .. }) => {
        let dir = *work;
        return self.refresh_network(dir, name, shifted);
      }
      _ => {}
    }

    self.send_key(name, shifted)
  }

  fn refresh_network(&mut self, work: &Path, name: &str, shifted: KeyShift) -> Result<()> {
    let mut token = [0; 4];
    SystemRandomness.fill(&mut token)?;
    LocalFiles::run(publish(&work.join("lan/fresh.bin"), &token))?;
    self.send_key(name, shifted)
  }

  fn send_key(&mut self, name: &str, shifted: KeyShift) -> Result<()> {
    match &mut self.transport {
      Transport::Usb | Transport::Negotiating => return self.usb_key(name, shifted),
      Transport::Shared(cursor) => {
        let usage = transport::usage(name)?;
        transport::send(
          cursor,
          &self.capture.shared,
          viewer_input::Event::Key {
            usage,
            shift: shifted,
          },
        )
      }
    }
  }

  fn usb_key(&mut self, name: &str, shifted: KeyShift) -> Result<()> {
    match self.last_key {
      Some(previous) => {
        let Ok(()) = separate(previous, Duration::from_millis(36));
      }
      None => {}
    }

    match shifted {
      KeyShift::Held => self.monitor.send_keys(&["shift", name]),
      KeyShift::Clear => self.monitor.send_keys(&[name]),
    }?;

    let Ok(sent) = SystemMonotonicClock::observe();
    self.last_key = Some(sent);
    Ok(())
  }

  fn pointer(&mut self, event: &str, args: &[&str]) -> Result<()> {
    match &mut self.transport {
      Transport::Usb | Transport::Negotiating => self.usb_pointer(event, args),
      Transport::Shared(cursor) => {
        let contact = self.pointer.contact(event, args)?;
        self.pointer.submit(cursor, &self.capture.shared, contact)
      }
    }
  }

  fn usb_pointer(&mut self, event: &str, args: &[&str]) -> Result<()> {
    match (event, &self.pointer) {
      (_, Pointer::Queued(..)) => {
        return Err(Failure::from("input transport changed during drag"));
      }
      ("up", Pointer::Dragging(started)) => {
        let Ok(()) = separate(*started, Duration::from_millis(12));
      }
      ("down", _) | (_, Pointer::Dragging(_)) => {}
      (_, Pointer::Released) => return Ok(()),
    }

    let mut events = Vec::new();
    coordinates(&mut events, event, args)?;
    self.send_pointer(event, events)
  }

  fn send_pointer(&mut self, event: &str, mut events: Vec<serde_json::Value>) -> Result<()> {
    match event {
      "move" => {}
      action => {
        let down = action == "down";
        self.pointer = match action {
          "down" => {
            let Ok(now) = SystemMonotonicClock::observe();
            Pointer::Dragging(now)
          }
          _ => Pointer::Released,
        };
        events.push(json!({"type":"btn","data":{"button":"left","down":down}}));
      }
    }

    self
      .monitor
      .execute("input-send-event", json!({"events":events}))
  }

  fn pixels(&mut self) -> Result<Option<Range<u64>>> {
    let before = control_word(&self.capture.shared, 8)?;

    match before & 1 {
      0 => {}
      _ => return Ok(None),
    }

    let mut header = [0; 28];
    Effect::run(
      filesystem::read_exact_at(4, &mut header),
      &mut &self.capture.shared,
    )?;
    let (fields, _) = header.as_chunks::<4>();
    let [format, sequence_bytes, tag, first, end, request, accept] = fields
      .first_chunk::<7>()
      .ok_or("invalid framebuffer header")?;

    self.shared_pixels(
      before,
      [
        *format,
        *sequence_bytes,
        *tag,
        *first,
        *end,
        *request,
        *accept,
      ],
    )
  }

  fn shared_pixels(
    &mut self,
    before: u32,
    [format, sequence_bytes, tag, first, end, request, accept]: [[u8; 4]; 7],
  ) -> Result<Option<Range<u64>>> {
    match (&format, before.cmp(&u32::from_le_bytes(sequence_bytes))) {
      (b"BGRX", Ordering::Equal) => {}
      (b"BGRX", _) => return Ok(None),
      _ => return self.legacy_pixels(),
    }

    let Ok(range) = damage(
      self.generation,
      before,
      &tag,
      u32::from_le_bytes(first)..u32::from_le_bytes(end),
    );
    self.read_span(range.clone())?;
    self.validate_pixels(before, range, (request, accept))
  }

  fn read_span(&mut self, range: Range<u64>) -> Result<()> {
    self.incoming.resize(4_096_000, 0);

    match range.start.cmp(&range.end) {
      Ordering::Equal | Ordering::Greater => return Ok(()),
      Ordering::Less => {}
    }

    let start = 4096_u64.checked_add(range.start).ok_or("invalid offset")?;
    let Ok(span) = indices(range);
    let into = self.incoming.get_mut(span).ok_or("invalid frame extent")?;
    Effect::run(
      filesystem::read_exact_at(start, into),
      &mut &self.capture.shared,
    )?;
    Ok(())
  }

  fn validate_pixels(
    &mut self,
    before: u32,
    range: Range<u64>,
    (request, accept): ([u8; 4], [u8; 4]),
  ) -> Result<Option<Range<u64>>> {
    let sequence = control_word(&self.capture.shared, 8)?;

    match sequence.cmp(&before) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => return Ok(None),
    }

    self.negotiate_input((request, accept))?;
    self.generation = Some(before);
    Ok(Some(range))
  }

  fn negotiate_input(&mut self, (request, accept): ([u8; 4], [u8; 4])) -> Result<()> {
    let negotiation = match self.pointer {
      Pointer::Dragging(_) => transport::Request::PinUsb,
      Pointer::Released | Pointer::Queued(..) => transport::Request::Frame {
        request: u32::from_le_bytes(request),
        accept: u32::from_le_bytes(accept),
      },
    };
    self.transport.negotiate(negotiation)
  }

  fn legacy_pixels(&mut self) -> Result<Option<Range<u64>>> {
    match fixed_index(self.last.len()) {
      Ok(BGRX_BYTES) => return Err(Failure::from("guest withdrew shared framebuffer")),
      Ok(_) => {}
    }

    self.incoming.resize(3_072_000, 0);
    const HEADER: &[u8; 16] = b"P6\n1280 800\n255\n";
    self.monitor.execute(
      "screendump",
      json!({"filename":self.capture.filename,"device":"internal"}),
    )?;
    let mut header = [0; 16];
    Effect::run(
      filesystem::read_exact_at(0, &mut header),
      &mut &self.capture.framebuffer,
    )?;
    self.read_legacy(&header, HEADER)
  }

  fn read_legacy(
    &mut self,
    header: &[u8; 16],
    expected: &[u8; 16],
  ) -> Result<Option<Range<u64>>> {
    let pixels = &mut self.incoming;

    match Equality::from(header == expected) {
      Equality::Equal => {
        let info = Effect::run(filesystem::file_metadata(), &mut &self.capture.framebuffer)?;
        let Ok(offset) = fixed_index(header.len());
        let Ok(length) = fixed_index(pixels.len());
        (info.len().checked_sub(offset) == Some(length))
          .then_some(())
          .ok_or("truncated frame")?;
        Effect::run(
          filesystem::read_exact_at(offset, pixels),
          &mut &self.capture.framebuffer,
        )?;
      }
      Equality::Unequal => pixels.fill(0),
    }

    let Ok(length) = fixed_index(self.incoming.len());
    Ok(Some(0..length))
  }

  fn conceal(&mut self, out: &mut impl Write, snapshot: Delivery<'_>) -> Result<Frame> {
    self.last.fill(0);
    self.incoming.fill(0);
    self.generation = None;
    self.snapshot = Snapshot::Stale;
    self.schedule = Schedule::Ready;

    match self.last.as_slice() {
      [] => out.write_all(b"=")?,
      frame => {
        publish_frame(out, snapshot, frame)?;
      }
    }

    Ok(Frame::Drawing)
  }

  fn frame(&mut self, out: &mut impl Write, snapshot: Delivery<'_>) -> Result<Frame> {
    let Ok(now) = SystemMonotonicClock::observe();
    let epoch = control_word(&self.capture.shared, VIEWER_SEAT_EPOCH)?;

    let Ok(boundary) = self.boundary(epoch);

    match boundary {
      Some(privacy::Clear) => return self.conceal(out, snapshot),
      None => {}
    }

    self.capture_due(out, snapshot, (now, epoch))
  }

  fn boundary(&mut self, epoch: u32) -> std::result::Result<Option<privacy::Clear>, Never> {
    match self.seat_epoch.cmp(&epoch) {
      Ordering::Equal => Ok(None),
      Ordering::Less | Ordering::Greater => {
        self.seat_epoch = epoch;
        self.visibility.observe(privacy::Request::Boundary)
      }
    }
  }

  fn capture_due(
    &mut self,
    out: &mut impl Write,
    snapshot: Delivery<'_>,
    (now, epoch): (Instant, u32),
  ) -> Result<Frame> {
    let Ok(()) = self.schedule.advance(now);

    match self.schedule {
      Schedule::Ready => self.capture_ready(out, snapshot, (now, epoch)),
      Schedule::Input(_) | Schedule::Idle(_) => {
        out.write_all(b"=")?;
        Ok(Frame::Unchanged)
      }
    }
  }

  fn capture_ready(
    &mut self,
    out: &mut impl Write,
    snapshot: Delivery<'_>,
    (now, epoch): (Instant, u32),
  ) -> Result<Frame> {
    let pixels = self.pixels()?;

    match pixels {
      Some(range) => self.stable(out, snapshot, (now, epoch), range),
      None => self.busy(out, snapshot, now),
    }
  }

  fn busy(
    &mut self,
    out: &mut impl Write,
    snapshot: Delivery<'_>,
    now: Instant,
  ) -> Result<Frame> {
    let Ok(clear) = self.visibility.observe(privacy::Request::Busy(now));

    match clear {
      Some(privacy::Clear) => self.conceal(out, snapshot),
      None => {
        out.write_all(b"=")?;
        Ok(Frame::Drawing)
      }
    }
  }

  fn stable(
    &mut self,
    out: &mut impl Write,
    snapshot: Delivery<'_>,
    (now, epoch): (Instant, u32),
    range: Range<u64>,
  ) -> Result<Frame> {
    let after = control_word(&self.capture.shared, VIEWER_SEAT_EPOCH)?;

    match after.cmp(&epoch) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        let Ok(_already_concealing) = self.boundary(after);
        return self.conceal(out, snapshot);
      }
    }

    let Ok(_visible) = self.visibility.observe(privacy::Request::Stable);
    self.present(out, snapshot, now, range)
  }

  fn present(
    &mut self,
    out: &mut impl Write,
    snapshot: Delivery<'_>,
    now: Instant,
    range: Range<u64>,
  ) -> Result<Frame> {
    let Ok(span) = indices(range.clone());
    let same_size = Equality::from(self.last.len() == self.incoming.len());
    let same_pixels = Equality::from(self.last.get(span.clone()) == self.incoming.get(span));

    match (same_size, same_pixels) {
      (Equality::Equal, Equality::Equal) => self.unchanged(out, now),
      (Equality::Unequal, _) | (_, Equality::Unequal) => self.changed(out, snapshot, now, range),
    }
  }

  fn unchanged(&mut self, out: &mut impl Write, now: Instant) -> Result<Frame> {
    let Ok(idle) = SystemMonotonicClock::elapsed_since(self.last_change);

    match idle.cmp(&Duration::from_secs(1)) {
      std::cmp::Ordering::Greater => {
        let next = now
          .checked_add(Duration::from_millis(750))
          .ok_or("frame deadline overflow")?;
        self.schedule = Schedule::Idle(next);
      }
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    }

    out.write_all(b"=")?;
    Ok(Frame::Unchanged)
  }

  fn changed(
    &mut self,
    out: &mut impl Write,
    snapshot: Delivery<'_>,
    now: Instant,
    range: Range<u64>,
  ) -> Result<Frame> {
    self.last_change = now;
    let Ok(length) = fixed_index(self.incoming.len());

    self.retain_range(&range, length)?;

    let upload = match self.snapshot {
      Snapshot::Current => range,
      Snapshot::Stale => 0..length,
    };
    self.snapshot = Snapshot::Stale;
    let published = publish_span(snapshot, &self.last, upload).run(out)?;
    self.snapshot = published;
    Ok(Frame::Updated)
  }

  fn retain_range(&mut self, range: &Range<u64>, length: u64) -> Result<()> {
    match Equality::from(*range == (0..length)) {
      Equality::Equal => {
        std::mem::swap(&mut self.last, &mut self.incoming);
        self.incoming.resize(self.last.len(), 0);
      }
      Equality::Unequal => {
        let Ok(span) = indices(range.clone());
        let patch = self
          .incoming
          .get(span.clone())
          .ok_or("invalid incoming span")?;
        let target = self.last.get_mut(span).ok_or("invalid previous span")?;

        #[cfg_attr(
          dylint_lib = "explicit056_no_hidden_panic_api",
          expect(
            explicit056_no_hidden_panic_api,
            reason = "both slices were obtained with the same checked byte range"
          )
        )]
        target.copy_from_slice(patch);
      }
    }

    Ok(())
  }

  fn serve(
    &mut self,
    viewer: &mut BoundToParent,
    snapshot: &File,
    exited: BorrowedFd<'_>,
  ) -> Result<events::Closed> {
    let Ok(events) = viewer.take_stdout();
    let Ok(out) = viewer.take_stdin();
    let mut display_input = out.ok_or("no display input")?;

    let output = events.ok_or("no display output")?;
    let Ok(mut checked) = SystemMonotonicClock::observe();

    events::relay(output, exited, |message| {
      let parts = message.split_whitespace().collect::<Vec<_>>();
      self.respond(&parts, &mut display_input, snapshot, &mut checked)
    })
  }

  fn respond(
    &mut self,
    parts: &[&str],
    display_input: &mut impl Write,
    snapshot: &File,
    checked: &mut Instant,
  ) -> Result<()> {
    match parts {
      ["frame"] | ["frame", "shared" | "bands"] => {
        let Ok(shared) = delivery(parts, snapshot);
        self.frame(display_input, shared)?;
        display_input.flush()?;
        let Ok(()) = self.refresh_delay(checked);
      }
      input => self.input(input)?,
    }

    Ok(())
  }

  fn refresh_delay(&mut self, checked: &mut Instant) -> std::result::Result<(), Never> {
    let Ok(now) = SystemMonotonicClock::observe();
    let interval = now.time_since_or_zero(*checked);
    let idle = now.time_since_or_zero(self.last_change);

    match (interval.as_secs(), idle.as_millis()) {
      (1.., 100..) => {
        let Ok(delay) = viewer_delay();
        self.input_delay = delay;
        *checked = now;
      }
      _ => {}
    }

    Ok(())
  }

  fn schedule_press(&mut self, changed: Instant) -> Result<()> {
    let deadline = changed
      .checked_add(self.input_delay)
      .ok_or("frame deadline overflow")?;
    let Ok(()) = self.schedule.press(deadline);
    self.last_change = changed;
    Ok(())
  }

  fn input(&mut self, parts: &[&str]) -> Result<()> {
    let Ok(changed) = SystemMonotonicClock::observe();

    match (parts, &self.pointer) {
      (["move", ..], Pointer::Released) => return Ok(()),
      (["key" | "down", ..], _) => self.schedule_press(changed)?,
      _ => self.last_change = changed,
    }

    self.deliver_input(parts)
  }

  fn deliver_input(&mut self, parts: &[&str]) -> Result<()> {
    match parts {
      ["key", raw, flags] => {
        let code = raw.parse()?;
        let modifiers = flags.parse()?;
        self.press(Key { code, modifiers })
      }
      [event @ ("up" | "down" | "move"), args @ ..] => self.pointer(event, args),
      _ => Err(Failure::from("invalid display event")),
    }
  }
}

pub(super) fn viewer(mode: Viewer) -> Result<PathBuf> {
  let target = "target/consoleos/vm/cargo";
  let binary = Path::new(target).join("release/examples/guest-display");

  match mode {
    Viewer::Installed | Viewer::Reuse => ensure_viewer(&binary, target),
    Viewer::Build => build_viewer(target),
  }?;

  Ok(binary)
}

fn ensure_viewer(binary: &Path, target: &str) -> Result<()> {
  let existing = entry(binary)?;

  match existing {
    Entry::Present(info) => match Equality::from(info.is_file()) {
      Equality::Equal => Ok(()),
      Equality::Unequal => build_viewer(target),
    },
    Entry::Missing => build_viewer(target),
  }
}

fn build_viewer(target: &str) -> Result<()> {
  let Ok(mut cargo) = Program::Cargo.command();
  checked(cargo.args([
    "build",
    "--locked",
    "--release",
    "--quiet",
    "-p",
    "console-draw-surface",
    "--example",
    "guest-display",
    "--target-dir",
    target,
  ]))?;
  Ok(())
}

fn ethernet<'a>(mode: Viewer, work: &'a Path, command: &mut Command) -> Result<Ethernet<'a>> {
  Ok(match mode {
    Viewer::Installed => {
      println!("Shift+F6 toggles isolated Ethernet. Shift+F9 presses the power button.");
      workspace::network(work, command)?;
      Ethernet::Adapter {
        work,
        connected: true,
      }
    }
    Viewer::Build | Viewer::Reuse => Ethernet::Offline,
  })
}

enum GuestStart {
  Restore,
  Boot,
}

pub(super) fn show(mut command: Command, work: &Path, mode: Viewer) -> Result<()> {
  let binary = viewer(mode)?;
  let Ok(()) = scheduling::interactive();
  let Ok(viewer) = command_for(binary);
  let lan = ethernet(mode, work, &mut command)?;
  let start = command
    .get_args()
    .find(|arg| *arg == "-incoming")
    .map_or(GuestStart::Boot, |_| GuestStart::Restore);
  let capture = Capture::attach(&mut command)?;
  let (window, pixels) = start_viewer(viewer)?;
  resolver::with_guest(command, move |guest| {
    serve_guest(guest, window, (capture, lan), start, &pixels)
  })
}

fn start_viewer(mut viewer: Command) -> Result<(BoundToParent, File)> {
  let pixels = snapshot(&mut viewer)?;
  viewer.stdin(Stdio::piped()).stdout(Stdio::piped());
  let window = Effect::run(super::super::alongside(), &mut viewer)?;
  Ok((window, pixels))
}

fn serve_guest(
  guest: &mut BoundToParent,
  mut child: BoundToParent,
  (capture, lan): (Capture, Ethernet<'_>),
  start: GuestStart,
  pixels: &File,
) -> Result<()> {
  let mut monitor = Monitor::connect(guest)?;

  match start {
    GuestStart::Restore => vm::restore_window(&mut monitor)?,
    GuestStart::Boot => {}
  }

  let Ok(mut display) = capture.display(monitor, lan);
  let exited =
    console_operating_system::program_lifetime::LocalSignals::run(guest.exit_descriptor())?;
  let result = match display.serve(&mut child, pixels, exited.as_fd()) {
    Ok(events::Closed::Guest) => return vm::guest_status(guest),
    Ok(events::Closed::Viewer) => Ok(()),
    Err(fault) => Err(fault),
  };
  finish_viewer(&result, &mut child)?;
  finish_guest(guest, display, result)
}

fn finish_viewer(result: &Result<()>, child: &mut BoundToParent) -> Result<()> {
  match result {
    Ok(()) => {
      let exit = super::super::wait_for_exit(child)?;
      exit.success().then_some(()).ok_or("display failed")?;
    }
    Err(_display_failed) => {}
  }

  Ok(())
}

fn finish_guest(
  guest: &mut BoundToParent,
  mut display: Display<'_>,
  result: Result<()>,
) -> Result<()> {
  let shutdown = display.monitor.execute("quit", json!({}));
  let exit = super::super::wait_for_exit(guest)?;

  match exit.code() {
    Some(65) => Ok(()),
    Some(0) => result.and(shutdown),
    Some(_) | None => Err(Failure::from("guest display session failed")),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_lock_during_a_partial_draw_blanks_the_snapshot_before_capturing_again() -> Result<()> {
    let Ok(mut command) = Program::Cargo.command();
    let capture = Capture::attach(&mut command)?;
    let snapshot = snapshot(&mut command)?;
    let monitor = dummy_monitor()?;
    let Ok(mut display) = capture.display(monitor, Ethernet::Offline);
    let mut tag = Vec::new();
    load_initial(&mut display, &snapshot, &mut tag)?;
    lock_during_draw(&mut display, &snapshot, &mut tag)?;
    recover(&mut display, &snapshot, &mut tag)
  }

  fn dummy_monitor() -> Result<Monitor> {
    use console_core_processes::pipe::{LocalPipes, TimedPipe, TimedReadPipe};
    use console_operating_system_descriptors::memory::anonymous;

    let commands = anonymous("commands")?;
    let responses = anonymous("responses")?;
    let monitor = Monitor {
      commands: LocalPipes::run(TimedPipe::new(commands))?,
      output: LocalPipes::run(TimedReadPipe::new(responses))?,
      received: Vec::new(),
      session_deadline: None,
    };
    Ok(monitor)
  }

  fn load_initial(display: &mut Display<'_>, snapshot: &File, tag: &mut Vec<u8>) -> Result<()> {
    let write = |offset, bytes: &[u8]| {
      Effect::run(
        filesystem::write_all_at(offset, bytes),
        &mut &display.capture.shared,
      )
    };
    write(4, b"BGRX")?;
    write(8, &2_u32.to_le_bytes())?;
    write(12, b"SPAN")?;
    write(4096, &[41; 8])?;
    let initial = display.frame(tag, Delivery::Bands(snapshot))?;
    assert!(matches!(initial, Frame::Updated));
    assert_eq!(display.snapshot, Snapshot::Current);
    Ok(())
  }

  fn lock_during_draw(
    display: &mut Display<'_>,
    snapshot: &File,
    tag: &mut Vec<u8>,
  ) -> Result<()> {
    let write = |offset, bytes: &[u8]| {
      Effect::run(
        filesystem::write_all_at(offset, bytes),
        &mut &display.capture.shared,
      )
    };
    let Ok(now) = SystemMonotonicClock::observe();
    display.schedule = Schedule::Idle(now + Duration::from_secs(30));
    write(8, &3_u32.to_le_bytes())?;
    write(VIEWER_SEAT_EPOCH, &1_u32.to_le_bytes())?;
    let concealed = display.frame(tag, Delivery::Bands(snapshot))?;
    assert!(matches!(concealed, Frame::Drawing));
    assert_eq!(display.snapshot, Snapshot::Stale);
    let mut seen = [0; 8];
    Effect::run(filesystem::read_exact_at(0, &mut seen), &mut &*snapshot)?;
    assert_eq!(seen, [0; 8]);
    assert!(
      display
        .last
        .iter()
        .chain(&display.incoming)
        .all(|p| *p == 0)
    );
    Ok(())
  }

  fn recover(display: &mut Display<'_>, snapshot: &File, tag: &mut Vec<u8>) -> Result<()> {
    let write = |offset, bytes: &[u8]| {
      Effect::run(
        filesystem::write_all_at(offset, bytes),
        &mut &display.capture.shared,
      )
    };
    let mut seen = [0; 8];
    write(4096, &[19; 8])?;
    write(20, &1_u32.to_le_bytes())?;
    write(8, &4_u32.to_le_bytes())?;
    let restored = display.frame(tag, Delivery::Bands(snapshot))?;
    assert!(matches!(restored, Frame::Updated));
    assert_eq!(display.snapshot, Snapshot::Current);
    Effect::run(filesystem::read_exact_at(0, &mut seen), &mut &*snapshot)?;
    assert_eq!(seen, [19; 8]);
    assert_eq!(tag.as_slice(), b"SSS");
    Ok(())
  }

  #[test]
  fn shared_frames_notify_only_after_the_snapshot_is_readable() -> Result<()> {
    let Ok(mut command) = Program::Cargo.command();
    let file = snapshot(&mut command)?;
    let mut tag = Vec::new();
    let Ok(length) = index(BGRX_BYTES);
    let mut pixels = vec![45; length];
    let state = publish_frame(&mut tag, Delivery::Shared(&file), &pixels)?;
    assert_eq!(state, Snapshot::Current);
    assert_eq!(tag, b"S");
    pixels.fill(0);
    Effect::run(filesystem::read_exact_at(0, &mut pixels), &mut &file)?;
    assert!(pixels.iter().all(|pixel| *pixel == 45));
    tag.clear();
    let fallback = publish_frame(&mut tag, Delivery::Shared(&file), &[1, 2, 3])?;
    assert_eq!(fallback, Snapshot::Stale);
    assert_eq!(tag, b"F\x01\x02\x03");
    Ok(())
  }

  #[test]
  fn a_partial_upload_keeps_previously_published_pixels_outside_the_span() -> Result<()> {
    let Ok(mut command) = Program::Cargo.command();
    let file = snapshot(&mut command)?;
    let mut tag = Vec::new();
    let Ok(length) = index(BGRX_BYTES);
    let mut pixels = vec![45; length];
    publish_frame(&mut tag, Delivery::Shared(&file), &pixels)?;
    pixels.fill(17);
    let patch_upload = publish_span(Delivery::Shared(&file), &pixels, 4..8);
    assert_eq!(tag, b"S");
    let state = patch_upload.run(&mut tag)?;
    assert_eq!(state, Snapshot::Current);
    let mut patch = [0; 12];
    Effect::run(filesystem::read_exact_at(0, &mut patch), &mut &file)?;
    assert_eq!(tag, b"SS");
    assert_eq!(patch, [45, 45, 45, 45, 17, 17, 17, 17, 45, 45, 45, 45]);
    Ok(())
  }

  #[test]
  fn shared_band_notifications_round_outward_and_keep_full_refreshes_explicit() -> Result<()> {
    let Ok(mut command) = Program::Cargo.command();
    let file = snapshot(&mut command)?;
    let Ok(length) = index(BGRX_BYTES);
    let pixels = vec![45; length];
    let mut tag = Vec::new();

    for (span, expected) in [
      (0..BGRX_BYTES, b"S".as_slice()),
      (5116..5120, &[b'D', 0, 0, 1, 0]),
      (5116..5124, &[b'D', 0, 0, 2, 0]),
      (4_095_996..BGRX_BYTES, &[b'D', 31, 3, 32, 3]),
    ] {
      tag.clear();
      publish_span(Delivery::Bands(&file), &pixels, span).run(&mut tag)?;
      assert_eq!(tag, expected);
    }

    tag.clear();
    let invalid = publish_span(Delivery::Bands(&file), &pixels, 0..4_096_004);
    assert!(invalid.run(&mut tag).is_err());
    assert!(tag.is_empty());
    Ok(())
  }

  #[test]
  fn a_delta_requires_the_immediately_preceding_frame() -> Result<()> {
    for (previous, current, tag, span, expected) in [
      (None, 2, b"SPAN", 8..12, 0..BGRX_BYTES),
      (Some(2), 2, b"SPAN", 8..12, 0..0),
      (Some(2), 4, b"SPAN", 8..12, 32..48),
      (Some(2), 6, b"SPAN", 8..12, 0..BGRX_BYTES),
      (Some(2), 4, b"SPAN", 8..u32::MAX, 0..BGRX_BYTES),
      (Some(2), 4, b"NONE", 8..12, 0..BGRX_BYTES),
      (Some(u32::MAX.wrapping_sub(1)), 0, b"SPAN", 1..2, 4..8),
    ] {
      assert_eq!(damage(previous, current, tag, span), Ok(expected));
    }

    Ok(())
  }

  #[test]
  fn shorter_default_preserves_explicit_delays() {
    assert_eq!(ViewerDelay::default(), ViewerDelay::Immediate);
    assert_eq!(ViewerDelay::from_setting("bad"), Ok(ViewerDelay::Immediate));
    assert_eq!(ViewerDelay::from_setting("16\n"), Ok(ViewerDelay::Sixteen));

    for delay in ViewerDelay::OPTIONS {
      let Ok(ms) = delay.milliseconds();
      assert_eq!(ViewerDelay::from_setting(&ms.to_string()), Ok(delay));
    }
  }

  #[test]
  fn input_wakes_idle_and_a_burst_keeps_the_first_deadline() -> Result<()> {
    let Ok(now) = SystemMonotonicClock::observe();
    let first = now
      .checked_add(Duration::from_millis(4))
      .ok_or("deadline")?;
    let later = now
      .checked_add(Duration::from_millis(8))
      .ok_or("deadline")?;
    let mut schedule = Schedule::Idle(later);
    let Ok(()) = schedule.press(first);
    let Ok(()) = schedule.press(later);
    let Ok(()) = schedule.advance(now);
    assert_eq!(schedule, Schedule::Input(first));
    let Ok(()) = schedule.advance(first);
    assert_eq!(schedule, Schedule::Ready);
    Ok(())
  }

  #[test]
  fn translates_shifted_letters_keypad_and_function_keys() {
    assert_eq!(key(65), Ok(Some((String::from("a"), KeyShift::Held))));
    assert_eq!(key(0xffb9), Ok(Some((String::from("9"), KeyShift::Clear))));
    assert_eq!(
      key(0xffc9),
      Ok(Some((String::from("f12"), KeyShift::Clear)))
    );
    assert_eq!(key(0xffca), Ok(None));
  }
}
