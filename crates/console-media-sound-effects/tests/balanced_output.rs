//! Exercise the installed playback graph against a private, virtual output.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_operating_system_atomic_writes::filesystem::TemporaryPath;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::command_for;
use console_core_iteration::reject::*;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use console_program_lifetime::{Detached, LocalChildren, let_go};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use console_core_never::Never;
use console_core_number_conversion::{fitted, index, narrow_f32};
use console_operating_system_waiting::{Outcome, Ready, Schedule};

const RATE: u32 = 48_000;
const BASS_RADIANS_PER_SECOND: f64 = std::f64::consts::TAU * 60.0;
const VOICE_RADIANS_PER_SECOND: f64 = std::f64::consts::TAU * 1020.0;
const SEGMENT: u32 = RATE.wrapping_mul(3).wrapping_div(5);
const FRAME_BYTES: u32 = 8;
const SILENCE: f64 = 0.0;
const SOFT: f64 = 0.0005;
const NORMAL: f64 = 0.018;
const QUIET: f64 = 0.006;
const LOUD: f64 = 0.25;
const FLOOR: f64 = 0.00005;
const REFERENCE_RMS: f64 = 0.1;
const MIX_HEADROOM: f64 = 2.0;
const MIX_CEILING: f64 = 0.5 * std::f64::consts::FRAC_1_SQRT_2;
const AUDIO: [&str; 9] = [
  "--raw",
  "--format",
  "f32",
  "--rate",
  "48000",
  "--channels",
  "2",
  "--latency",
  "20ms",
];

#[derive(Clone, Copy)]
enum Leveling {
  Enabled,
  Disabled,
  OutputDisabled,
  Night,
}

#[derive(Clone, Copy)]
enum Transient {
  Noise,
  InterSample,
}

#[derive(Clone, Copy)]
enum Signal {
  Noise,
  BassTone,
  MusicAndVoice,
}

#[derive(Clone, Copy)]
enum Player {
  Native,
  Pulse,
}

#[derive(Clone, Copy)]
struct Playback<'a> {
  properties: &'a str,
  transients: &'a [Range<u32>],
  leveling: Leveling,
  transient: Transient,
  signal: Signal,
  player: Player,
}

impl Playback<'_> {
  const DEFAULT: Self = Self {
    properties: "{ console.balance.meter-capable = true }",
    transients: &[],
    leveling: Leveling::Enabled,
    transient: Transient::Noise,
    signal: Signal::Noise,
    player: Player::Native,
  };
}

type StereoFrame = (f64, f64);

struct Session {
  path: TemporaryPath,
  files: PathBuf,
  children: Vec<Detached>,
}

#[derive(Clone, Copy, console_core_words::Words)]
enum Log {
  #[words(filename = "pipewire.log")]
  Pipewire,
  #[words(filename = "pulse.log")]
  Pulse,
  #[words(filename = "wireplumber.log")]
  Wireplumber,
  #[words(filename = "monitor.log")]
  Monitor,
  #[words(filename = "player.log")]
  Player,
  #[words(filename = "gain.log")]
  Gain,
}

impl Session {
  fn new(test: &str) -> io::Result<Self> {
    let _ = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata("/etc/console-test-vm"),
    )
    .map_err(|_| io::Error::other("run the playback tests with just test e2e-media"))?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
      .parent()
      .and_then(Path::parent)
      .ok_or_else(|| io::Error::other("cannot locate repository files"))?;
    let path = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::private(test),
    )
    .map_err(io::Error::other)?;
    let Ok(runtime) = TemporaryPath::directory(path, |_, fault| {
      eprintln!("removing sound test directory: {fault}")
    });
    let session = Self {
      path: runtime,
      files: root.join("files"),
      children: Vec::new(),
    };
    let config = session.path.join("wireplumber.conf.d/90-test.conf");
    LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
      &config,
      b"wireplumber.profiles = { main = { hardware.audio = disabled hardware.bluetooth = disabled hardware.video-capture = disabled } }",
    )).map_err(io::Error::other)?;

    Ok(session)
  }

  fn command(&self, name: &str) -> Result<Command, Never> {
    let Ok(mut command) = command_for(name);
    command
      .env("XDG_CONFIG_HOME", &self.path)
      .env("XDG_STATE_HOME", &self.path)
      .env("XDG_RUNTIME_DIR", &self.path)
      .env("PIPEWIRE_RUNTIME_DIR", &self.path)
      .env("PIPEWIRE_REMOTE", "pipewire-0")
      .env("PIPEWIRE_CONFIG_DIR", "/usr/share/pipewire")
      .env("LADSPA_PATH", self.path.join("console-playback-gain"))
      .env(
        "DBUS_SESSION_BUS_ADDRESS",
        format!("unix:path={}/private-bus", self.path.display()),
      )
      .env(
        "WIREPLUMBER_CONFIG_DIR",
        format!(
          "{}:{}/etc/wireplumber:/usr/share/wireplumber",
          self.path.display(),
          self.files.display()
        ),
      )
      .env(
        "WIREPLUMBER_DATA_DIR",
        format!(
          "{}/usr/local/share/wireplumber:/usr/share/wireplumber",
          self.files.display()
        ),
      );

    Ok(command)
  }

  fn log_file(&self, log: Log) -> Result<PathBuf, Never> {
    Ok(match log {
      Log::Pipewire => self.path.join("pipewire.log"),
      Log::Pulse => self.path.join("pulse.log"),
      Log::Wireplumber => self.path.join("wireplumber.log"),
      Log::Monitor => self.path.join("monitor.log"),
      Log::Player => self.path.join("player.log"),
      Log::Gain => self.path.join("gain.log"),
    })
  }

  fn start(&mut self, process: Log, mut command: Command) -> io::Result<()> {
    let Ok(path) = self.log_file(process);
    let log = fresh_stream(&path)?;
    let child = console_program_lifetime::Effect::run(let_go(), command.stderr(log))?;
    self.children.push(child);

    Ok(())
  }

  fn linked(&self, name: &str) -> Result<Ready, Never> {
    let Ok(mut command) = self.command("pw-link");
    let output = match console_program_lifetime::Effect::run(
      console_program_lifetime::capture_output(),
      command.arg("-l"),
    ) {
      Ok(output) => output,
      Err(_link_query_unavailable) => return Ok(Ready::NotYet),
    };

    Self::linked_from_utf(name, &output)
  }

  fn linked_from_utf(name: &str, output: &Output) -> Result<Ready, Never> {
    match std::str::from_utf8(&output.stdout) {
      Ok(list) => Ok(match (output.status.code(), list.find(name)) {
        (Some(0), Some(0..)) => Ready::Yes,
        (Some(_), None) | (None, _) | (Some(1.. | ..0), Some(_)) => Ready::NotYet,
      }),
      Err(_not_pipewire_text) => Ok(Ready::NotYet),
    }
  }

  fn failure(&self, fault: io::Error) -> Result<io::Error, Never> {
    let mut report = fault.to_string();

    for log in [
      Log::Pipewire,
      Log::Pulse,
      Log::Wireplumber,
      Log::Monitor,
      Log::Player,
      Log::Gain,
    ] {
      let Ok(path) = self.log_file(log);
      let Ok(name) = log.filename();
      let detail = match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::read_text(path),
      ) {
        Ok(text) => text,
        Err(read_fault) => format!("unavailable: {read_fault}"),
      };
      report.push_str(&format!("\n{name}\n{detail}"));
    }

    Ok(io::Error::other(report))
  }
}

