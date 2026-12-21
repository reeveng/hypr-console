//! Resolve a file revision, then its encoded audio, before decoding for analysis.

mod identity;
mod owners;

use std::cmp::Ordering;
use std::fmt::Write;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use console_core_atomic_writes::{Reader, Writer, filesystem, whole_with_folders};
use console_core_external_programs::{Program, Programs};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};

use super::{
  FileId, LoudnessServices, Measurement, Request, Revision, cached_file, revision, scan,
};
use identity::AudioKey;

pub(super) use owners::{prune_old_revisions, prune_removed};

#[derive(Clone, Copy)]
pub(super) enum Work {
  Cached,
  Reuse,
  Measure,
}

enum State {
  CheckingRevision(Work),
  Identifying(Work, Option<Measurement>),
  CheckingContent(Work, Option<Measurement>),
  Measuring(Option<AudioKey>),
  Saving,
  Finished(io::Result<Option<Measurement>>),
}

enum Operation {
  ReadRevision,
  Identify,
  ReadContent(AudioKey),
  Measure,
  Save(Option<AudioKey>, Measurement),
}

impl EffectDependencies for Operation {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::ReadRevision | Self::ReadContent(..) | Self::Save(..) => &[Service::FileSystem],
      Self::Identify | Self::Measure => &[Service::FileSystem, Service::Process, Service::Clock],
    })
  }
}

enum Reply {
  Revision(RevisionHit),
  Identified(io::Result<Option<AudioKey>>),
  Content(AudioKey, Option<Measurement>),
  Measured(io::Result<Measurement>),
  Saved(io::Result<Option<Measurement>>),
}

enum RevisionHit {
  Current(Measurement),
  Absent(Option<Measurement>),
  Uncached,
}

struct Index;

type Turn = SingleTransition<State, Operation>;

impl SingleEffectMachine for Index {
  type Input = Work;
  type State = State;
  type Request = Reply;
  type Effect = Operation;

  fn initialize(work: &Work, _previous: Option<State>) -> Result<Turn, Never> {
    Ok(Turn {
      state: State::CheckingRevision(*work),
      effect: Some(Operation::ReadRevision),
    })
  }

  fn handle(state: State, reply: Reply) -> Result<Turn, Never> {
    let (next, effect) = match (state, reply) {
      (State::CheckingRevision(_), Reply::Revision(RevisionHit::Current(saved))) => {
        (State::Finished(Ok(Some(saved))), None)
      }
      (State::CheckingRevision(Work::Cached), Reply::Revision(RevisionHit::Absent(legacy))) => {
        (State::Finished(Ok(legacy)), None)
      }
      (State::CheckingRevision(work), Reply::Revision(RevisionHit::Absent(legacy))) => {
        (State::Identifying(work, legacy), Some(Operation::Identify))
      }
      (State::CheckingRevision(Work::Measure), Reply::Revision(RevisionHit::Uncached)) => {
        (State::Measuring(None), Some(Operation::Measure))
      }
      (
        State::CheckingRevision(Work::Cached | Work::Reuse),
        Reply::Revision(RevisionHit::Uncached),
      ) => (State::Finished(Ok(None)), None),
      (State::Identifying(work, legacy), Reply::Identified(Ok(Some(key)))) => (
        State::CheckingContent(work, legacy),
        Some(Operation::ReadContent(key)),
      ),
      (State::Identifying(work, legacy), Reply::Identified(Ok(None))) => {
        return on_miss(work, None, legacy);
      }
      (State::Identifying(..), Reply::Identified(Err(fault))) => {
        (State::Finished(Err(fault)), None)
      }
      (State::CheckingContent(_, _), Reply::Content(key, Some(saved))) => {
        (State::Saving, Some(Operation::Save(Some(key), saved)))
      }
      (State::CheckingContent(work, legacy), Reply::Content(key, None)) => {
        return on_miss(work, Some(key), legacy);
      }
      (State::Measuring(key), Reply::Measured(Ok(measured))) => {
        (State::Saving, Some(Operation::Save(key, measured)))
      }
      (State::Measuring(_), Reply::Measured(Err(fault))) => (State::Finished(Err(fault)), None),
      (State::Saving, Reply::Saved(saved)) => (State::Finished(saved), None),
      (unchanged, _) => (unchanged, None),
    };

    Ok(Turn {
      state: next,
      effect,
    })
  }
}

