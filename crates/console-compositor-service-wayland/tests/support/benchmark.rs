//! Run the same public Wayland workload against any compatible compositor.

use super::{Client, Events, Failure, Result, Server, Window, desktop_shell};
use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::{Float, fitted, fixed_index, index};
use console_core_time::Duration;
use console_operating_system_linux::descriptor_wait::{LocalPolling, Polling, Wake};
use console_waiting::clock::{Clock, LiveClock, SystemMonotonicClock};
use console_wayland::client::protocol::{wl_buffer, wl_keyboard};
use console_wayland::client::{WEnum, backend::WaylandError};
use rustix::event::{PollFd, PollFlags};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

enum Display {
  External(PathBuf),
  Private(Server),
}

impl Display {
  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "BENCH_WAYLAND_SOCKET selects the benchmark server"
    )
  )]
  fn open() -> Result<Self> {
    Ok(match std::env::var_os("BENCH_WAYLAND_SOCKET") {
      Some(path) => Self::External(PathBuf::from(path)),
      None => {
        let server = Server::start()?;
        Self::Private(server)
      }
    })
  }

  fn path(&self) -> std::result::Result<&Path, Never> {
    Ok(match self {
      Self::External(path) => path,
      Self::Private(server) => &server.display,
    })
  }
}

enum Mode {
  Idle,
  Active(ActiveMode),
}

enum ActiveMode {
  Throughput,
  Paced(PacedMode),
  CaptureThroughput,
  Input,
}

enum PacedMode {
  Callbacks,
  Readback,
}

impl TryFrom<&str> for Mode {
  type Error = &'static str;

  fn try_from(value: &str) -> std::result::Result<Self, Self::Error> {
    Ok(match value {
      "idle" => Self::Idle,
      "throughput" => Self::Active(ActiveMode::Throughput),
      "paced" => Self::Active(ActiveMode::Paced(PacedMode::Callbacks)),
      "capture" => Self::Active(ActiveMode::Paced(PacedMode::Readback)),
      "capture-throughput" => Self::Active(ActiveMode::CaptureThroughput),
      "input" => Self::Active(ActiveMode::Input),
      _ => {
        return Err(
          "BENCH_WAYLAND_MODE must be idle, throughput, paced, capture, capture-throughput, or input",
        );
      }
    })
  }
}

#[test]
#[ignore = "opt-in workload for a dedicated Wayland session"]
#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "BENCH_WAYLAND_MODE and BENCH_COMPOSITOR_PID configure this benchmark"
  )
)]
fn compare_wayland_compositors() -> Result<()> {
  let display = Display::open()?;
  let Ok(path) = display.path();
  let mut client = Client::connect_to(path, 3)?;
  let pid = match std::env::var("BENCH_COMPOSITOR_PID") {
    Ok(value) => {
      let parsed = value.parse::<u32>()?;
      parsed
    }
    Err(std::env::VarError::NotPresent) => {
      let peer = rustix::net::sockopt::socket_peercred(&client._connection)?;
      peer.pid.as_raw_nonzero().get().unsigned_abs()
    }
    Err(fault) => return Err(Failure::from(fault)),
  };
  let process = PathBuf::from(format!("/proc/{pid}"));
  let name = match std::env::var("BENCH_WAYLAND_MODE") {
    Ok(name) => name,
    Err(_missing_or_unreadable) => String::from("throughput"),
  };
  println!("mode={name} compositor_pid={pid}");
  let mode = Mode::try_from(name.as_str())?;

  match mode {
    Mode::Idle => {
      let before = ProcessUsage::read(&process)?;
      let Ok(mut clock) = LiveClock::started();
      let Ok(()) = clock.pause(Duration::from_secs(3));
      let Ok(elapsed) = clock.elapsed();
      let after = ProcessUsage::read(&process)?;
      after.report(&before, elapsed, 0)
    }
    Mode::Active(workload) => {
      let mut benchmark = WindowBenchmark::open(&mut client, &process)?;

      match workload {
        ActiveMode::Throughput => benchmark.throughput(),
        ActiveMode::Paced(pacing) => benchmark.paced(pacing),
        ActiveMode::CaptureThroughput => benchmark.capture_throughput(),
        ActiveMode::Input => benchmark.input(),
      }
    }
  }
}