fn fresh_stream(path: &Path) -> io::Result<File> {
  let mut options = OpenOptions::new();
  options.read(true).write(true).create_new(true);

  LocalFiles::run(filesystem::open(path, &options))
}

impl Drop for Session {
  fn drop(&mut self) {
    for child in self.children.iter_mut().rev() {
      let _already_stopped_if_kill_failed = LocalChildren::run(child.kill());
      let _reaped = LocalChildren::run(child.wait());
    }
  }
}

fn wait_for(what: &str, ready: impl FnMut() -> Result<Ready, Never>) -> io::Result<()> {
  wait_for_during(what, Duration::from_secs(15), ready)
}

fn wait_for_during(
  what: &str,
  duration: Duration,
  ready: impl FnMut() -> Result<Ready, Never>,
) -> io::Result<()> {
  let Ok(schedule) = Schedule::asking_every(duration, Duration::from_millis(25));
  let Ok(outcome) =
    console_operating_system_waiting::clock::LiveClock::run(console_operating_system_waiting::until(schedule, ready));

  match outcome {
    Outcome::Happened => Ok(()),
    Outcome::RanOut => Err(io::Error::new(io::ErrorKind::TimedOut, what)),
  }
}

fn command_succeeded(output: Output) -> io::Result<()> {
  match output.status.code() {
    Some(0) => Ok(()),
    Some(_) | None => {
      let detail = match String::from_utf8(output.stderr) {
        Ok(text) => text,
        Err(invalid) => format!("non-UTF-8 process output: {:?}", invalid.into_bytes()),
      };
      Err(io::Error::other(detail))
    }
  }
}

fn noise() -> Result<Vec<f64>, Never> {
  let mut state = 123_u32;
  let mut low_pass = 0.0;
  let mut samples = Vec::new();

  for _frame in 0..SEGMENT {
    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    let white = f64::from(state) / f64::from(u32::MAX) * 2.0 - 1.0;
    low_pass = 0.55 * low_pass + 0.45 * white;
    samples.push(low_pass);
  }

  Ok(samples)
}

fn fixture(levels: &[f64], variant: Playback<'_>) -> Result<Vec<u8>, Never> {
  let Ok(samples) = fixture_samples(variant);
  let power = samples.iter().map(|sample| sample * sample).sum::<f64>();
  let rms = (power / f64::from(SEGMENT)).sqrt();
  let impulses: BTreeSet<_> = variant.transients.iter().cloned().flatten().collect();
  let mut playback = Vec::new();
  let mut frame = 0_u32;

  for &level in levels {
    for sample in &samples {
      let value = match impulses.get(&frame) {
        Some(frame_number) => match variant.transient {
          Transient::Noise => sample.signum(),
          Transient::InterSample => match frame_number.wrapping_rem(4) {
            0 | 1 => 1.0,
            _ => -1.0,
          },
        },
        None => sample * level / rms,
      };
      let music = match variant.signal {
        Signal::Noise | Signal::BassTone => 0.0,
        Signal::MusicAndVoice => {
          let phase = BASS_RADIANS_PER_SECOND * f64::from(frame) / f64::from(RATE);
          0.04 * std::f64::consts::SQRT_2 * phase.sin()
        }
      };
      let Ok(left) = narrow_f32(value + music);
      playback.extend_from_slice(&left.to_le_bytes());
      playback.extend_from_slice(&(left * -0.5).to_le_bytes());
      frame = frame.within_limits_add(1);
    }
  }

  Ok(playback)
}