fn on_miss(work: Work, key: Option<AudioKey>, saved: Option<Measurement>) -> Result<Turn, Never> {
  let (state, effect) = match (work, saved) {
    (_, Some(measured)) => (State::Saving, Some(Operation::Save(key, measured))),
    (Work::Measure, None) => (State::Measuring(key), Some(Operation::Measure)),
    (Work::Cached | Work::Reuse, None) => (State::Finished(Ok(None)), None),
  };

  Ok(Turn { state, effect })
}

struct Source {
  path: PathBuf,
  file: FileId,
  stamp: Revision,
}

enum Stability {
  Current,
  Modified,
}

impl Source {
  fn open(path: PathBuf, files: &mut impl filesystem::FileSystem) -> io::Result<Option<Self>> {
    let metadata = filesystem::metadata(&path).run(files)?;
    let Ok(stamp) = revision(&metadata);

    Ok(metadata.is_file().then(|| Self {
      path,
      stamp,
      file: FileId::from(&metadata),
    }))
  }

  fn check(&self, files: &mut impl filesystem::FileSystem) -> io::Result<Stability> {
    let after = filesystem::metadata(&self.path).run(files)?;
    let Ok(stamp) = revision(&after);
    let file = FileId::from(&after);

    Ok(Stability::from(self.file == file && self.stamp == stamp))
  }
}

struct Cache<'a> {
  root: &'a Path,
  analyser: Revision,
  revision: Revision,
}

impl<'a> Cache<'a> {
  fn open(
    root: &'a Path,
    song: &Source,
    executable: &Path,
    files: &mut impl filesystem::FileSystem,
  ) -> io::Result<Self> {
    let metadata = filesystem::metadata(executable).run(files)?;
    let Ok(analyser) = revision(&metadata);
    let revision = Revision(format!("{} {}", song.stamp.0, analyser.0));

    Ok(Self {
      root,
      analyser,
      revision,
    })
  }

  fn audio(&self, key: &AudioKey) -> Result<PathBuf, Never> {
    Ok(self.root.join("encoded-v1").join(key))
  }

  fn save_content(
    &self,
    key: &AudioKey,
    measured: &Measurement,
    files: &mut (impl Reader + Writer),
  ) -> Result<(), Never> {
    let Ok(audio) = self.audio(key);
    let Ok(retained) = cached_file(&audio, &self.analyser, files);

    match retained {
      Some(Measurement { .. }) => Ok(()),
      None => {
        let Ok(text) = encode(&self.analyser, measured);

        save(&audio, &text, files)
      }
    }
  }

  fn revision_hit(
    &self,
    song: &Source,
    files: &mut (impl filesystem::FileSystem + Reader),
  ) -> Result<RevisionHit, Never> {
    let Ok(found) = owners::cached_at(self.root, song, &self.revision, files);

    Ok(match found {
      Some(saved) => RevisionHit::Current(saved),
      None => {
        let Ok(older) = self.legacy(song, files);
        RevisionHit::Absent(older)
      }
    })
  }

  fn legacy(
    &self,
    song: &Source,
    files: &mut (impl filesystem::FileSystem + Reader),
  ) -> Result<Option<Measurement>, Never> {
    let Ok(name) = song.file.name();
    let inode_record = self.root.join("revisions").join(&name);
    let Ok(measured) = cached_file(&inode_record, &self.revision, files);

    Ok(match measured {
      Some(saved) => Some(saved),
      None => match filesystem::metadata(&inode_record).run(files) {
        Ok(_) => None,
        Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
          Ordering::Equal => {
            let Ok(saved) = cached_file(&self.root.join(name), &song.stamp, files);
            saved
          }
          Ordering::Less | Ordering::Greater => None,
        },
      },
    })
  }
}

struct Driver<'a, Wanted, Services> {
  song: Source,
  cache: Option<Cache<'a>>,
  analyser: Command,
  wanted: Wanted,
  services: &'a mut Services,
}