struct WindowBenchmark<'client> {
  client: &'client mut Client,
  process: &'client Path,
  window: Window,
  dark: wl_buffer::WlBuffer,
  light: wl_buffer::WlBuffer,
}

impl<'client> WindowBenchmark<'client> {
  fn open(client: &'client mut Client, process: &'client Path) -> Result<Self> {
    let window = client.configure_window("console-wayland-benchmark")?;
    let dark = client.color_buffer([0x22, 0x22, 0x22, 0xff])?;
    let light = client.color_buffer([0xdd, 0xdd, 0xdd, 0xff])?;
    let Ok(()) = commit(&window, &dark);
    client.roundtrip()?;

    Ok(Self {
      client,
      process,
      window,
      dark,
      light,
    })
  }

  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "BENCH_BATCH_SAMPLES sets the size of this workload"
    )
  )]
  fn throughput(&mut self) -> Result<()> {
    let batches = match std::env::var("BENCH_BATCH_SAMPLES") {
      Ok(value) => {
        let parsed = value.parse::<NonZeroU32>()?;
        parsed.get()
      }
      Err(std::env::VarError::NotPresent) => 512,
      Err(fault) => return Err(Failure::from(fault)),
    };

    for size in [1_u32, 16, 128] {
      let commits = size.checked_mul(batches).ok_or("commit count overflowed")?;

      for _ in 0..32 {
        self.send_batch(size)?;
      }

      let before = ProcessUsage::read(self.process)?;
      let Ok(started) = SystemMonotonicClock::observe();
      let mut samples = Vec::new();

      for _ in 0..batches {
        let Ok(sent) = SystemMonotonicClock::observe();
        self.send_batch(size)?;
        let Ok(latency) = SystemMonotonicClock::elapsed_since(sent);
        samples.push(latency);
      }

      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
      println!(
        "batch={size} commits/s={:.0}",
        f64::from(commits) / elapsed.as_secs_f64()
      );
      report("batch acknowledgment", &mut samples)?;
      let after = ProcessUsage::read(self.process)?;
      after.report(&before, elapsed, commits)?;
    }

    Ok(())
  }

  fn send_batch(&mut self, size: u32) -> Result<()> {
    for ordinal in 0..size {
      let Ok(buffer) = alternating_buffer(ordinal, [&self.dark, &self.light]);
      let Ok(()) = commit(&self.window, buffer);
    }

    self.client.roundtrip()
  }

  fn paced(&mut self, mode: PacedMode) -> Result<()> {
    let area = match mode {
      PacedMode::Callbacks => None,
      PacedMode::Readback => {
        let selected = capture_area()?;
        Some(selected)
      }
    };
    let before = ProcessUsage::read(self.process)?;
    let Ok(started_run) = SystemMonotonicClock::observe();
    let mut intervals = Vec::new();
    let mut latencies = Vec::new();
    let Ok(mut previous) = SystemMonotonicClock::observe();

    for tag in 1..=240 {
      let Ok(buffer) = alternating_buffer(tag, [&self.dark, &self.light]);
      let Ok(started) = SystemMonotonicClock::observe();
      frame(self.client, &self.window, buffer, tag)?;
      let Ok(delivered) = SystemMonotonicClock::observe();

      match tag {
        0..=16 => {}
        17.. => {
          intervals.push(delivered.duration_since(previous));
          latencies.push(delivered.duration_since(started));
        }
      }

      previous = delivered;

      match area {
        Some(selected) => {
          let _image = desktop_shell::capture_region(self.client, selected)?;
        }
        None => {}
      }
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started_run);
    let refresh_rate = nominal_refresh_rate()?;

    match refresh_rate {
      Some(rate) => {
        let threshold = Duration::try_from_secs_f64(1.5 / f64::from(rate.get()))?;
        let Ok(gaps) = fixed_index(intervals.iter().filter(|&&gap| gap > threshold).count());
        println!("callback_gaps_above_1_5_refresh_periods={gaps} nominal_refresh_hz={rate}");
      }
      None => {}
    }

    report("frame callback interval", &mut intervals)?;
    report("commit to frame callback", &mut latencies)?;
    let after = ProcessUsage::read(self.process)?;
    after.report(&before, elapsed, 240)
  }

  fn capture_throughput(&mut self) -> Result<()> {
    let area = capture_area()?;
    let _warmup = desktop_shell::capture_region(self.client, area)?;
    let before = ProcessUsage::read(self.process)?;
    let Ok(began) = SystemMonotonicClock::observe();
    let mut samples = Vec::new();
    let mut bytes = 0_u64;

    for ordinal in 0..64 {
      let Ok(started) = SystemMonotonicClock::observe();
      let Ok(buffer) = alternating_buffer(ordinal, [&self.dark, &self.light]);
      let Ok(()) = commit(&self.window, buffer);
      let (_image, (_, height, stride)) = desktop_shell::capture_region(self.client, area)?;
      bytes = bytes.saturating_add(u64::from(height).saturating_mul(u64::from(stride)));
      let Ok(latency) = SystemMonotonicClock::elapsed_since(started);
      samples.push(latency);
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);
    let Ok(bytes_for_rate) = bytes.float();
    println!(
      "capture_bytes={bytes} capture_mib_per_second={:.2}",
      bytes_for_rate / (1_048_576.0 * elapsed.as_secs_f64())
    );
    report("commit and readback round trip", &mut samples)?;
    let after = ProcessUsage::read(self.process)?;
    after.report(&before, elapsed, 64)
  }

  fn input(&mut self) -> Result<()> {
    let _keyboard = self
      .client
      .seat
      .get_keyboard(&self.client.queue.handle(), ());
    println!("Focus the benchmark surface and press Space 32 times");
    let mut samples = Vec::new();

    for tag in 1..=32 {
      wait_for_key(self.client, 57)?;
      let Ok(started) = SystemMonotonicClock::observe();
      let Ok(buffer) = alternating_buffer(tag, [&self.dark, &self.light]);
      frame(self.client, &self.window, buffer, tag)?;
      let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
      samples.push(elapsed);
      println!("sample {tag}/32");
    }

    report("client-observed key to frame callback", &mut samples)
  }
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "BENCH_REFRESH_HZ supplies the reference rate for paced samples"
  )
)]
fn nominal_refresh_rate() -> Result<Option<NonZeroU32>> {
  let value = match std::env::var("BENCH_REFRESH_HZ") {
    Ok(value) => value,
    Err(std::env::VarError::NotPresent | std::env::VarError::NotUnicode(_)) => return Ok(None),
  };
  let rate = value.parse::<NonZeroU32>()?;

  Ok(Some(rate))
}