fn fixture_samples(variant: Playback<'_>) -> Result<Vec<f64>, Never> {
  Ok(match variant.signal {
    Signal::Noise => {
      let Ok(samples) = noise();
      samples
    }
    Signal::BassTone => (0..SEGMENT)
      .map(|frame| (BASS_RADIANS_PER_SECOND * f64::from(frame) / f64::from(RATE)).sin())
      .collect(),
    Signal::MusicAndVoice => (0..SEGMENT)
      .map(|frame| (VOICE_RADIANS_PER_SECOND * f64::from(frame) / f64::from(RATE)).sin())
      .collect(),
  })
}

fn prepare(session: &mut Session, leveling: Leveling) -> io::Result<()> {
  let Ok(mut installer) = session.command(env!("CARGO_BIN_EXE_console-sound-effect"));
  prepare_for_command_succeeded(&mut installer)?;
  let Ok(mut graphs_installer) = session.command(env!("CARGO_BIN_EXE_console-sound-effect"));
  let socket = prepare_socket(session, &mut graphs_installer)?;
  let created = prepare_created(session, &socket)?;
  command_succeeded(created)?;
  wait_for("balanced filter linked to the test output", || {
    session.linked("console.balance.")
  })?;

  prepare_command_succeeded(session, leveling)
}

fn prepare_for_command_succeeded(installer: &mut Command) -> io::Result<()> {
  let installed = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    installer.arg("--prepare-gain-meter"),
  )?;
  command_succeeded(installed)?;
  Ok(())
}

fn prepare_socket(session: &mut Session, graphs_installer: &mut Command) -> io::Result<PathBuf> {
  let graphs_installed = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    graphs_installer.arg("--prepare-playback-graphs"),
  )?;
  command_succeeded(graphs_installed)?;
  let Ok(pipewire) = session.command("pipewire");
  session.start(Log::Pipewire, pipewire)?;
  Ok(session.path.join("pipewire-0"))
}

fn prepare_created(session: &mut Session, socket: &PathBuf) -> io::Result<Output> {
  wait_for("private PipeWire socket", || {
    Ok(
      match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::metadata(socket),
      ) {
        Ok(_) => Ready::Yes,
        Err(_not_listening_yet) => Ready::NotYet,
      },
    )
  })?;
  let Ok(wireplumber) = session.command("wireplumber");
  session.start(Log::Wireplumber, wireplumber)?;

  let Ok(mut cli) = session.command("pw-cli");
  console_program_lifetime::Effect::run(
      console_program_lifetime::capture_output(),
      cli.args([
          "create-node", "adapter", "{ factory.name = support.null-audio-sink node.name = test-output media.class = Audio/Sink object.linger = true audio.position = [ FL FR ] }",
        ]),
    )
}

fn prepare_command_succeeded(session: &mut Session, leveling: Leveling) -> io::Result<()> {
  let (setting, value) = match leveling {
    Leveling::Enabled => return Ok(()),
    Leveling::Disabled => ("console.balanced-playback.automatic-leveling", "false"),
    Leveling::OutputDisabled => ("console.balanced-playback.output-leveling", "false"),
    Leveling::Night => ("console.balanced-playback.night-mode", "true"),
  };
  let Ok(mut control) = session.command("wpctl");
  let changed = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    control.args(["settings", setting, value]),
  )?;
  command_succeeded(changed)
}

fn record(session: &mut Session, levels: &[f64], playback: Playback<'_>) -> io::Result<Vec<u8>> {
  prepare(session, playback.leveling)?;
  let source = session.path.join("playback.f32");
  let Ok(fixture) = fixture(levels, playback);
  LocalFiles::run(console_operating_system_atomic_writes::whole(&source, &fixture))
    .map_err(io::Error::other)?;
  let Ok(segments) = fitted::<_, u32>(levels.len());
  let record_frames = segments
    .within_limits_multiply(SEGMENT)
    .within_limits_add(RATE);
  record_fresh_stream(session, playback, source, record_frames)
}

fn record_fresh_stream(
  session: &mut Session,
  playback: Playback<'_>,
  source: PathBuf,
  record_frames: u32,
) -> io::Result<Vec<u8>> {
  let captured = session.path.join("captured.f32");
  let Ok(mut monitor) = session.command("pw-cat");
  let recording = fresh_stream(&captured)?;
  monitor
    .arg("--record")
    .args(AUDIO)
    .args([
      "--target",
      "test-output",
      "--properties",
      "{ stream.capture.sink = true node.name = test-monitor }",
      "--sample-count",
      &record_frames.to_string(),
      "-",
    ])
    .stdout(recording);
  session.start(Log::Monitor, monitor)?;
  let mut player = record_player(session, playback)?;
  let input = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::open_read_only(source),
  )?;
  player.stdin(input).stdout(Stdio::null());
  session.start(Log::Player, player)?;
  record_captured(record_frames, captured)
}

fn record_player(session: &mut Session, playback: Playback<'_>) -> io::Result<Command> {
  wait_for("monitor linked to the test output", || {
    session.linked("test-monitor")
  })?;

  Ok(match playback.player {
    Player::Native => {
      let Ok(mut player) = session.command("pw-cat");
      player.arg("--playback").args(AUDIO).args([
        "--target",
        "test-output",
        "--properties",
        playback.properties,
        "-",
      ]);
      player
    }
    Player::Pulse => {
      let mut player = pulse_player(session)?;
      player.arg("--volume=65536");
      player
    }
  })
}

