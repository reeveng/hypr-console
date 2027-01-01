//! Catalogue refresh and background audio analysis, run by the Music Library task driver.

use console_core_state_machine::portable;
use console_device_locations::LocalPlaces;
use console_operating_system_atomic_writes::LocalFiles;
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::process::ExitCode;

use console_application_music::cleanup::Reconciliation;
use console_application_music::looking::{FileRevision, Song, TagState};
use console_application_music::{album_art, albums, library, looking, review, scan, suggestions};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service, Transition,
};
use console_music_playback::{
  loudness::{self, LocalLoudness},
  tags,
};
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system::wall_clock::SystemWallClock;
use console_operating_system_workers::Cores;
use console_operating_system_waiting::clock::LiveClock;

struct IndexServices {
  storage: (LocalPlaces, LocalFiles),
  budget: SystemProcessorBudget,
}

impl scan::ScanServices for IndexServices {
  type Places = LocalPlaces;
  type Files = LocalFiles;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.storage.0
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.storage.1
  }
}

#[derive(Clone, Copy)]
enum Mode {
  Tags,
  Audio,
}

struct Pending {
  remaining: VecDeque<Song>,
  songs: Vec<Song>,
  audio: Vec<Option<review::Audio>>,
  mode: Mode,
}

enum State {
  Pending(Pending),
  Finished,
}

struct Measurement {
  song: Song,
  audio: Option<review::Audio>,
}

enum Request {
  Measured(Vec<Measurement>),
}

enum Effect {
  RemoveTracks,
  Read(Vec<Song>, Mode),
  Checkpoint(Vec<Song>),
  Publish(Pending),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Read(..) => &[Service::FileSystem, Service::Process],
      Self::RemoveTracks | Self::Checkpoint(_) | Self::Publish(_) => &[Service::FileSystem],
    })
  }
}

struct Index;

#[doc = "Owner = Music catalogue worker"]
#[doc = "Lifetime = 1 catalogue lock"]
#[doc = "Cost = 1 batch of up to 50 tracks at once"]
#[doc = "Failure = A storage or worker error aborts the scan before later effects."]
#[doc = "Recovery = A new scan resumes from persisted checkpoints."]
#[doc = "Late events = Each batch is joined before dispatching its measurements. A finished scan ignores further measurements."]
#[doc = "Authorize Initialize by scan host -> RemoveTracks, Read, Publish"]
#[doc = "Authorize Measured by measurement workers -> Read, Checkpoint, Publish"]
impl MultiEffectMachine for Index {
  type Input = (Vec<Song>, Mode);
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    input: &Self::Input,
    _previous: Option<State>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    let (songs, mode) = input;
    let Ok(()) = effects.offer(Effect::RemoveTracks);

    step(
      Pending {
        remaining: VecDeque::from(songs.clone()),
        songs: Vec::new(),
        audio: Vec::new(),
        mode: *mode,
      },
      effects,
    )
  }

  fn handle(
    state: State,
    request: Request,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<State, Never> {
    match (state, request) {
      (State::Finished, _) => Ok(State::Finished),
      (State::Pending(mut pending), Request::Measured(read)) => {
        for Measurement { song, audio } in read {
          pending.songs.push(song);
          pending.audio.push(audio);
        }

        let Ok(count) = console_core_number_conversion::fitted::<_, u32>(pending.songs.len());

        match (pending.mode, count.wrapping_rem(TAGS_PER_BATCH)) {
          (Mode::Tags, 0) => {
            let all = pending
              .songs
              .iter()
              .chain(&pending.remaining)
              .cloned()
              .collect();
            let Ok(()) = effects.offer(Effect::Checkpoint(all));
          }
          (Mode::Tags, _) | (Mode::Audio, _) => {}
        }

        step(pending, effects)
      }
    }
  }
}

const TAGS_PER_BATCH: u32 = 50;