fn alternating_buffer(
  ordinal: u32,
  [even, odd]: [&wl_buffer::WlBuffer; 2],
) -> std::result::Result<&wl_buffer::WlBuffer, Never> {
  Ok(match ordinal.wrapping_rem(2) {
    0 => even,
    _odd => odd,
  })
}

#[test]
#[ignore = "opt-in nested input benchmark"]
fn benchmark_nested_input() -> Result<()> {
  let directory = super::LocalTemporaryDirectories::run(super::private("input-benchmark"))?;
  let socket = directory.join("host");
  let host = super::host::Host::start(&socket)?;
  let mut server = Server::launch_at(directory, Some(&socket), None)?;
  let mut client = Client::connect(&server)?;
  let _keyboard = client.seat.get_keyboard(&client.queue.handle(), ());
  let window = client.window("console-input-benchmark")?;
  let dark_color = [0x22, 0x22, 0x22, 0xff];
  let light_color = [0xdd, 0xdd, 0xdd, 0xff];
  let dark = client.color_buffer(dark_color)?;
  let light = client.color_buffer(light_color)?;
  host.send(super::host::Event::Enter { x: 50.0, y: 30.0 })?;
  host.send(super::host::Event::Click)?;
  super::expect_keyboard_focus(&mut client, &window)?;

  let mut input_to_client = Vec::new();
  let mut input_to_callback = Vec::new();
  let mut input_to_pixel = Vec::new();

  for tag in 1_u32..=64 {
    let Ok(started) = SystemMonotonicClock::observe();
    host.send(super::host::Event::Key)?;
    wait_for_key(&mut client, 30)?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
    input_to_client.push(elapsed);
    let (buffer, color) = match tag.wrapping_rem(2) {
      0 => (&dark, dark_color),
      _ => (&light, light_color),
    };
    frame(&mut client, &window, buffer, tag)?;
    let Ok(callback_latency) = SystemMonotonicClock::elapsed_since(started);
    input_to_callback.push(callback_latency);
    let pixel = desktop_shell::capture_pixel(&mut client, [100, 100])?;
    assert_eq!(pixel, color);
    let Ok(pixel_latency) = SystemMonotonicClock::elapsed_since(started);
    input_to_pixel.push(pixel_latency);
  }

  report("nested host input to client key", &mut input_to_client)?;
  report(
    "nested host input to frame callback",
    &mut input_to_callback,
  )?;

  report(
    "nested host input to correct captured pixel",
    &mut input_to_pixel,
  )?;

  server.stop()?;
  host.stop()
}

