//! Catalog refresh and background audio analysis, run by the Music Library task driver.

use console_core_atomic_writes::LocalFiles;
use console_core_places::LocalPlaces;
use console_core_state_machine::portable;
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::process::ExitCode;

use console_application_music::cleanup::Reconciliation;
use console_application_music::looking::{FileRevision, Song, TagState};
use console_application_music::{album_art, albums, library, looking, review, scan, suggestions};
use console_concurrency::{Cores, HostWorkers};
use console_core_never::Never;
use console_core_parallel_execution::Workers;
use console_core_state_machine::{EffectDependencies, Machine, Queue, Service, Transition};
use console_music_playback::{
  loudness::{self, LocalLoudness},
  tags,
};
use console_operating_system::wall_clock::SystemWallClock;
use console_waiting::clock::LiveClock;

struct IndexServices {
  storage: (LocalPlaces, LocalFiles),
  workers: HostWorkers,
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

impl Machine for Index {
  type Input = (Vec<Song>, Mode);
  type State = State;
  type Request = Request;
  type Effect = Effect;

  fn initialize(
    input: &Self::Input,
    _previous: Option<State>,
    effects: &mut Queue<Effect>,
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

  fn handle(state: State, request: Request, effects: &mut Queue<Effect>) -> Result<State, Never> {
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

fn step(mut pending: Pending, effects: &mut Queue<Effect>) -> Result<State, Never> {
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

  let audio = match mode {
    Mode::Tags => None,
    Mode::Audio => {
      match LocalLoudness::run(loudness::index_in_background(&song.path)) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::debug!("could not measure {}: {fault}", song.path.display());
        }
      }

      LocalFiles::run(review::audio_for(cache, &song))?
    }
  };

  Ok(Measurement { song, audio })
}

fn wrote<'a>(at: &Path, songs: impl IntoIterator<Item = &'a Song>) -> std::io::Result<()> {
  let Ok(written) = looking::serialize_records(songs);

  LocalFiles::run(console_core_atomic_writes::whole_with_folders(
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

      let Ok(()) = console_core_atomic_writes::Effect::run(
        album_art::local(&albums),
        &mut (LocalPlaces, LocalFiles, album_art::LocalCoverThumbnails),
      );
    }
  }

  let Ok(catalog) = cleanup.catalog(&pending.songs);
  wrote(at, catalog)
}

#[must_use = "this effect does nothing until it is run"]
fn index(mode: Mode) -> impl portable::Effect<(), io::Error, IndexServices> {
  move |services: &mut IndexServices| {
    let Ok(configured) = portable::Effect::run(
      console_core_places::Base::Cache.user(),
      &mut services.storage.0,
    );
    let root =
      configured.ok_or_else(|| std::io::Error::other("Music Library cache is unavailable"))?;
    let Ok(at) = looking::at(&root);
    let cache = at
      .parent()
      .ok_or_else(|| std::io::Error::other("Music Library cache has no parent"))?;
    let _gate = portable::Effect::run(looking::lock_catalog(cache), &mut services.storage.1)?;
    let Ok(known) = portable::Effect::run(looking::load(&at), &mut services.storage.1);
    let Ok(music) =
      console_core_atomic_writes::Effect::run(library::folder(), &mut services.storage);
    let Ok(songs) =
      portable::Effect::run(looking::songs(&music, &known), &mut services.storage.1);
    let Ok(cleanup) = Reconciliation::observe(&known, &songs);
    let initial = (songs, mode);
    let Ok(start) = Index::initial_transition(&initial, None);
    let Ok(parallelism) = services.workers.parallelism();
    let Ok(cores) = Cores::limited(parallelism);

    console_core_iteration::iterate(start, |Transition { state, effects }| {
      use console_core_iteration::Step;

      let mut next = None;

      for effect in effects {
        match effect {
          Effect::RemoveTracks => match cleanup.remove_tracks(cache, &initial.0) {
            Ok(()) => {}
            Err(fault) => return Ok(Step::Halt(Err(fault))),
          },
          Effect::Read(batch, how) => {
            match console_concurrency::map(cores, &batch, |song| {
              measured(song.clone(), cache, how)
            }) {
              Ok(read) => {
                let measured = read.into_iter().map(|Ok(item)| item).collect();
                next = Some(Request::Measured(measured));
              }
              Err(fault) => return Ok(Step::Halt(Err(std::io::Error::other(fault)))),
            }
          }
          Effect::Checkpoint(visited) => {
            let Ok(checkpoint) = cleanup.checkpoint(&visited);

            match wrote(&at, checkpoint) {
              Ok(()) => {}
              Err(fault) => return Ok(Step::Halt(Err(fault))),
            }
          }
          Effect::Publish(pending) => {
            return Ok(Step::Halt(publish(&at, cache, pending, &known, &cleanup)));
          }
        }
      }

      match next {
        Some(request) => {
          let Ok(transition) = Index::transition(state, request);

          Ok(Step::Again(transition))
        }
        None => Ok(Step::Halt(Ok(()))),
      }
    })
    .map_err(std::io::Error::other)?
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
    let _levels = LocalLoudness::run(loudness::BackgroundScan::start())?;
    portable::Effect::run(index(Mode::Tags), services)?;
    portable::Effect::run(index(Mode::Audio), services)?;

    Ok(ExitCode::SUCCESS)
  }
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
  move |services: &mut IndexServices| {
    use console_operating_system::program_runtime::background_job::queue;
    use console_program_contract::background_job::Work;

    match words {
      [] => {
        return portable::Effect::run(index(Mode::Tags), services).map(|()| ExitCode::SUCCESS);
      }
      [flag] => match flag.as_str() {
        "--analyze" => return portable::Effect::run(analyze(), services),
        "--queue-scan" => {
          return queue::run_and_wait(&Work::BuiltIn(
            console_program_contract::background_job::BuiltInJob::AnalyzeMusic,
          ))
          .map(|()| ExitCode::SUCCESS);
        }
        _ => {}
      },
      [flag, wanted] => match flag.as_str() {
        "--suggest" => {
          let query = decode_argument(wanted)?;
          let Ok(waiting) = LiveClock::started();

          return console_core_atomic_writes::Effect::run(
            suggestions::search(&query),
            &mut suggestions::SearchServices {
              places: LocalPlaces,
              files: LocalFiles,
              processes: album_art::LocalArtworkProcesses,
              wall_clock: SystemWallClock,
              waiting,
            },
          )
          .map(|()| ExitCode::SUCCESS);
        }
        "--queue-cover" => {
          let album: album_art::Lookup = decode_argument(wanted)?;
          return queue::run_and_wait(&Work::Artwork {
            album: album.title,
            lookup: wanted.clone(),
          })
          .map(|()| ExitCode::SUCCESS);
        }
        "--cover" => {
          let album: album_art::Lookup = decode_argument(wanted)?;
          let Ok(current) = console_core_atomic_writes::Effect::run(
            album_art::cached(&album.album),
            &mut services.storage,
          );

          match current {
            Some(_cover) => return Ok(ExitCode::SUCCESS),
            None => {}
          }

          let cover = console_core_atomic_writes::Effect::run(
            album_art::fetch(&album),
            &mut album_art::LookupServices {
              places: LocalPlaces,
              files: LocalFiles,
              processes: album_art::LocalArtworkProcesses,
              wall_clock: SystemWallClock,
              thumbnails: album_art::LocalCoverThumbnails,
            },
          )?;

          return Ok(match cover {
            album_art::Cover::Saved => ExitCode::SUCCESS,
            album_art::Cover::Unavailable => ExitCode::from(2),
          });
        }
        _ => {}
      },
      [_, _, _, ..] => {}
    }

    Err(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      "expected no arguments, --analyze, --cover LOOKUP, or --suggest RECORDING",
    ))
  }
}

fn main() -> ExitCode {
  let words: Vec<_> = std::env::args().skip(1).collect();

  let mut services = IndexServices {
    storage: (LocalPlaces, LocalFiles),
    workers: HostWorkers::default(),
  };

  match portable::Effect::run(run(&words), &mut services) {
    Ok(code) => code,
    Err(fault) => {
      console_core_logging::warn!("music-index: {fault}");

      ExitCode::FAILURE
    }
  }
}