fn step(
  mut pending: Pending,
  effects: &mut impl EffectCollector<Effect>,
) -> Result<State, Never> {
  let limit = match pending.mode {
    Mode::Tags => TAGS_PER_BATCH,
    Mode::Audio => 1,
  };
  let Ok(count) = console_core_number_conversion::index(limit);
  let batch: Vec<_> = pending
    .remaining
    .drain(..count.min(pending.remaining.len()))
    .collect();

  Ok(match batch.as_slice() {
    [_first, ..] => {
      let Ok(()) = effects.offer(Effect::Read(batch, pending.mode));

      State::Pending(pending)
    }
    [] => {
      let Ok(()) = effects.offer(Effect::Publish(pending));

      State::Finished
    }
  })
}

fn measured(mut song: Song, cache: &Path, mode: Mode) -> Result<Measurement, Never> {
  let Ok(state) = song.tag_state();

  match state {
    TagState::Cached(_) | TagState::LegacyCache => {}
    TagState::Unobserved | TagState::Unread(_) => {
      let Ok(metadata) = LocalFiles::run(tags::of(&song.path));
      let Ok(after) = LocalFiles::run(FileRevision::of(&song.path));
      let Ok(()) = song.record_tags(metadata, after);
    }
  }

  let Ok(audio) = measured_audio(&song, cache, mode);
  Ok(Measurement { song, audio })
}

fn measured_audio(song: &Song, cache: &Path, mode: Mode) -> Result<Option<review::Audio>, Never> {
  let audio = match mode {
    Mode::Tags => None,
    Mode::Audio => {
      match LocalLoudness::run(loudness::index_in_background(&song.path)) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::debug!("could not measure {}: {fault}", song.path.display());
        }
      }

      LocalFiles::run(review::audio_for(cache, song))?
    }
  };

  Ok(audio)
}

fn wrote<'a>(at: &Path, songs: impl IntoIterator<Item = &'a Song>) -> std::io::Result<()> {
  let Ok(written) = looking::serialize_records(songs);

  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    at,
    written.as_bytes(),
  ))
  .map_err(std::io::Error::other)
}

fn publish(
  at: &Path,
  cache: &Path,
  pending: Pending,
  prior: &[Song],
  cleanup: &Reconciliation<'_>,
) -> std::io::Result<()> {
  cleanup.remove_covers(prior, &pending.songs)?;

  match pending.mode {
    Mode::Tags => {}
    Mode::Audio => {
      LocalLoudness::run(loudness::prune_removed())?;
      let Ok(findings) = review::compare(&pending.songs, &pending.audio);
      LocalFiles::run(review::save(cache, &findings))?;
      let Ok(()) = LocalFiles::run(suggestions::local(cache, &pending.songs, &pending.audio));
      let Ok(albums) = albums::groups(&pending.songs);

      let Ok(()) = console_operating_system_atomic_writes::Effect::run(
        album_art::local(&albums),
        &mut (LocalPlaces, LocalFiles, album_art::LocalCoverThumbnails),
      );
    }
  }

  let Ok(catalogue) = cleanup.catalogue(&pending.songs);
  wrote(at, catalogue)
}

#[must_use = "this effect does nothing until it is run"]
fn index(mode: Mode) -> impl portable::Effect<(), io::Error, IndexServices> {
  move |services: &mut IndexServices| {
    let Ok(configured) = portable::Effect::run(
      console_device_locations::Base::Cache.user(),
      &mut services.storage.0,
    );
    let root =
      configured.ok_or_else(|| std::io::Error::other("Music Library cache is unavailable"))?;
    let Ok(at) = looking::at(&root);
    let cache = at
      .parent()
      .ok_or_else(|| std::io::Error::other("Music Library cache has no parent"))?;
    let _gate = portable::Effect::run(looking::lock_catalogue(cache), &mut services.storage.1)?;
    let Ok(known) = portable::Effect::run(looking::load(&at), &mut services.storage.1);
    let Ok(music) = console_operating_system_atomic_writes::Effect::run(
      library::folder(),
      &mut services.storage,
    );
    let Ok(songs) =
      portable::Effect::run(looking::songs(&music, &known), &mut services.storage.1);
    let Ok(cleanup) = Reconciliation::observe(&known, &songs);
    let initial = (songs, mode);
    let Ok(start) = Index::initial_transition(&initial, None);
    let Ok(cores) = portable::Effect::run(cores(), &mut services.budget);

    let run = IndexRun {
      at: &at,
      cache,
      current: &initial.0,
      prior: &known,
      cleanup,
      cores,
    };
    run.drive(start)
  }
}