fn record_captured(record_frames: u32, captured: PathBuf) -> io::Result<Vec<u8>> {
  let bytes = u64::from(record_frames).within_limits_multiply(u64::from(FRAME_BYTES));
  let duration = Duration::from_secs(u64::from(record_frames.wrapping_div(RATE)))
    .within_limits_add(Duration::from_secs(15));
  wait_for_during("complete monitor recording", duration, || {
    Ok(
      match console_operating_system_atomic_writes::LocalFiles::run(
        console_operating_system_atomic_writes::filesystem::metadata(&captured),
      ) {
        Ok(data) => match data.len().cmp(&bytes) {
          Ordering::Greater | Ordering::Equal => Ready::Yes,
          Ordering::Less => Ready::NotYet,
        },
        Err(_recording_not_ready) => Ready::NotYet,
      },
    )
  })?;
  console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
    captured,
  ))
}

fn monitored(test: &str, levels: &[f64], playback: Playback<'_>) -> io::Result<Vec<StereoFrame>> {
  let mut session = Session::new(test)?;
  let captured = record(&mut session, levels, playback).map_err(|fault| {
    let Ok(report) = session.failure(fault);
    report
  })?;
  let (frames, _) = captured.as_chunks::<8>();
  let samples: Vec<_> = frames
    .iter()
    .map(|frame| {
      let [a, b, c, d, e, f, g, h] = *frame;
      (
        f64::from(f32::from_le_bytes([a, b, c, d])),
        f64::from(f32::from_le_bytes([e, f, g, h])),
      )
    })
    .collect();
  let start = samples
    .iter()
    .zip(0_u64..)
    .find_map(|((left, _), position)| (left.abs() > 0.000_001).then_some(position))
    .ok_or_else(|| io::Error::other("playback never reached the output"))?;
  let Ok(segments) = fitted::<_, u64>(levels.len());
  let end = start.within_limits_add(segments.within_limits_multiply(u64::from(SEGMENT)));
  let Ok(from) = index(start);
  let Ok(to) = index(end);
  let measured = samples
    .get(from..to)
    .ok_or_else(|| io::Error::other("the monitor stopped before playback ended"))?;

  Ok(measured.to_vec())
}

#[test]
#[ignore = "starts private WirePlumber and PipeWire sessions on a Linux host"]
fn full_scale_surprises_stay_bounded_after_quiet_playback() -> io::Result<()> {
  let levels = [
    NORMAL, SOFT, SOFT, SOFT, SOFT, SILENCE, SILENCE, SILENCE, SILENCE,
  ];
  let after_quiet = SEGMENT.within_limits_multiply(5);
  let after_silence = SEGMENT.within_limits_multiply(8);
  let burst_frames = RATE.wrapping_div(40);
  let transients = [
    after_quiet..after_quiet.within_limits_add(1),
    after_silence..after_silence.within_limits_add(burst_frames),
  ];

  for (mode, playback) in [
    (
      "live",
      Playback {
        transients: &transients,
        ..Playback::DEFAULT
      },
    ),
    (
      "fixed-unity",
      Playback {
        properties: "{ console.balance.indexed-gain = 1.0 }",
        transients: &transients,
        ..Playback::DEFAULT
      },
    ),
    (
      "disabled",
      Playback {
        transients: &transients,
        leveling: Leveling::Disabled,
        ..Playback::DEFAULT
      },
    ),
  ] {
    let samples = monitored(mode, &levels, playback)?;
    assert_surprises_are_bounded(&samples, mode, &transients)?;
  }

  Ok(())
}

#[test]
#[ignore = "starts a private WirePlumber and PipeWire session on a Linux host"]
fn output_bounds_inter_sample_peaks_with_leveling_disabled() -> io::Result<()> {
  let start = SEGMENT.within_limits_multiply(2);
  let transient = start..start.within_limits_add(128);
  let samples = monitored(
    "inter-sample",
    &[NORMAL, SILENCE, SILENCE, SILENCE],
    Playback {
      transients: std::slice::from_ref(&transient),
      transient: Transient::InterSample,
      leveling: Leveling::Disabled,
      ..Playback::DEFAULT
    },
  )?;
  let slack = RATE.wrapping_div(100);
  let burst = frame_range(
    &samples,
    start.within_limits_subtract(slack)..start.within_limits_add(slack),
  )?;
  let Ok(peak) = reconstructed_peak(burst);
  assert!(peak > 0.025, "the high-frequency burst was missing: {peak}");
  assert!(
    peak <= MIX_CEILING + 0.001,
    "inter-sample peak reached {peak}"
  );

  Ok(())
}

#[test]
#[ignore = "starts private WirePlumber and PipeWire sessions on a Linux host"]
fn sustained_bass_stays_clean_through_the_playback_filters() -> io::Result<()> {
  for (name, leveling) in [
    ("bass-output", Leveling::Disabled),
    ("bass-leveled", Leveling::Enabled),
  ] {
    let samples = monitored(
      name,
      &[LOUD, LOUD],
      Playback {
        leveling,
        signal: Signal::BassTone,
        ..Playback::DEFAULT
      },
    )?;
    let settled = frame_range(&samples, SEGMENT..SEGMENT.within_limits_multiply(2))?;
    let amplitudes = [1_u32, 2, 3, 4, 5, 6, 7].map(|harmonic| {
      let (sine, cosine) =
        (0_u32..)
          .zip(settled)
          .fold((0.0, 0.0), |(sine, cosine), (frame, &(left, _))| {
            let phase =
              BASS_RADIANS_PER_SECOND * f64::from(harmonic) * f64::from(frame) / f64::from(RATE);
            (sine + left * phase.sin(), cosine + left * phase.cos())
          });
      sine.hypot(cosine) * 2.0 / f64::from(SEGMENT)
    });
    let [fundamental, harmonics @ ..] = amplitudes;
    let distortion = harmonics
      .iter()
      .map(|harmonic| harmonic * harmonic)
      .sum::<f64>()
      .sqrt();
    assert!(
      fundamental > 0.01,
      "{name} tone was missing from the output"
    );
    assert!(
      distortion < fundamental * 0.01,
      "{name} harmonic distortion was {}%",
      distortion / fundamental * 100.0
    );
  }

  Ok(())
}