#[test]
#[ignore = "opt-in workspace switch benchmark"]
fn benchmark_workspace_switch() -> Result<()> {
  let mut server = Server::start()?;
  let mut client = Client::connect(&server)?;
  let first = client.window("first-workspace")?;
  let dark = [0x22, 0x22, 0x22, 0xff];
  client.draw_color(&first.surface, 12, dark)?;
  super::applied(
    &server,
    serde_json::json!({"action": "switch_workspace", "workspace": 2}),
  )?;
  let second = client.window("second-workspace")?;
  let light = [0xdd, 0xdd, 0xdd, 0xff];
  client.draw_color(&second.surface, 13, light)?;
  client.roundtrip()?;

  let mut samples = Vec::new();

  for ordinal in 0_u32..64 {
    let (workspace, color) = match ordinal.wrapping_rem(2) {
      0 => (1, dark),
      _ => (2, light),
    };
    let Ok(started) = SystemMonotonicClock::observe();
    super::applied(
      &server,
      serde_json::json!({"action": "switch_workspace", "workspace": workspace}),
    )?;
    let pixel = desktop_shell::capture_pixel(&mut client, [100, 100])?;
    assert_eq!(pixel, color);
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(started);
    samples.push(elapsed);
  }

  report(
    "workspace switch request to correct captured pixel",
    &mut samples,
  )?;
  server.stop()
}

enum Receipt {
  Received,
  Pending,
}

enum Transfer {
  Complete,
  WouldBlock,
}

fn transfer<Output>(result: std::result::Result<Output, WaylandError>) -> Result<Transfer> {
  match result {
    Ok(_output) => Ok(Transfer::Complete),
    Err(WaylandError::Io(fault)) => match Equality::from(fault.kind() == ErrorKind::WouldBlock) {
      Equality::Equal => Ok(Transfer::WouldBlock),
      Equality::Unequal => Err(Failure::from(WaylandError::Io(fault))),
    },
    Err(fault) => Err(Failure::from(fault)),
  }
}

impl From<bool> for Receipt {
  fn from(received: bool) -> Self {
    match received {
      true => Self::Received,
      false => Self::Pending,
    }
  }
}

fn wait_for_key(client: &mut Client, code: u32) -> Result<()> {
  wait_for_event(client, Duration::from_secs(30), "the key press", |events| {
    Receipt::from(
      events
        .keys
        .drain(..)
        .any(|(key, state)| key == code && state == WEnum::Value(wl_keyboard::KeyState::Pressed)),
    )
  })
}