struct IndexRun<'a> {
  at: &'a Path,
  cache: &'a Path,
  current: &'a [Song],
  prior: &'a [Song],
  cleanup: Reconciliation<'a>,
  cores: Cores,
}

type IndexTurn = Transition<State, Effect>;

impl IndexRun<'_> {
  fn drive(&self, start: IndexTurn) -> io::Result<()> {
    console_core_iteration::iterate(start, |turn| {
      Ok(match self.perform(turn) {
        Ok(Step::Again(next)) => Step::Again(next),
        Ok(Step::Halt(())) => Step::Halt(Ok(())),
        Err(fault) => Step::Halt(Err(fault)),
      })
    })
    .map_err(std::io::Error::other)?
  }

  fn perform(&self, turn: IndexTurn) -> io::Result<Step<IndexTurn, ()>> {
    let mut next = None;

    for effect in turn.effects {
      let response = self.carry(effect)?;
      next = response.or(next);
    }

    match next {
      Some(request) => {
        let Ok(next_turn) = Index::transition(turn.state, request);
        Ok(Step::Again(next_turn))
      }
      None => Ok(Step::Halt(())),
    }
  }

  fn carry(&self, effect: Effect) -> io::Result<Option<Request>> {
    match effect {
      Effect::Read(batch, mode) => self.read(&batch, mode).map(Some),
      Effect::RemoveTracks => self
        .cleanup
        .remove_tracks(self.cache, self.current)
        .map(|()| None),
      Effect::Checkpoint(visited) => {
        let Ok(checkpoint) = self.cleanup.checkpoint(&visited);
        wrote(self.at, checkpoint).map(|()| None)
      }
      Effect::Publish(pending) => {
        publish(self.at, self.cache, pending, self.prior, &self.cleanup).map(|()| None)
      }
    }
  }

  fn read(&self, batch: &[Song], mode: Mode) -> io::Result<Request> {
    let read = self
      .cores
      .run(console_operating_system_workers::map(batch, |song| {
        measured(song.clone(), self.cache, mode)
      }))
      .map_err(std::io::Error::other)?;
    Ok(Request::Measured(
      read.into_iter().map(|Ok(item)| item).collect(),
    ))
  }
}

#[must_use = "this effect does nothing until it is run"]
fn analyze() -> impl portable::Effect<ExitCode, io::Error, IndexServices> {
  move |services: &mut IndexServices| {
    let claim = portable::Effect::run(scan::claim(), services)?;
    let _scan = match claim {
      scan::Claim::Started(guard) => guard,
      scan::Claim::AlreadyRunning => return Ok(ExitCode::from(scan::BUSY_EXIT_CODE)),
    };
    analyze_claimed(services)
  }
}

fn analyze_claimed(services: &mut IndexServices) -> io::Result<ExitCode> {
  let _levels = LocalLoudness::run(loudness::BackgroundScan::start())?;
  portable::Effect::run(index(Mode::Tags), services)?;
  portable::Effect::run(index(Mode::Audio), services)?;

  Ok(ExitCode::SUCCESS)
}

fn decode_argument<T: serde::de::DeserializeOwned>(argument: &str) -> std::io::Result<T> {
  const MAX_ARGUMENT_BYTES: u32 = 128 * 1024;
  let Ok(bytes) = console_core_number_conversion::fixed_index(argument.len());

  match bytes.cmp(&u64::from(MAX_ARGUMENT_BYTES)) {
    Ordering::Less | Ordering::Equal => {
      serde_json::from_str(argument).map_err(std::io::Error::other)
    }
    Ordering::Greater => Err(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      "Music Library lookup argument is too long",
    )),
  }
}