fn reconstructed_peak(samples: &[StereoFrame]) -> Result<f64, Never> {
  let mut peak = 0.0_f64;

  for phase in 0..8 {
    let mut coefficients = Vec::new();

    for tap in 0..24 {
      let age = f64::from(tap);
      let x = age - 11.0 - f64::from(phase) / 8.0;
      let sinc = match (phase, tap) {
        (0, 11) => 1.0,
        _ => (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x),
      };
      let taper = 0.5 - 0.5 * (std::f64::consts::TAU * age / 23.0).cos();
      coefficients.push(sinc * taper);
    }

    let sum: f64 = coefficients.iter().sum();

    for window in samples.windows(24) {
      let mix = window
        .iter()
        .zip(&coefficients)
        .map(|((left, _), weight)| left * weight)
        .sum::<f64>();
      peak = peak.max((mix / sum).abs());
    }
  }

  Ok(peak)
}

fn frame_range(samples: &[StereoFrame], frames: Range<u32>) -> io::Result<&[StereoFrame]> {
  let Ok(start) = index(frames.start);
  let Ok(end) = index(frames.end);

  samples
    .get(start..end)
    .ok_or_else(|| io::Error::other("missing part of monitor recording"))
}

#[cfg(test)]
fn assert_surprises_are_bounded(
  samples: &[StereoFrame],
  mode: &str,
  [impulse, burst]: &[Range<u32>; 2],
) -> io::Result<()> {
  let normal = settled_rms(samples)?;
  let peak = samples
    .iter()
    .map(|(left, right)| left.abs().max(right.abs()))
    .fold(0.0, f64::max);
  assert!(
    peak <= MIX_CEILING,
    "{mode} peak {peak} exceeded the mix ceiling"
  );
  let slack = RATE.wrapping_div(20);
  let impulse_frames = frame_range(
    samples,
    impulse.start.within_limits_subtract(slack)..impulse.start.within_limits_add(slack),
  )?;
  assert!(
    impulse_frames.iter().any(|(left, _)| left.abs() > 0.025),
    "{mode} impulse did not reach the recording"
  );
  let attack = frame_range(
    samples,
    burst.start.within_limits_subtract(slack)..burst.end.within_limits_add(slack),
  )?;
  const ONSET_FRAMES: u32 = RATE.wrapping_div(200);
  let Ok(window) = index(ONSET_FRAMES);
  let onset = attack
    .windows(window.max(1))
    .map(|frames| {
      (frames.iter().map(|(left, _)| left * left).sum::<f64>() / f64::from(ONSET_FRAMES)).sqrt()
    })
    .fold(0.0, f64::max);

  eprintln!("{mode}: normal RMS {normal:.5}, burst RMS {onset:.5}, peak {peak:.5}");
  assert!(onset > 0.002, "{mode} burst did not reach the recording");
  assert!(
    onset <= 2.25 * REFERENCE_RMS,
    "{mode} burst was over the short-term playback headroom"
  );

  Ok(())
}

#[test]
#[ignore = "starts a private WirePlumber and PipeWire session on a Linux host"]
fn a_quiet_passage_after_silence_keeps_the_stream_gain() -> io::Result<()> {
  let mut levels = vec![NORMAL; 18];
  levels.extend([SILENCE, SILENCE, SILENCE, QUIET, QUIET]);
  let samples = monitored(
    "history",
    &levels,
    Playback {
      signal: Signal::BassTone,
      ..Playback::DEFAULT
    },
  )?;
  let before = frame_range(
    &samples,
    SEGMENT.within_limits_multiply(17)..SEGMENT.within_limits_multiply(18),
  )?;
  let pause = frame_range(
    &samples,
    SEGMENT.within_limits_multiply(18)..SEGMENT.within_limits_multiply(21),
  )?;
  let after = frame_range(
    &samples,
    SEGMENT.within_limits_multiply(21)..SEGMENT.within_limits_multiply(22),
  )?;
  check_pause(before, pause, after)
}

#[cfg(test)]
fn check_pause(
  before: &[(f64, f64)],
  pause: &[(f64, f64)],
  after: &[(f64, f64)],
) -> io::Result<()> {
  let before_rms = settled_rms(before)?;
  let original_gain = before_rms / NORMAL;
  let after_rms = settled_rms(after)?;
  let resumed_gain = after_rms / QUIET;
  let pause_rms = settled_rms(pause)?;
  assert!(pause_rms < 0.000_001);
  assert!(
    (0.9..1.15).contains(&(resumed_gain / original_gain)),
    "stream gain changed from {original_gain} to {resumed_gain} after a pause"
  );
  Ok(())
}

