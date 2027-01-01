//! Read the gain applied by the playback graph before the listener's volume.
//! The playback graphs install their processors under a separate filename
//! so PipeWire Pulse can refresh its gain meter independently.

use console_operating_system_atomic_writes::Effect;
use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{LocalFiles, Reader, Writer};
use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use console_core_time::DurationArithmetic;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system_waiting::clock::{Clock, LiveClock};

const DIRECTORY: &str = "console-playback-gain";
const PLUGIN: &str = "console-playback-gain.so";
const PAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/console-playback-gain.so"));
const INTERVAL: Duration = Duration::from_millis(250);
const EXPIRES: Duration = Duration::from_millis(750);

pub trait GainServices {
  type Files: FileSystem + Reader + Writer;
  type WaitingClock: Clock;

  fn files(&mut self) -> &mut Self::Files;

  fn runtime(&mut self) -> Result<Option<PathBuf>, Never>;

  fn waiting_clock(&mut self) -> Result<Self::WaitingClock, Never>;
}

pub struct LocalGain(LocalFiles);

impl LocalGain {
  pub fn run<Value, Error>(
    effect: impl console_operating_system_atomic_writes::Effect<Value, Error, Self>,
  ) -> Result<Value, Error> {
    console_operating_system_atomic_writes::Effect::run(effect.provide_with(Self::acquire()), &mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl console_operating_system_atomic_writes::Effect<Self, Error, ()> {
    |_: &mut ()| Ok(Self(LocalFiles))
  }
}

impl GainServices for LocalGain {
  type Files = LocalFiles;
  type WaitingClock = LiveClock;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.0
  }

  fn runtime(&mut self) -> Result<Option<PathBuf>, Never> {
    LocalPlaces::run(console_device_locations::runtime())
  }

  fn waiting_clock(&mut self) -> Result<LiveClock, Never> {
    LiveClock::started()
  }
}

fn directory(services: &mut impl GainServices) -> io::Result<PathBuf> {
  let Ok(configured) = services.runtime();
  let runtime = configured.ok_or_else(|| io::Error::from(ErrorKind::NotFound))?;

  Ok(runtime.join(DIRECTORY))
}

#[must_use = "this effect does nothing until it is run"]
pub fn prepare<Dependency: GainServices>()
-> impl console_operating_system_atomic_writes::Effect<(), io::Error, Dependency> {
  install(Plugin::Gain)
}

#[must_use = "this effect does nothing until it is run"]
pub fn prepare_playback_processors<Dependency: GainServices>()
-> impl console_operating_system_atomic_writes::Effect<(), io::Error, Dependency> {
  install(Plugin::Playback)
}

enum Plugin {
  Gain,
  Playback,
}

#[must_use = "this effect does nothing until it is run"]
fn install<Dependency: GainServices>(
  plugin: Plugin,
) -> impl console_operating_system_atomic_writes::Effect<(), io::Error, Dependency> {
  move |services: &mut Dependency| {
    let directory = directory(services)?;
    let at = match plugin {
      Plugin::Gain => directory.join(PLUGIN),
      Plugin::Playback => directory.join("console-playback-processor.so"),
    };

    console_operating_system_atomic_writes::whole_with_folders(&at, PAGE)
      .run(services.files())
      .map_err(io::Error::other)
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Sample {
  sequence: u32,
  tenths_db: i32,
}

impl Sample {
  fn read(bytes: &[u8]) -> Result<Option<Self>, Never> {
    let [a, b, c, d, e, f, g, h] = match <[u8; 8]>::try_from(bytes) {
      Ok(record) => record,
      Err(_incomplete) => return Ok(None),
    };
    let sequence = u32::from_le_bytes([e, f, g, h]);
    let multiplier = f32::from_le_bytes([a, b, c, d]);

    match (
      sequence,
      (matches!((multiplier.is_finite(), multiplier > 0.0), (true, true))).then_some(multiplier),
    ) {
      (1.., Some(gain)) => {
        let decibels = 200.0 * f64::from(gain).log10();
        let Ok(tenths_db) = console_core_number_conversion::toward_zero_i32(decibels.round());

        Ok(Some(Self {
          sequence,
          tenths_db,
        }))
      }
      (0, _) | (_, None) => Ok(None),
    }
  }
}

struct Observation {
  node: u32,
  file: OsString,
  sample: Sample,
}

enum Meter {
  WaitingForChange(Sample),
  Live { sample: Sample, changed: Duration },
}

impl Meter {
  fn observe(self, sample: Sample, now: Duration) -> Result<Self, Never> {
    let before = match &self {
      Self::WaitingForChange(before) | Self::Live { sample: before, .. } => before,
    };

    Ok(match before.sequence.cmp(&sample.sequence) {
      Ordering::Less | Ordering::Greater => Self::Live {
        sample,
        changed: now,
      },
      Ordering::Equal => self,
    })
  }

  fn at(&self, now: Duration) -> Result<Option<(Duration, i32)>, Never> {
    Ok(match *self {
      Self::WaitingForChange(_) => None,
      Self::Live { sample, changed } => {
        (now.within_limits_subtract(changed) < EXPIRES).then_some((changed, sample.tenths_db))
      }
    })
  }
}

#[derive(Default)]
struct Display {
  meters: BTreeMap<OsString, Meter>,
  shown: Option<BTreeMap<u32, i32>>,
}

enum MeterEffect {
  Redraw(BTreeMap<u32, i32>),
}

impl Display {
  fn observe(
    &mut self,
    frame: Vec<Observation>,
    now: Duration,
  ) -> Result<Option<MeterEffect>, Never> {
    let mut next = BTreeMap::new();
    let mut fresh = BTreeMap::new();

    for Observation { node, file, sample } in frame {
      let Ok(meter) = self.observe_for_observation(now, &file, sample);

      match meter.at(now) {
        Ok(Some(reading)) => {
          let newest = fresh.entry(node).or_insert(reading);

          match newest.0.cmp(&reading.0) {
            Ordering::Less => *newest = reading,
            Ordering::Greater | Ordering::Equal => {}
          }
        }
        Ok(None) => {}
      }

      let _previous = next.insert(file, meter);
    }

    self.meters = next;
    let gains = fresh
      .into_iter()
      .map(|(node, (_, gain))| (node, gain))
      .collect();

    self.observe_with_gains(gains)
  }

  fn observe_for_observation(
    &mut self,
    now: Duration,
    file: &OsString,
    sample: Sample,
  ) -> Result<Meter, Never> {
    Ok(match self.meters.remove(file) {
      Some(previous) => {
        let Ok(meter) = previous.observe(sample, now);
        meter
      }
      None => Meter::WaitingForChange(sample),
    })
  }

  fn observe_with_gains(
    &mut self,
    gains: BTreeMap<u32, i32>,
  ) -> Result<Option<MeterEffect>, Never> {
    Ok(
      match (self.shown.as_ref() != Some(&gains)).then_some(gains) {
        Some(updated) => {
          self.shown = Some(updated.clone());
          Some(MeterEffect::Redraw(updated))
        }
        None => None,
      },
    )
  }
}

fn observed(
  directory: &Path,
  files: &mut (impl FileSystem + Reader),
) -> io::Result<Vec<Observation>> {
  let entries = filesystem::read_directory(directory).run(files)?;
  let mut frame = Vec::new();

  for item in entries {
    let entry = item?;
    let file = entry.file_name();
    let id = file
      .to_str()
      .and_then(|name| name.strip_prefix("meter-"))
      .and_then(|name| name.split_once('-'));
    let node = match id.map(|(word, _suffix)| word.parse::<u32>()) {
      Some(Ok(node)) => node,
      Some(Err(_invalid_meter_name)) => continue,
      None => continue,
    };
    let bytes = match console_operating_system_atomic_writes::read_prefix(&entry.path(), 8).run(files) {
      Ok(bytes) => bytes,
      Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
        Ordering::Equal => continue,
        Ordering::Less | Ordering::Greater => return Err(fault),
      },
    };
    let Ok(reading) = Sample::read(&bytes);

    match reading {
      Some(sample) => frame.push(Observation { node, file, sample }),
      None => {}
    }
  }

  Ok(frame)
}

fn render(effect: MeterEffect, output: &mut impl Write) -> io::Result<()> {
  let MeterEffect::Redraw(gains) = effect;

  match gains.len() {
    0 => writeln!(output, "Waiting for active gain meters")?,
    1.. => {
      for (node, gain) in gains {
        writeln!(output, "Node {node:<5} {:+5.1} dB", f64::from(gain) / 10.0)?;
      }
    }
  }

  output.flush()
}

#[must_use = "this effect does nothing until it is run"]
pub fn watch<Dependency: GainServices>(
  output: &mut impl Write,
) -> impl console_operating_system_atomic_writes::Effect<(), io::Error, Dependency> {
  move |services: &mut Dependency| watch_with(output, services)
}

fn watch_with(output: &mut impl Write, services: &mut impl GainServices) -> io::Result<()> {
  let at = directory(services)?;
  let Ok(clock) = services.waiting_clock();

  iterate(
    (Display::default(), clock, output, services),
    |(mut display, mut timer, stream, services_2)| {
      let reading = refresh(&mut display, &at, &timer, stream, services_2.files());

      Ok(match reading {
        Ok(()) => {
          let Ok(()) = timer.pause(INTERVAL);
          Step::Again((display, timer, stream, services_2))
        }
        Err(fault) => Step::Halt(Err(fault)),
      })
    },
  )
  .map_err(io::Error::other)?
}

fn refresh(
  display: &mut Display,
  at: &Path,
  clock: &impl Clock,
  output: &mut impl Write,
  files: &mut (impl FileSystem + Reader),
) -> io::Result<()> {
  let frame = observed(at, files)?;
  let Ok(now) = clock.elapsed();
  let Ok(effect) = display.observe(frame, now);

  match effect {
    Some(redraw) => render(redraw, output),
    None => Ok(()),
  }
}