fn wait_for_event(
  client: &mut Client,
  budget: Duration,
  description: &str,
  mut received: impl FnMut(&mut Events) -> Receipt,
) -> Result<()> {
  let Ok(began) = SystemMonotonicClock::observe();

  for _ in 0..4096 {
    let _dispatched = client.queue.dispatch_pending(&mut client.events)?;

    match received(&mut client.events) {
      Receipt::Received => return Ok(()),
      Receipt::Pending => {}
    }

    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(began);
    let remaining = budget.saturating_sub(elapsed);

    match remaining.cmp(&Duration::ZERO) {
      std::cmp::Ordering::Equal | std::cmp::Ordering::Less => break,
      std::cmp::Ordering::Greater => {}
    }

    let flushed = transfer(client._connection.flush())?;
    let interest = match flushed {
      Transfer::Complete => PollFlags::IN,
      Transfer::WouldBlock => PollFlags::IN | PollFlags::OUT,
    };
    let read = match client._connection.prepare_read() {
      Some(read) => read,
      None => continue,
    };
    let mut watch = [PollFd::from_borrowed_fd(read.connection_fd(), interest)];
    let wake = LocalPolling.wait(&mut watch, Some(remaining))?;
    let [descriptor] = watch;
    let readable = PollFlags::IN | PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL;

    match (
      wake,
      Receipt::from(descriptor.revents().intersects(readable)),
    ) {
      (Wake::Ready, Receipt::Received) => {}
      (Wake::Ready, Receipt::Pending) | (Wake::Interrupted, _) => continue,
      (Wake::TimedOut, _) => break,
    }

    let _received = transfer(read.read())?;
  }

  Err(Failure::from(format!(
    "timed out waiting for {description}"
  )))
}

struct ProcessUsage {
  user_ticks: u64,
  kernel_ticks: u64,
  minor_faults: u64,
  major_faults: u64,
  resident_kib: u64,
  peak_resident_kib: u64,
  proportional_kib: Option<u64>,
  threads: u64,
  descriptors: u64,
  voluntary_switches: u64,
  involuntary_switches: u64,
  drm: BTreeMap<DrmClient, DrmCounters>,
}

impl ProcessUsage {
  fn read(process: &Path) -> Result<Self> {
    let stat = LocalFiles::run(filesystem::read_text(process.join("stat")))?;
    let (_, fields) = stat
      .rsplit_once(')')
      .ok_or("missing process name in /proc stat")?;
    let stat_values: Vec<_> = fields.split_whitespace().collect();

    let number = |field: u32| -> Result<u64> {
      let Ok(column) = index(field.saturating_sub(3));
      let source = stat_values.get(column).ok_or("missing /proc stat field")?;
      let value = source.parse::<u64>()?;

      Ok(value)
    };

    let status = LocalFiles::run(filesystem::read_text(process.join("status")))?;
    let memory = match LocalFiles::run(filesystem::read_text(process.join("smaps_rollup"))) {
      Ok(rollup) => {
        let kib = proc_value(&rollup, ProcField::Proportional)?;
        Some(kib)
      }
      Err(fault) => match Equality::from(matches!(
        fault.kind(),
        ErrorKind::PermissionDenied | ErrorKind::NotFound
      )) {
        Equality::Equal => None,
        Equality::Unequal => return Err(Failure::from(fault)),
      },
    };
    let mut entries = LocalFiles::run(filesystem::read_directory(process.join("fd")))?;
    let descriptors = entries.try_fold(0_u64, |count, entry| {
      entry.map(|_present| count.saturating_add(1))
    })?;
    let user_ticks = number(14)?;
    let kernel_ticks = number(15)?;
    let minor_faults = number(10)?;
    let major_faults = number(12)?;
    let resident_kib = proc_value(&status, ProcField::Resident)?;
    let peak_resident_kib = proc_value(&status, ProcField::PeakResident)?;
    let threads = proc_value(&status, ProcField::Threads)?;
    let voluntary_switches = proc_value(&status, ProcField::VoluntarySwitches)?;
    let involuntary_switches = proc_value(&status, ProcField::InvoluntarySwitches)?;
    let drm = drm_counters(process)?;

    Ok(Self {
      user_ticks,
      kernel_ticks,
      minor_faults,
      major_faults,
      resident_kib,
      peak_resident_kib,
      proportional_kib: memory,
      threads,
      descriptors,
      voluntary_switches,
      involuntary_switches,
      drm,
    })
  }