impl<Wanted: Fn() -> Request, Services: LoudnessServices> Driver<'_, Wanted, Services> {
  fn perform(&mut self, effect: Operation) -> Result<Reply, Never> {
    Ok(match effect {
      Operation::ReadRevision => {
        let found = match &self.cache {
          Some(cache) => {
            let Ok(found) = cache.revision_hit(&self.song, self.services.files());
            found
          }
          None => RevisionHit::Uncached,
        };

        Reply::Revision(found)
      }
      Operation::Identify => Reply::Identified(self.identify()),
      Operation::ReadContent(key) => {
        let saved = match &self.cache {
          Some(cache) => {
            let Ok(path) = cache.audio(&key);
            let Ok(found) = cached_file(&path, &cache.analyser, self.services.files());
            found
          }
          None => None,
        };

        Reply::Content(key, saved)
      }
      Operation::Measure => Reply::Measured(scan(
        &mut self.analyser,
        &self.song.path,
        &self.wanted,
        self.services,
      )),
      Operation::Save(key, measured) => Reply::Saved(self.save(key, measured)),
    })
  }

  fn identify(&mut self) -> io::Result<Option<AudioKey>> {
    match identity::of(&self.song.path, &self.wanted, self.services) {
      Ok(key) => Ok(key),
      Err(fault) => match fault.kind().cmp(&ErrorKind::Interrupted) {
        Ordering::Equal => Err(fault),
        Ordering::Less | Ordering::Greater => {
          console_core_logging::debug!(
            "could not identify audio in {}: {fault}",
            self.song.path.display()
          );
          Ok(None)
        }
      },
    }
  }

  fn save(
    &mut self,
    key: Option<AudioKey>,
    measured: Measurement,
  ) -> io::Result<Option<Measurement>> {
    let _guard = match &self.cache {
      Some(cache) => {
        let locked = owners::lock(cache.root, self.services)?;
        Some(locked)
      }
      None => None,
    };
    let files = self.services.files();
    let stability = self.song.check(files)?;

    match stability {
      Stability::Current => {}
      Stability::Modified => return Ok(None),
    }

    match &self.cache {
      Some(cache) => {
        let metadata = filesystem::metadata(Path::new(self.analyser.get_program())).run(files)?;
        let Ok(current) = revision(&metadata);

        match Stability::from(current == cache.analyser) {
          Stability::Current => {}
          Stability::Modified => return Ok(None),
        }

        match &key {
          Some(identified) => {
            let Ok(()) = cache.save_content(identified, &measured, files);
          }
          None => {}
        }

        let Ok(text) = encode(&cache.revision, &measured);
        let Ok(file) = owners::at(cache.root, &self.song.path);
        let Ok(record) = owners::encode(&self.song, key.as_ref(), &text);
        let Ok(()) = save(&file, &record, files);
      }
      None => {}
    }

    Ok(Some(measured))
  }
}

fn encode(stamp: &Revision, measured: &Measurement) -> Result<String, Never> {
  let mut record = format!(
    "{}\n{} {}\n",
    stamp.0, measured.lufs.0, measured.peak_dbtp.0
  );

  for (bin, count) in &measured.moments {
    let _written = writeln!(record, "{bin} {count}");
  }

  Ok(record)
}

fn save(path: &Path, record: &str, files: &mut impl Writer) -> Result<(), Never> {
  match whole_with_folders(path, record.as_bytes()).run(files) {
    Ok(()) => {}
    Err(fault) => console_core_logging::warn!("could not save the audio loudness index: {fault}"),
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn read<Services: LoudnessServices>(
  song: &Path,
  root: Option<&Path>,
  work: Work,
  wanted: impl Fn() -> Request,
) -> impl Effect<Option<Measurement>, io::Error, Services> {
  move |services: &mut Services| {
    let path = services.programs().absolute(song)?;
    let opened = Source::open(path, services.files())?;
    let source = match opened {
      Some(opened_source) => opened_source,
      None => return Ok(None),
    };
    let analyser = Program::Ffmpeg.provide().run(services.programs())?;
    let cache = match root {
      Some(at) => {
        let cache = Cache::open(
          at,
          &source,
          Path::new(analyser.get_program()),
          services.files(),
        )?;
        Some(cache)
      }
      None => None,
    };
    let mut driver = Driver {
      song: source,
      cache,
      analyser,
      wanted,
      services,
    };
    let Ok(first) = Index::initialize(&work, None);

    match Index::run_effects(first, 5, &mut driver, |context, effect| {
      let Ok(reply) = context.perform(effect);
      reply
    }) {
      Ok(State::Finished(result)) => result,
      Ok(_) | Err(_) => Err(io::Error::other("audio index did not settle")),
    }
  }
}

impl From<bool> for Stability {
  fn from(matches: bool) -> Self {
    match matches {
      true => Self::Current,
      false => Self::Modified,
    }
  }
}