#[test]
#[ignore = "starts a private WirePlumber, PipeWire and Pulse session on a Linux host"]
fn pulse_playback_bounds_loud_passages_after_learning_quiet_audio() -> io::Result<()> {
  let mut levels = vec![QUIET; 18];
  levels.extend([SILENCE, SILENCE, SILENCE, LOUD, LOUD, QUIET, LOUD]);
  let samples = monitored(
    "pulse-programme-change",
    &levels,
    Playback {
      signal: Signal::BassTone,
      player: Player::Pulse,
      ..Playback::DEFAULT
    },
  )?;
  let initial_passage = frame_range(&samples, 0..SEGMENT)?;
  let initial = settled_rms(initial_passage)?;
  let learned_passage = frame_range(
    &samples,
    SEGMENT.within_limits_multiply(17)..SEGMENT.within_limits_multiply(18),
  )?;
  let learned = settled_rms(learned_passage)?;
  assert!(
    (QUIET * 0.75..QUIET * 1.5).contains(&initial),
    "playback started with RMS {initial} for an input of {QUIET}"
  );
  assert!(
    (REFERENCE_RMS * 0.9..REFERENCE_RMS * 1.1).contains(&learned),
    "quiet playback reached {learned} after ten seconds"
  );

  check_samples(&samples)
}

#[cfg(test)]
fn check_samples(samples: &[(f64, f64)]) -> io::Result<()> {
  for segment in [21, 24] {
    let start = SEGMENT.within_limits_multiply(segment);
    let passage = frame_range(samples, start..start.within_limits_add(SEGMENT))?;
    let settled = settled_rms(passage)?;
    let peak = passage
      .iter()
      .map(|(left, _)| left.abs())
      .fold(0.0, f64::max);
    assert!(peak <= 0.29, "loud passage {segment} peaked at {peak}");
    assert!(
      (REFERENCE_RMS * 0.9..REFERENCE_RMS * 1.55).contains(&settled),
      "loud passage {segment} settled at {settled}"
    );
  }

  Ok(())
}

fn settled_rms(samples: &[StereoFrame]) -> io::Result<f64> {
  let samples_2 = frame_range(samples, RATE.wrapping_div(3)..RATE.wrapping_div(2))?;
  let sum = samples_2.iter().map(|(left, _)| left * left).sum::<f64>();
  let Ok(count) = console_core_number_conversion::fitted::<_, u32>(samples_2.len());
  Ok((sum / f64::from(count)).sqrt())
}

#[test]
#[ignore = "starts a private WirePlumber and PipeWire session on a Linux host"]
fn independent_streams_learn_their_own_level() -> io::Result<()> {
  let streams: [(&str, &[f64], f64, &str); 4] = [
    (
      "stream-quiet",
      &[QUIET; 19],
      REFERENCE_RMS,
      Playback::DEFAULT.properties,
    ),
    (
      "stream-loud",
      &[LOUD; 2],
      REFERENCE_RMS,
      Playback::DEFAULT.properties,
    ),
    (
      "stream-floor",
      &[FLOOR; 2],
      FLOOR,
      Playback::DEFAULT.properties,
    ),
    ("native-quiet", &[QUIET; 2], QUIET, "{}"),
  ];

  for (name, levels, target, properties) in streams {
    let Ok(segments) = fitted::<_, u32>(levels.len());
    let samples = monitored(
      name,
      levels,
      Playback {
        properties,
        signal: Signal::BassTone,
        ..Playback::DEFAULT
      },
    )?;
    let last = frame_range(
      &samples,
      SEGMENT.within_limits_multiply(segments.within_limits_subtract(1))
        ..SEGMENT.within_limits_multiply(segments),
    )?;
    let actual = settled_rms(last)?;
    assert!(
      (0.9..1.1).contains(&(actual / target)),
      "{name} reached {actual} instead of {target}"
    );
    assert!(
      last
        .iter()
        .all(|(left, right)| (right + 0.5 * left).abs() < 0.000_001),
      "{name} changed the stereo balance"
    );
  }

  Ok(())
}

fn music_amplitude(samples: &[StereoFrame]) -> io::Result<f64> {
  let window = frame_range(samples, RATE.wrapping_div(3)..RATE.wrapping_div(2))?;
  let (sine, cosine) =
    (0_u32..)
      .zip(window)
      .fold((0.0, 0.0), |(sine, cosine), (frame, (left, _))| {
        let phase = BASS_RADIANS_PER_SECOND * f64::from(frame) / f64::from(RATE);
        (sine + left * phase.sin(), cosine + left * phase.cos())
      });
  let Ok(length) = fitted::<_, u32>(window.len());
  Ok(sine.hypot(cosine) * 2.0 / f64::from(length))
}

#[test]
#[ignore = "starts a private WirePlumber and PipeWire session on a Linux host"]
fn the_music_bed_keeps_its_level_when_speech_enters_and_leaves() -> io::Result<()> {
  let mut levels = vec![0.0; 18];
  levels.extend([0.045, 0.045, 0.0, 0.0]);
  let samples = monitored(
    "music-and-voice",
    &levels,
    Playback {
      signal: Signal::MusicAndVoice,
      leveling: Leveling::Night,
      ..Playback::DEFAULT
    },
  )?;
  let before = frame_range(
    &samples,
    SEGMENT.within_limits_multiply(17)..SEGMENT.within_limits_multiply(18),
  )?;
  let with_voice = frame_range(
    &samples,
    SEGMENT.within_limits_multiply(19)..SEGMENT.within_limits_multiply(20),
  )?;
  let after = frame_range(
    &samples,
    SEGMENT.within_limits_multiply(20)..SEGMENT.within_limits_multiply(21),
  )?;
  check_with_voice(before, with_voice, after)
}