  fn report(&self, before: &Self, elapsed: Duration, work: u32) -> Result<()> {
    let delta = |[after, previous]: [u64; 2]| {
      after
        .checked_sub(previous)
        .ok_or("process counter decreased")
    };
    let user = delta([self.user_ticks, before.user_ticks])?;
    let kernel = delta([self.kernel_ticks, before.kernel_ticks])?;
    let Ok(ticks_per_second) = rustix::param::clock_ticks_per_second().float();
    let Ok(user_seconds) = user.float();
    let Ok(kernel_seconds) = kernel.float();
    let cpu_seconds = (user_seconds + kernel_seconds) / ticks_per_second;

    println!(
      "wall_ms={:.3} cpu_ms={:.3} cpu_pct_one_core={:.2} user_ticks={user} kernel_ticks={kernel}",
      elapsed.as_secs_f64() * 1_000.0,
      cpu_seconds * 1_000.0,
      cpu_seconds / elapsed.as_secs_f64() * 100.0,
    );

    match work {
      0 => {}
      1.. => {
        println!(
          "cpu_us_per_operation={:.3} operations={work}",
          cpu_seconds * 1_000_000.0 / f64::from(work)
        );
      }
    }

    let pss = match self.proportional_kib {
      Some(kib) => kib.to_string(),
      None => String::from("unavailable"),
    };
    println!(
      "rss_kib_start={} rss_kib_end={} lifetime_peak_rss_kib={} pss_kib_end={pss} threads={} fds={}",
      before.resident_kib,
      self.resident_kib,
      self.peak_resident_kib,
      self.threads,
      self.descriptors,
    );
    let minor = delta([self.minor_faults, before.minor_faults])?;
    let major = delta([self.major_faults, before.major_faults])?;
    let voluntary = delta([self.voluntary_switches, before.voluntary_switches])?;
    let involuntary = delta([self.involuntary_switches, before.involuntary_switches])?;
    println!(
      "minor_faults={minor} major_faults={major} main_thread_voluntary_switches={voluntary} main_thread_involuntary_switches={involuntary}"
    );

    for (client, counters) in &self.drm {
      let previous = before.drm.get(client);

      for (name, value) in counters {
        let baseline = match previous.and_then(|client_counters| client_counters.get(name)) {
          Some(counter) => counter.as_str(),
          None => "unavailable",
        };
        println!("drm_client={client:?} metric={name} start={baseline:?} end={value:?}");
      }
    }

    Ok(())
  }
}

type DrmClient = (String, String, String);
type DrmCounters = BTreeMap<String, String>;