#[must_use = "this effect does nothing until it is run"]
fn run(words: &[String]) -> impl portable::Effect<ExitCode, io::Error, IndexServices> {
  move |services: &mut IndexServices| match words {
    [] => portable::Effect::run(index(Mode::Tags), services).map(|()| ExitCode::SUCCESS),
    [flag] => scan_command(flag, services),
    [flag, wanted] => lookup_command(flag, LookupArgument(wanted), services),
    [_, _, _, ..] => invalid_arguments(),
  }
}

fn invalid_arguments() -> io::Result<ExitCode> {
  Err(std::io::Error::new(
    std::io::ErrorKind::InvalidInput,
    "expected no arguments, --analyze, --queue-scan, --cover LOOKUP, --queue-cover LOOKUP, or --suggest RECORDING",
  ))
}

fn scan_command(flag: &str, services: &mut IndexServices) -> io::Result<ExitCode> {
  use console_operating_system::program_runtime::background_job::queue;
  use console_program_contract::background_job::{BuiltInJob, Work};

  match flag {
    "--analyze" => portable::Effect::run(analyze(), services),
    "--queue-scan" => {
      queue::run_and_wait(&Work::BuiltIn(BuiltInJob::AnalyzeMusic)).map(|()| ExitCode::SUCCESS)
    }
    _ => invalid_arguments(),
  }
}

struct LookupArgument<'a>(&'a str);

fn lookup_command(
  flag: &str,
  LookupArgument(wanted): LookupArgument<'_>,
  services: &mut IndexServices,
) -> io::Result<ExitCode> {
  use console_operating_system::program_runtime::background_job::queue;
  use console_program_contract::background_job::Work;

  match flag {
    "--suggest" => suggest(wanted),
    "--cover" => cover(wanted, services),
    "--queue-cover" => {
      let album: album_art::Lookup = decode_argument(wanted)?;
      queue::run_and_wait(&Work::Artwork {
        album: album.title,
        lookup: wanted.to_owned(),
      })
      .map(|()| ExitCode::SUCCESS)
    }
    _ => invalid_arguments(),
  }
}

fn suggest(wanted: &str) -> io::Result<ExitCode> {
  let query = decode_argument(wanted)?;
  let Ok(waiting) = LiveClock::started();

  console_operating_system_atomic_writes::Effect::run(
    suggestions::search(&query),
    &mut suggestions::SearchServices {
      places: LocalPlaces,
      files: LocalFiles,
      processes: album_art::LocalArtworkProcesses,
      wall_clock: SystemWallClock,
      waiting,
    },
  )
  .map(|()| ExitCode::SUCCESS)
}

fn cover(wanted: &str, services: &mut IndexServices) -> io::Result<ExitCode> {
  let album: album_art::Lookup = decode_argument(wanted)?;
  let Ok(current) = console_operating_system_atomic_writes::Effect::run(
    album_art::cached(&album.album),
    &mut services.storage,
  );

  match current {
    Some(_cover) => return Ok(ExitCode::SUCCESS),
    None => {}
  }

  fetch_artwork(&album)
}

fn fetch_artwork(album: &album_art::Lookup) -> io::Result<ExitCode> {
  let cover = console_operating_system_atomic_writes::Effect::run(
    album_art::fetch(album),
    &mut album_art::LookupServices {
      places: LocalPlaces,
      files: LocalFiles,
      processes: album_art::LocalArtworkProcesses,
      wall_clock: SystemWallClock,
      thumbnails: album_art::LocalCoverThumbnails,
    },
  )?;

  Ok(match cover {
    album_art::Cover::Saved => ExitCode::SUCCESS,
    album_art::Cover::Unavailable => ExitCode::from(2),
  })
}

fn main() -> ExitCode {
  let words: Vec<_> = std::env::args().skip(1).collect();

  let mut services = IndexServices {
    storage: (LocalPlaces, LocalFiles),
    budget: SystemProcessorBudget,
  };

  match portable::Effect::run(run(&words), &mut services) {
    Ok(code) => code,
    Err(fault) => {
      console_core_logging::warn!("music-index: {fault}");

      ExitCode::FAILURE
    }
  }
}