#[cfg(test)]
fn check_with_voice(
  before: &[(f64, f64)],
  with_voice: &[(f64, f64)],
  after: &[(f64, f64)],
) -> io::Result<()> {
  let baseline = music_amplitude(before)?;
  assert!(
    baseline > 0.08,
    "the baseline music bed was too quiet: {baseline}"
  );

  for passage in [with_voice, after] {
    let measured = music_amplitude(passage)?;
    let change_db = 20.0 * (measured / baseline).log10();
    assert!(
      change_db.abs() < 1.0,
      "music bed changed by {change_db:.2} dB"
    );
  }

  Ok(())
}

#[test]
#[ignore = "starts private WirePlumber and PipeWire sessions on a Linux host"]
fn a_lower_app_volume_stays_lower_after_leveling() -> io::Result<()> {
  let normal = monitored(
    "app-normal",
    &[LOUD, LOUD],
    Playback {
      properties: "{ state.default-volume = 1.0 console.balance.meter-capable = true }",
      signal: Signal::BassTone,
      ..Playback::DEFAULT
    },
  )?;
  let reduced = monitored(
    "app-reduced",
    &[LOUD, LOUD],
    Playback {
      properties: "{ state.default-volume = 0.125 console.balance.meter-capable = true }",
      signal: Signal::BassTone,
      ..Playback::DEFAULT
    },
  )?;
  let normal_tail = frame_range(&normal, SEGMENT..SEGMENT.within_limits_multiply(2))?;
  let reduced_tail = frame_range(&reduced, SEGMENT..SEGMENT.within_limits_multiply(2))?;
  check_reduced_tail(normal_tail, reduced_tail)
}

#[cfg(test)]
fn check_reduced_tail(normal_tail: &[(f64, f64)], reduced_tail: &[(f64, f64)]) -> io::Result<()> {
  let normal_level = settled_rms(normal_tail)?;
  let reduced_level = settled_rms(reduced_tail)?;
  let ratio = reduced_level / normal_level;

  assert!(
    (ratio - 0.125).abs() < 0.01,
    "app volume changed by a factor of {ratio}"
  );
  Ok(())
}

#[test]
#[ignore = "starts a private WirePlumber and PipeWire session on a Linux host"]
fn indexed_playback_keeps_one_gain_across_quiet_and_loud_passages() -> io::Result<()> {
  let loud = 0.05;
  let quiet = 0.005;
  let samples = monitored(
    "indexed",
    &[loud, quiet, loud],
    Playback {
      properties: "{ console.balance.indexed-gain = 0.25 }",
      ..Playback::DEFAULT
    },
  )?;
  let Ok(segment) = index(SEGMENT);
  let levels = samples
    .chunks_exact(segment.max(1))
    .map(settled_rms)
    .collect::<Result<Vec<_>, _>>()?;

  let (first, middle, last) = match levels.as_slice() {
    [first, middle, last] => (first, middle, last),
    _ => return Err(io::Error::other("missing indexed passage")),
  };

  assert!(
    (first / loud - 0.25).abs() < 0.01,
    "first passage gained {first}"
  );
  assert!(
    (middle / quiet - 0.25).abs() < 0.01,
    "quiet passage gained {middle}"
  );
  assert!(
    (last / loud - 0.25).abs() < 0.01,
    "last passage gained {last}"
  );
  Ok(())
}

#[test]
#[ignore = "starts private WirePlumber and PipeWire sessions on a Linux host"]
fn mixed_output_keeps_short_dynamics_and_limits_sustained_overlap() -> io::Result<()> {
  let single = REFERENCE_RMS * 4.0;
  let overlap_level = single * 2.35;
  let samples = monitored(
    "mix-night",
    &[single, single, overlap_level, overlap_level, overlap_level],
    Playback {
      properties: "{ console.balance.indexed-gain = 0.25 }",
      leveling: Leveling::Night,
      signal: Signal::BassTone,
      ..Playback::DEFAULT
    },
  )?;
  let baseline = settled_rms(&samples)?;
  let overlap = SEGMENT.within_limits_multiply(2);
  let early = frame_range(
    &samples,
    overlap..overlap.within_limits_add(RATE.wrapping_div(20)),
  )?;
  let steady_start = SEGMENT.within_limits_multiply(4);
  let steady = frame_range(
    &samples,
    steady_start..steady_start.within_limits_add(SEGMENT),
  )?;
  let early_rms = (early.iter().map(|(left, _)| left * left).sum::<f64>()
    / f64::from(RATE.wrapping_div(20)))
  .sqrt();
  let target = REFERENCE_RMS * 0.65;
  let mixed = settled_rms(steady)?;

  assert!(
    (baseline / target - 1.0).abs() < 0.03,
    "night mode baseline was {baseline}"
  );
  assert!(
    early_rms > 2.2 * baseline,
    "night mode flattened the start of the overlap to {early_rms}"
  );
  assert!(
    ((MIX_HEADROOM - 0.1)..(MIX_HEADROOM + 0.1)).contains(&(mixed / baseline)),
    "night mode mixed level was {mixed}"
  );

  Ok(())
}

#[test]
#[ignore = "starts private WirePlumber and PipeWire sessions on a Linux host"]
fn disabling_output_leveling_keeps_the_level_of_a_single_stream() -> io::Result<()> {
  let samples = monitored(
    "mix-disabled",
    &[LOUD],
    Playback {
      leveling: Leveling::OutputDisabled,
      ..Playback::DEFAULT
    },
  )?;
  let measured = settled_rms(&samples)?;
  assert!(
    (0.85..1.15).contains(&(measured / REFERENCE_RMS)),
    "output leveling bypass changed the single stream level: {measured}"
  );

  Ok(())
}