fn drm_counters(process: &Path) -> Result<BTreeMap<DrmClient, DrmCounters>> {
  let mut clients = BTreeMap::new();
  let descriptors = LocalFiles::run(filesystem::read_directory(process.join("fdinfo")))?;

  for descriptor in descriptors {
    let entry = descriptor?;
    let info = match LocalFiles::run(filesystem::read_text(entry.path())) {
      Ok(info) => info,
      Err(fault) => match Equality::from(matches!(
        fault.kind(),
        ErrorKind::NotFound | ErrorKind::PermissionDenied
      )) {
        Equality::Equal => continue,
        Equality::Unequal => return Err(Failure::from(fault)),
      },
    };
    let fields: BTreeMap<_, _> = info
      .lines()
      .filter_map(|line| line.split_once(':'))
      .map(|(key, value)| (key, value.trim()))
      .collect();

    let (driver, id) = match (fields.get("drm-driver"), fields.get("drm-client-id")) {
      (Some(driver), Some(id)) => (driver, id),
      (None, _) | (_, None) => continue,
    };

    let device = match fields.get("drm-pdev") {
      Some(pci) => *pci,
      None => "unreported-device",
    };
    let client = (driver.to_string(), device.to_string(), id.to_string());
    let counters = fields
      .into_iter()
      .filter(|(name, _)| {
        [
          "drm-engine-",
          "drm-cycles-",
          "drm-memory-",
          "drm-total-",
          "drm-resident-",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
      })
      .map(|(name, value)| (name.to_owned(), value.to_owned()))
      .collect();
    let _previous = clients.insert(client, counters);
  }

  Ok(clients)
}

enum ProcField {
  Proportional,
  Resident,
  PeakResident,
  Threads,
  VoluntarySwitches,
  InvoluntarySwitches,
}

fn proc_value(contents: &str, field: ProcField) -> Result<u64> {
  let key = match field {
    ProcField::Proportional => "Pss:",
    ProcField::Resident => "VmRSS:",
    ProcField::PeakResident => "VmHWM:",
    ProcField::Threads => "Threads:",
    ProcField::VoluntarySwitches => "voluntary_ctxt_switches:",
    ProcField::InvoluntarySwitches => "nonvoluntary_ctxt_switches:",
  };
  let value = contents
    .lines()
    .find_map(|line| line.strip_prefix(key))
    .and_then(|value| value.split_whitespace().next())
    .ok_or_else(|| format!("missing {key} in process statistics"))?;
  let parsed = value.parse::<u64>()?;

  Ok(parsed)
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "BENCH_CAPTURE_SIZE sets the region measured by capture modes"
  )
)]
fn capture_area() -> Result<[i32; 4]> {
  let extent = match std::env::var("BENCH_CAPTURE_SIZE") {
    Ok(value) => value,
    Err(_missing_or_unreadable) => String::from("800x480"),
  };
  let (width, height) = extent.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
  let columns = width.parse::<i32>()?;
  let rows = height.parse::<i32>()?;

  Ok([0, 0, columns, rows])
}

fn commit(window: &Window, buffer: &wl_buffer::WlBuffer) -> std::result::Result<(), Never> {
  window.surface.attach(Some(buffer), 0, 0);
  window.surface.damage(0, 0, 64, 64);
  window.surface.commit();

  Ok(())
}

fn frame(
  client: &mut Client,
  window: &Window,
  buffer: &wl_buffer::WlBuffer,
  tag: u32,
) -> Result<()> {
  let _callback = window.surface.frame(&client.queue.handle(), tag);
  let Ok(()) = commit(window, buffer);
  wait_for_event(
    client,
    Duration::from_secs(5),
    "the frame callback",
    |events| Receipt::from(events.callbacks.drain(..).any(|completed| completed == tag)),
  )
}

pub(super) fn report(quantity: &str, samples: &mut [Duration]) -> Result<()> {
  samples.sort_unstable();
  let Ok(count) = fixed_index(samples.len());
  let percentile = |percentage: u32| -> Result<f64> {
    let rank = u128::from(count)
      .saturating_mul(u128::from(percentage))
      .div_ceil(100);
    let Ok(zero_based) = fitted::<u128, u64>(rank.saturating_sub(1));
    let Ok(ordinal) = index(zero_based);
    let sample = samples.get(ordinal).ok_or("no benchmark samples")?;

    Ok(sample.as_secs_f64() * 1_000.0)
  };
  let median = percentile(50)?;
  let p95 = percentile(95)?;
  let p99 = percentile(99)?;
  let maximum = percentile(100)?;
  println!(
    "{quantity}: n={count} p50={median:.3} ms p95={p95:.3} ms p99={p99:.3} ms max={maximum:.3} ms",
  );

  Ok(())
}
