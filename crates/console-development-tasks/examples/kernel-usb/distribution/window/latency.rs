//! Time full frames at capture, or through the real viewer's next frame request.
//! Record when the last changed frame arrived. Confirm the result after the
//! guest acknowledges the action so an intermediate clear cannot win the race.
//! A serial acknowledgement may arrive before the display publication.
//! Only sample the guest during a scripted run. Ignore local viewer input.
use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::ElapsedTime;
use console_operating_system_waiting::until_some_handed_result;

use super::*;

const LIMIT: Duration = Duration::from_millis(1);
const HOME: &str = "C: Calculator | Esc: Exit";
const EDITOR: &str = "Editor length 0";
const MENU: &str = "Launcher selection Editor. Arrows select. Enter opens.";
const KEYBOARD: &str = "Launcher selection Keyboard. Arrows select. Enter opens.";
const MOVE: &str = "Launcher selection Move. Arrows select. Enter opens.";

struct Launch(&'static str, &'static str, &'static str);

const STEPS: &[Launch] = &[
  Launch("Calculator", "key 99 0", "F: Change number format"),
  Launch("Home", "key 65307 0", HOME),
  Launch("Editor", "key 65470 0", EDITOR),
  Launch(
    "Write review",
    "down 20000 22100",
    "Allow Editor to write draft once? Y or N",
  ),
  Launch("Deny write", "down 20000 25000", "Write denied"),
  Launch("Reader", "key 65471 0", "Reader length 0"),
  Launch(
    "Read review",
    "down 12000 22100",
    "Allow Reader to read draft once? Y or N",
  ),
  Launch("Deny read", "down 20000 25000", "Reader access denied"),
  Launch(
    "Read review",
    "key 65472 0",
    "Allow Reader to read draft once? Y or N",
  ),
  Launch(
    "Read queued",
    "down 27800 25000",
    "Read queued. Enter delivers, X revokes",
  ),
  Launch("Revoke read", "down 20000 22100", "Reader grant revoked"),
  Launch("Home", "down 4000 3800", HOME),
  Launch("Calculator", "down 27800 15000", "F: Change number format"),
  Launch("Home", "down 4000 3800", HOME),
  Launch("Editor", "down 4500 15000", EDITOR),
  Launch("Reader", "down 4500 22100", "Reader length 0"),
  Launch("Home", "key 65307 0", HOME),
  Launch(
    "Browser",
    "key 65474 0",
    "Native browser opened the local HTML page",
  ),
  Launch("Home", "key 65307 0", HOME),
  Launch(
    "Browser",
    "down 20200 15000",
    "Native browser opened the local HTML page",
  ),
  Launch("Home", "key 65307 0", HOME),
  Launch(
    "Audio",
    "key 97 0",
    "Calibration 500 Hz paused. Idle sleep allowed",
  ),
  Launch("Home", "key 65307 0", HOME),
  Launch("Text size", "down 20200 21000", "Text 2x | Intensity 100%"),
  Launch("Intensity", "down 27800 21000", "Text 2x | Intensity 50%"),
  Launch("Text size", "down 20200 21000", "Text 1x | Intensity 50%"),
  Launch("Intensity", "down 27800 21000", "Text 1x | Intensity 100%"),
  Launch("Files", "down 4500 21000", "Directory ready"),
  Launch(
    "Calendar",
    "key 107 0",
    "K: Refresh | T: Set timer and alarm | D: Advance one day",
  ),
  Launch("Packages", "key 108 0", "I: Install Probe"),
  Launch("Controls", "key 96 0", MENU),
  Launch("Editor", "key 65293 0", EDITOR),
  Launch("Controls", "key 96 0", MENU),
  Launch("Select keyboard", "key 65363 0", KEYBOARD),
  Launch("Keyboard", "key 65293 0", "On-screen keyboard"),
  Launch("Editor", "key 65307 0", EDITOR),
  Launch("Controls", "key 96 0", MENU),
  Launch("Select keyboard", "key 65363 0", KEYBOARD),
  Launch("Select move", "key 65363 0", MOVE),
  Launch(
    "Move",
    "key 65293 0",
    "Drag from the left edge to the right workspace",
  ),
  Launch("Editor", "key 65307 0", EDITOR),
  Launch("Controls", "key 96 0", MENU),
  Launch("Select keyboard", "key 65363 0", KEYBOARD),
  Launch("Select move", "key 65363 0", MOVE),
  Launch(
    "Select game",
    "key 65363 0",
    "Launcher selection Game. Arrows select. Enter opens.",
  ),
  Launch(
    "Game Mode",
    "key 65293 0",
    "Game Mode input count 0. Esc returns",
  ),
  Launch("Editor", "key 65307 0", EDITOR),
  Launch("Home", "key 65307 0", HOME),
  Launch("Network", "down 4096 800", "Opened Network panel"),
  Launch("Home", "down 4096 800", "Panel dismissed"),
  Launch("Sound", "down 12288 800", "Opened Sound panel"),
  Launch("Home", "down 12288 800", "Panel dismissed"),
  Launch("Power", "down 20480 800", "Opened Power panel"),
  Launch("Home", "down 20480 800", "Panel dismissed"),
  Launch("Clock", "down 28672 800", "Opened Clock panel"),
  Launch("Home", "down 28672 800", "Panel dismissed"),
];

#[doc = "Wait for the secondary processor to preempt and resume the editor's worker before timing competing work."]
const START: &[Launch] = &[
  Launch("Editor", "key 65470 0", EDITOR),
  Launch("Edit draft", "key 120 0", "Editor length 1"),
  Launch(
    "Write review",
    "key 65473 0",
    "Allow Editor to write draft once? Y or N",
  ),
  Launch(
    "Start worker",
    "key 121 0",
    "Worker preempted and resumed while Editor waited",
  ),
];
const BUSY: &[Launch] = &[
  Launch("Type", "key 98 0", "Reader length 1"),
  Launch("Erase", "key 65288 0", "Reader length 0"),
  Launch(
    "Scroll down",
    "key 65364 0",
    "Page 2 - Each field keeps its own input",
  ),
  Launch(
    "Scroll up",
    "key 65362 0",
    "Page 1 - Local guide - use Down to read more",
  ),
  Launch("Home", "key 65307 0", HOME),
  Launch("Calculator", "key 99 0", "F: Change number format"),
  Launch("Home", "key 65307 0", HOME),
  Launch("Reader", "key 65471 0", "Reader length 0"),
];
const FINISH: &[Launch] = &[
  Launch(
    "Deliver receipt",
    "key 65470 0",
    "Saved revision 1 (Published)",
  ),
  Launch("Home", "key 65307 0", HOME),
];

const CALENDAR: &str = "K: Refresh | T: Set timer and alarm | D: Advance one day";
const STRESS: &[Launch] = &[
  Launch("Home", "key 65307 0", HOME),
  Launch("Install + Files", "install-files", "Directory ready"),
  Launch("Probe + Calendar", "launch-pair", CALENDAR),
  Launch("Update", "key 117 0", "P: Probe v2 | X: Close | R: Remove"),
  Launch("Close", "key 120 0", "Probe closed"),
  Launch("Uninstall", "key 114 0", "I: Install Probe"),
  Launch(
    "Browser",
    "key 65474 0",
    "Native browser opened the local HTML page",
  ),
  Launch("Home", "key 65307 0", HOME),
  Launch("Reader", "key 65471 0", "Reader length 0"),
];

fn workload(options: &[&str]) -> Result<Vec<(u32, &'static Launch)>> {
  let mut cases = Vec::new();

  match options {
    [] | ["--wayland"] => {
      for round in 1..=3 {
        cases.extend(STEPS.iter().map(|step| (round, step)));
      }
    }
    ["--guest-load"] | ["--wayland", "--guest-load"] | ["--guest-load", "--wayland"] => {
      let Ok(()) = busy_cases(&mut cases, &[]);
    }
    ["--stress"] | ["--wayland", "--stress"] | ["--stress", "--wayland"] => {
      let Ok(()) = busy_cases(&mut cases, STRESS);
    }
    _ => {
      return Err(Failure::from(
        "usage: launch-check [--usb] [--wayland] [--guest-load | --stress]",
      ));
    }
  }

  Ok(cases)
}

fn busy_cases(
  cases: &mut Vec<(u32, &'static Launch)>,
  extra: &'static [Launch],
) -> std::result::Result<(), Never> {
  cases.extend(START.iter().map(|step| (0, step)));

  for round in 1..=21 {
    cases.extend(BUSY.iter().chain(extra).map(|step| (round, step)));
  }

  cases.extend(FINISH.iter().map(|step| (22, step)));
  Ok(())
}

struct Window {
  _viewer: BoundToParent,
  pixels: File,
  stream: std::process::ChildStdin,
  requests: std::process::ChildStdout,
}

impl Window {
  fn open(binary: &Path) -> Result<Self> {
    let Ok(mut command) = command_for(binary);
    let pixels = snapshot(&mut command)?;
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut viewer = Effect::run(super::super::super::alongside(), &mut command)?;
    let Ok(output) = viewer.take_stdout();
    let Ok(input) = viewer.take_stdin();
    let stream = input.ok_or("missing viewer input")?;
    let requests = output.ok_or("missing viewer output")?;
    let window = Self {
      _viewer: viewer,
      pixels,
      stream,
      requests,
    };
    window.ready()?;
    Ok(window)
  }

  fn ready(&self) -> Result<()> {
    use console_operating_system::program_lifetime::TimedReader;
    use std::os::fd::AsFd;
    let descriptor = self.requests.as_fd().try_clone_to_owned()?;
    let reader = TimedReader::new(descriptor, Duration::from_secs(3))?;
    Self::wait_request(reader)
  }

  fn wait_request(reader: console_operating_system::program_lifetime::TimedReader) -> Result<()> {
    let Ok(lines) = console_core_bounded_reads::text_lines(io::BufReader::new(reader), 1024);

    for line in lines.take(4096) {
      let request = line?;

      match request.as_str() {
        "frame bands" => return Ok(()),
        "frame shared" | "frame" => return Err(Failure::from("rebuild the ConsoleOS viewer")),
        _ => {}
      }
    }

    Err(Failure::from("missing Wayland frame request"))
  }

  fn notify(&mut self, notice: io::Cursor<[u8; 5]>) -> Result<()> {
    let Ok(length) = index(notice.position());
    let bytes = notice
      .get_ref()
      .get(..length)
      .ok_or("invalid snapshot notice")?;
    self.stream.write_all(bytes)?;
    self.stream.flush()?;
    self.ready()?;
    Ok(())
  }

  fn submit(&mut self, frame: &[u8]) -> Result<()> {
    publish_frame(&mut self.stream, Delivery::Bands(&self.pixels), frame)?;
    self.stream.flush()?;
    self.ready()
  }
}

fn wait_for_frame<Subject>(
  subject: &mut Subject,
  deadline: Instant,
  interval: Duration,
  sample: impl Fn(&mut Subject) -> Result<Frame>,
  timeout: &'static str,
) -> Result<()> {
  let Ok(now) = SystemMonotonicClock::observe();
  let Ok(patience) =
    console_operating_system_waiting::Schedule::asking_every(deadline.time_since_or_zero(now), interval);
  let ready = LiveClock::run(until_some_handed_result(patience, subject, |driver| {
    let frame = sample(driver)?;
    Ok::<_, Failure>(match frame {
      Frame::Drawing => None,
      Frame::Unchanged | Frame::Updated => Some(()),
    })
  }))?;
  ready.ok_or_else(|| Failure::from(timeout))
}

pub(in super::super) fn run(image: &Path, arguments: &[&str]) -> Result<()> {
  let (transport, options) = match arguments {
    ["--usb", rest @ ..] => (InputPath::Usb, rest),
    _ => (InputPath::Shared, arguments),
  };
  let cases = workload(options)?;
  let binary = options
    .iter()
    .find(|option| **option == "--wayland")
    .map(|_| viewer(Viewer::Build))
    .transpose()?;
  let blank = disk::template(image)?;
  let pressure = options
    .iter()
    .find(|option| **option == "--stress")
    .map(|_| ());
  let session = Scenario {
    transport,
    binary,
    cases,
    pressure,
  };
  scratch(|work| session.start(work, &blank))
}

enum InputPath {
  Shared,
  Usb,
}

struct Scenario {
  transport: InputPath,
  binary: Option<PathBuf>,
  pressure: Option<()>,
  cases: Vec<(u32, &'static Launch)>,
}

impl Scenario {
  fn start(self, work: &Path, blank: &[u8]) -> Result<()> {
    let path = work.join("launch.img");
    disk::publish(&path, blank, &|_| {})?;
    let accel = vm::configured_accelerator()?;
    println!("ConsoleOS launch check under {accel}");
    let mut command = vm::installed(&path, vm::Serial::Log, accel)?;
    command.current_dir(work).args([
      "-audiodev",
      "none,id=pcm",
      "-device",
      "AC97,addr=0b.0,audiodev=pcm",
    ]);
    let Ok(()) = vm::headless(&mut command);
    let capture = Capture::attach(&mut command)?;
    let Ok(()) = scheduling::interactive();
    resolver::with_guest(command, |guest| self.connected(work, capture, guest))
  }

  fn connected(self, work: &Path, capture: Capture, guest: &mut BoundToParent) -> Result<()> {
    let monitor = Monitor::connect(guest)?;
    let Ok(mut display) = capture.display(monitor, Ethernet::Offline);

    display.select_input(&self.transport)?;
    let mut log = display.wait_ready(work, guest)?;
    display.check_input(&self.transport)?;
    let mut window = display.open_viewer(self.binary.as_deref())?;
    display.measure(self, guest, &mut log, &mut window)
  }
}

impl Display<'_> {
  fn select_input(&mut self, input: &InputPath) -> Result<()> {
    match input {
      InputPath::Usb => self.transport.negotiate(transport::Request::PinUsb),
      InputPath::Shared => Ok(()),
    }
  }

  fn wait_ready(
    &mut self,
    work: &Path,
    guest: &mut BoundToParent,
  ) -> Result<io::BufReader<File>> {
    println!("Viewer input delay {} ms", self.input_delay.as_millis());
    let file = LocalFiles::run(filesystem::open_read_only(work.join(vm::SERIAL)))?;
    let mut log = io::BufReader::new(file);
    let Ok(start) = SystemMonotonicClock::observe();
    let deadline = start
      .checked_add(Duration::from_secs(60))
      .ok_or("boot deadline overflow")?;
    vm::expect(
      &mut log,
      guest,
      "UI on CPU 0, background worker on CPU 1",
      deadline,
    )?;
    vm::expect(&mut log, guest, "USB tablet ready", deadline)?;
    self.initial_frame(deadline)?;
    Ok(log)
  }

  fn initial_frame(&mut self, deadline: Instant) -> Result<()> {
    wait_for_frame(
      self,
      deadline,
      Duration::from_micros(100),
      |driver| driver.frame(&mut io::sink(), Delivery::Inline),
      "initial frame never published",
    )?;
    (console_core_number_conversion::fixed_index(self.last.len()) == Ok(BGRX_BYTES))
      .then_some(())
      .ok_or("guest did not enable the shared framebuffer")?;

    Ok(())
  }

  fn check_input(&self, input: &InputPath) -> Result<()> {
    match (&self.transport, input) {
      (Transport::Shared(_), _) => println!("Shared input queue active"),
      (Transport::Usb, InputPath::Usb) => println!("USB comparison mode"),
      (Transport::Negotiating, _) | (Transport::Usb, InputPath::Shared) => {
        return Err(Failure::from("guest did not enable the input queue"));
      }
    }

    Ok(())
  }

  fn open_viewer(&self, binary: Option<&Path>) -> Result<Option<Window>> {
    let mut window = binary.map(Window::open).transpose()?;

    match &mut window {
      Some(viewer) => {
        viewer.submit(&self.last)?;
        println!("Timing through Wayland frame callbacks");
      }
      None => {}
    }

    Ok(window)
  }

  fn measure(
    &mut self,
    Scenario {
      cases, pressure, ..
    }: Scenario,
    guest: &mut BoundToParent,
    log: &mut io::BufReader<File>,
    window: &mut Option<Window>,
  ) -> Result<()> {
    let mut worst = Duration::ZERO;
    let mut samples = 0_u32;
    let mut misses = 0_u32;

    for (round, launch) in cases {
      let (input, time) = self.launch(launch, guest, log, window)?;

      samples = samples.within_limits_add(1);
      let status = match time.total.cmp(&LIMIT) {
        std::cmp::Ordering::Less => "",
        std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {
          misses = misses.within_limits_add(1);
          " MISS"
        }
      };
      println!(
        "{round} {:16} {:8.3} ms (input submission {:7.3} ms, final capture {:7.3} ms, viewer {:7.3} ms, first change {:7.3} ms){status}",
        launch.0,
        time.total.as_secs_f64() * 1000.0,
        input.as_secs_f64() * 1000.0,
        time.capture.as_secs_f64() * 1000.0,
        time.viewer.as_secs_f64() * 1000.0,
        time.first.as_secs_f64() * 1000.0,
      );
      worst = worst.max(time.total);

      self.apply_pressure((pressure, launch.0), guest, log)?;
    }

    println!("Slowest complete frame {worst:?}, {misses} of {samples} reached the 1 ms limit");
    check(worst)
  }
}

struct Timing {
  first: Duration,
  total: Duration,
  capture: Duration,
  viewer: Duration,
}

#[derive(Clone, Copy)]
struct Pair {
  keys: [&'static str; 2],
  receipt: &'static str,
}

impl Pair {
  fn for_input(parts: &[&str]) -> std::result::Result<Option<Self>, Never> {
    Ok(match parts {
      ["install-files"] => Some(Self {
        keys: ["i", "v"],
        receipt: "Package change durable",
      }),
      ["launch-pair"] => Some(Self {
        keys: ["p", "k"],
        receipt: "Probe running v1",
      }),
      _ => None,
    })
  }

  #[doc = "Submit both keys in one QMP transaction so the hold timer cannot serialize the launches."]
  fn send(self, monitor: &mut Monitor, edge: Edge) -> Result<()> {
    let down = matches!(edge, Edge::Press);
    let events = self.keys.map(|key| {
      json!({
        "type":"key", "data":{"key":{"type":"qcode","data":key},"down":down}
      })
    });
    monitor.execute("input-send-event", json!({"events":events}))
  }
}

enum Edge {
  Press,
  Release,
}

impl Display<'_> {
  fn apply_pressure(
    &mut self,
    mode: (Option<()>, &str),
    guest: &mut BoundToParent,
    log: &mut io::BufReader<File>,
  ) -> Result<()> {
    match mode {
      (Some(()), "Browser") => self.pressure(guest, log),
      _ => Ok(()),
    }
  }

  #[doc = "Verify replacement separately because the replacement renders identical pixels."]
  fn pressure(&mut self, guest: &mut BoundToParent, log: &mut io::BufReader<File>) -> Result<()> {
    log.seek(io::SeekFrom::End(0))?;
    self.input(&["key", "108", "0"])?;
    let Ok(start) = SystemMonotonicClock::observe();
    let deadline = start
      .checked_add(Duration::from_secs(3))
      .ok_or("recovery deadline overflow")?;
    vm::expect(log, guest, "Browser renderer allocation limited", deadline)?;
    vm::expect(
      log,
      guest,
      "Native browser replaced the faulted renderer",
      deadline,
    )?;
    let Ok(()) = separate(start, Duration::from_millis(36));
    Ok(())
  }

  fn launch(
    &mut self,
    launch: &Launch,
    guest: &mut BoundToParent,
    log: &mut io::BufReader<File>,
    window: &mut Option<Window>,
  ) -> Result<(Duration, Timing)> {
    let offset = log.seek(io::SeekFrom::End(0))?;
    let parts: Vec<_> = launch.1.split_whitespace().collect();
    let Ok(pair) = Pair::for_input(&parts);
    let (start, input) = self.submit_input(pair, &parts)?;
    let mut changed = self.monitor_frames(start, window)?;
    let deadline = self.acknowledge((start, launch), (pair, offset), guest, log)?;
    let time = self.final_frame((start, deadline), &mut changed, window, launch)?;
    self.release_pointer(&parts).map(|()| (input, time))
  }

  fn submit_input(&mut self, pair: Option<Pair>, parts: &[&str]) -> Result<(Instant, Duration)> {
    let Ok(start) = SystemMonotonicClock::observe();

    match pair {
      Some(keys) => {
        self.schedule_press(start)?;
        keys.send(&mut self.monitor, Edge::Press)?;
      }
      None => self.input(&parts)?,
    }

    let Ok(input) = SystemMonotonicClock::elapsed_since(start);
    Ok((start, input))
  }

  fn monitor_frames(
    &mut self,
    start: Instant,
    window: &mut Option<Window>,
  ) -> Result<Option<Timing>> {
    let mut changed = None;

    for _ in 0..300 {
      let _frame = self.sample(start, &mut changed, window)?;
      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);

      let pause = match elapsed.as_millis() {
        0..=1 => Duration::from_micros(100),
        2..=64 => Duration::from_millis(1),
        _ => break,
      };
      let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(pause));
    }

    Ok(changed)
  }

  fn acknowledge(
    &mut self,
    (start, launch): (Instant, &Launch),
    (pair, offset): (Option<Pair>, u64),
    guest: &mut BoundToParent,
    log: &mut io::BufReader<File>,
  ) -> Result<Instant> {
    let deadline = start
      .checked_add(Duration::from_secs(3))
      .ok_or("launch deadline overflow")?;
    vm::expect(log, guest, launch.2, deadline)?;

    match pair {
      None => {}
      Some(keys) => self.release_pair((keys, offset), deadline, guest, log)?,
    }

    Ok(deadline)
  }

  fn release_pair(
    &mut self,
    (keys, offset): (Pair, u64),
    deadline: Instant,
    guest: &mut BoundToParent,
    log: &mut io::BufReader<File>,
  ) -> Result<()> {
    keys.send(&mut self.monitor, Edge::Release)?;
    log.seek(io::SeekFrom::Start(offset))?;
    vm::expect(log, guest, keys.receipt, deadline)
  }

  fn final_frame(
    &mut self,
    (start, deadline): (Instant, Instant),
    changed: &mut Option<Timing>,
    window: &mut Option<Window>,
    launch: &Launch,
  ) -> Result<Timing> {
    wait_for_frame(
      &mut (&mut *self, &mut *changed, window),
      deadline,
      Duration::from_millis(1),
      |(display, timing, viewer)| display.sample(start, timing, viewer),
      "guest did not publish the final frame",
    )?;
    self
      .last
      .iter()
      .any(|byte| *byte != 0)
      .then_some(())
      .ok_or("blank VM frame")?;

    changed
      .take()
      .ok_or_else(|| Failure::from(format!("{} did not change the screen", launch.0)))
  }

  fn release_pointer(&mut self, parts: &[&str]) -> Result<()> {
    match parts {
      ["down", ..] => {
        self.input(&["up"])?;
        let Ok(()) =
          LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(20)));
      }
      _ => {}
    }

    Ok(())
  }

  fn sample(
    &mut self,
    start: Instant,
    changed: &mut Option<Timing>,
    window: &mut Option<Window>,
  ) -> Result<Frame> {
    let Ok(request) = SystemMonotonicClock::observe();
    let mut notice = io::Cursor::new([0_u8; 5]);
    let frame = match window {
      Some(viewer) => self.frame(&mut notice, Delivery::Bands(&viewer.pixels)),
      None => self.frame(&mut io::sink(), Delivery::Inline),
    }?;

    match frame {
      Frame::Updated => {
        Self::record((start, request), changed, window, notice).map(|()| Frame::Updated)
      }
      Frame::Drawing | Frame::Unchanged => Ok(frame),
    }
  }

  fn record(
    (start, request): (Instant, Instant),
    changed: &mut Option<Timing>,
    window: &mut Option<Window>,
    notice: io::Cursor<[u8; 5]>,
  ) -> Result<()> {
    let Ok(captured) = SystemMonotonicClock::observe();
    let now = match window {
      Some(viewer) => {
        viewer.notify(notice)?;
        let Ok(complete) = SystemMonotonicClock::observe();
        complete
      }
      None => captured,
    };
    let total = now.time_since_or_zero(start);
    let first = match changed {
      Some(earlier) => earlier.first,
      None => total,
    };
    *changed = Some(Timing {
      first,
      total,
      capture: captured.time_since_or_zero(request),
      viewer: now.time_since_or_zero(captured),
    });

    Ok(())
  }
}

fn check(worst: Duration) -> Result<()> {
  (worst < LIMIT)
    .then_some(())
    .ok_or_else(|| Failure::from("ConsoleOS launch reached or exceeded 1 ms"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_iteration::Reject;

  #[test]
  fn stress_exercises_both_launch_pairs_and_collects_the_pending_save() -> Result<()> {
    let cases = workload(&["--stress"])?;

    for chord in ["install-files", "launch-pair"] {
      assert_eq!(
        cases.iter().reject(|(_, action)| action.1 != chord).count(),
        21
      );
    }

    assert!(matches!(
      cases.as_slice(),
      [
        ..,
        (_, Launch("Deliver receipt", _, _)),
        (_, Launch("Home", _, _))
      ]
    ));
    assert!(workload(&["--stress", "--guest-load"]).is_err());
    Ok(())
  }

  #[test]
  fn one_millisecond_is_already_too_slow() {
    assert!(check(Duration::from_micros(999)).is_ok());
    assert!(check(Duration::from_millis(1)).is_err());
    assert!(check(Duration::from_micros(1_001)).is_err());
  }
}