#[test]
#[ignore = "starts a private WirePlumber and PipeWire session on a Linux host"]
fn live_gain_readout_tracks_attenuation() -> io::Result<()> {
  let mut session = Session::new("gain-meter")?;
  exercise_gain_meter(&mut session, Player::Native).map_err(|fault| {
    let Ok(report) = session.failure(fault);
    report
  })
}

#[test]
#[ignore = "starts a private WirePlumber, PipeWire and Pulse session on a Linux host"]
fn pulse_streams_report_gain_without_application_configuration() -> io::Result<()> {
  let mut session = Session::new("pulse-gain-meter")?;
  exercise_gain_meter(&mut session, Player::Pulse).map_err(|fault| {
    let Ok(report) = session.failure(fault);
    report
  })
}

fn pulse_player(session: &mut Session) -> io::Result<Command> {
  let config = session
    .path
    .join("pipewire/pipewire-pulse.conf.d/60-console-playback-gain.conf");
  let installed = session
    .files
    .join("etc/pipewire/pipewire-pulse.conf.d/60-console-playback-gain.conf");
  let bytes = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(installed),
  )?;
  let socket = pulse_player_socket(session, &config, &bytes)?;
  wait_for("private Pulse socket", || {
    Ok(
      match LocalFiles::run(console_operating_system_atomic_writes::filesystem::metadata(&socket)) {
        Ok(_) => Ready::Yes,
        Err(_not_ready) => Ready::NotYet,
      },
    )
  })?;
  let Ok(mut player) = session.command("paplay");
  player
    .env("PULSE_SERVER", format!("unix:{}", socket.display()))
    .args([
      "--raw",
      "--format=float32le",
      "--rate=48000",
      "--channels=2",
      "--device=test-output",
      "--stream-name=metered-pulse-player",
    ]);

  Ok(player)
}

fn pulse_player_socket(
  session: &mut Session,
  config: &PathBuf,
  bytes: &[u8],
) -> io::Result<PathBuf> {
  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    config, bytes,
  ))
  .map_err(io::Error::other)?;
  let Ok(mut pulse) = session.command("pipewire-pulse");
  let socket = session.path.join("pulse/native");
  pulse
    .env_remove("PIPEWIRE_CONFIG_DIR")
    .env("PULSE_RUNTIME_PATH", session.path.join("pulse"));
  session.start(Log::Pulse, pulse)?;
  Ok(socket)
}

fn exercise_gain_meter(session: &mut Session, client: Player) -> io::Result<()> {
  let binary = env!("CARGO_BIN_EXE_console-sound-effect");
  prepare(session, Leveling::Enabled)?;

  let Ok(mut watcher) = session.command(binary);
  let log = session.path.join("gain-readout");
  let readout = fresh_stream(&log)?;
  watcher.arg("--watch-gain").stdout(readout);
  session.start(Log::Gain, watcher)?;

  let samples = session.path.join("gain-fixture.f32");
  let Ok(fixture) = exercise_gain_meter_fixture(client);
  LocalFiles::run(console_operating_system_atomic_writes::whole(&samples, &fixture))
    .map_err(io::Error::other)?;

  let mut player = exercise_gain_meter_player(session, client)?;
  let input = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::open_read_only(samples),
  )?;
  player.stdin(input);
  session.start(Log::Player, player)?;
  wait_for("observed stream gain", || {
    let report = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&log),
    ) {
      Ok(text) => text,
      Err(_opening) => return Ok(Ready::NotYet),
    };

    let mut observed = false;
    let mut nodes = BTreeSet::new();

    for line in report.lines().reject(|line| !line.starts_with("Node ")) {
      let mut columns = line.split_whitespace().skip(1);
      let _inserted = nodes.insert(columns.next());
      let reading = columns.next().map(str::parse::<f64>);

      match reading {
        Some(Ok(gain)) => {
          observed |= match client {
            Player::Native => gain < -10.0,
            Player::Pulse => gain > 2.0,
          };
        }
        Some(Err(_invalid_gain)) => {}
        None => {}
      }
    }

    Ok(match (GainObservation::from(observed), nodes.len()) {
      (GainObservation::Received, 2) => Ready::Yes,
      (GainObservation::Pending, _) | (_, 0 | 1 | 3..) => Ready::NotYet,
    })
  })
}

fn exercise_gain_meter_fixture(client: Player) -> Result<Vec<u8>, Never> {
  let level = match client {
    Player::Native => 0.4,
    Player::Pulse => QUIET,
  };
  fixture(
    &[level, level, level, level, level],
    Playback {
      signal: Signal::BassTone,
      ..Playback::DEFAULT
    },
  )
}

fn exercise_gain_meter_player(session: &mut Session, client: Player) -> io::Result<Command> {
  Ok(match client {
    Player::Native => {
      let Ok(mut player) = session.command("pw-cat");
      player.arg("--playback").args(AUDIO).args([
          "--target", "test-output", "--properties",
          "{ node.name = metered-player console.balance.meter-capable = true state.default-volume = 0.125 }",
          "-",
        ]);
      player
    }
    Player::Pulse => {
      let mut player = pulse_player(session)?;
      player.arg("--volume=32768");
      player
    }
  })
}

enum GainObservation {
  Received,
  Pending,
}

impl From<bool> for GainObservation {
  fn from(observed: bool) -> Self {
    match observed {
      true => Self::Received,
      false => Self::Pending,
    }
  }
}
