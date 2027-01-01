//! Resolve a file revision, then its encoded audio, before decoding for analysis.

mod identity;
mod owners;

use std::cmp::Ordering;
use std::fmt::Write;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use console_operating_system_atomic_writes::{Reader, Writer, filesystem, whole_with_folders};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Program, Programs};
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

enum CacheStep {
  Identify,
  ReadContent,
}

enum State {
  CheckingRevision(Work),
  Lookup(CacheStep, Work, Option<Measurement>),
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

#[doc = "Reject unknown services."]
#[doc = "Owner = one measurement job owns the revision and content lookup"]
#[doc = "Lifetime = 1 turn per cache or decoder reply"]
#[doc = "Cost = 1 operation per turn"]
#[doc = "Failure = return the fault or take the cache miss path"]
#[doc = "Recovery = recheck the revision on the next job"]
#[doc = "Late events = ignore replies outside the current lookup phase"]
#[doc = "Authorize Initialize by measurement driver -> ReadRevision"]
#[doc = "Authorize Content by content reader -> Measure, Save"]
#[doc = "Authorize Identified by audio identifier -> ReadContent, Measure, Save"]
#[doc = "Authorize Measured by decoder -> Save"]
#[doc = "Authorize Revision by revision reader -> Identify, Measure"]
#[doc = "Authorize Saved by cache writer -> none"]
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
    match state {
      State::CheckingRevision(work) => handle_revision(work, reply),
      State::Lookup(step, work, legacy) => handle_lookup(step, work, legacy, reply),
      State::Measuring(key) => handle_measured(key, reply),
      State::Saving => handle_saved(reply),
      State::Finished(saved) => turn(State::Finished(saved), None),
    }
  }
}

fn turn(next: State, effect: Option<Operation>) -> Result<Turn, Never> {
  Ok(Turn {
    state: next,
    effect,
  })
}

fn handle_revision(work: Work, reply: Reply) -> Result<Turn, Never> {
  match reply {
    Reply::Revision(RevisionHit::Current(saved)) => turn(State::Finished(Ok(Some(saved))), None),
    Reply::Revision(RevisionHit::Absent(legacy)) => handle_absent(work, legacy),
    Reply::Revision(RevisionHit::Uncached) => handle_uncached(work),
    Reply::Identified(_) | Reply::Content(..) | Reply::Measured(_) | Reply::Saved(_) => {
      turn(State::CheckingRevision(work), None)
    }
  }
}

fn handle_absent(work: Work, legacy: Option<Measurement>) -> Result<Turn, Never> {
  match work {
    Work::Cached => turn(State::Finished(Ok(legacy)), None),
    Work::Reuse | Work::Measure => turn(
      State::Lookup(CacheStep::Identify, work, legacy),
      Some(Operation::Identify),
    ),
  }
}

fn handle_uncached(work: Work) -> Result<Turn, Never> {
  match work {
    Work::Measure => turn(State::Measuring(None), Some(Operation::Measure)),
    Work::Cached | Work::Reuse => turn(State::Finished(Ok(None)), None),
  }
}

fn handle_lookup(
  step: CacheStep,
  work: Work,
  legacy: Option<Measurement>,
  reply: Reply,
) -> Result<Turn, Never> {
  match step {
    CacheStep::Identify => handle_identifying(work, legacy, reply),
    CacheStep::ReadContent => handle_content(work, legacy, reply),
  }
}

fn handle_identifying(
  work: Work,
  legacy: Option<Measurement>,
  reply: Reply,
) -> Result<Turn, Never> {
  match reply {
    Reply::Identified(Ok(Some(key))) => turn(
      State::Lookup(CacheStep::ReadContent, work, legacy),
      Some(Operation::ReadContent(key)),
    ),
    Reply::Identified(Ok(None)) => on_miss(work, None, legacy),
    Reply::Identified(Err(fault)) => turn(State::Finished(Err(fault)), None),
    Reply::Revision(_) | Reply::Content(..) | Reply::Measured(_) | Reply::Saved(_) => {
      turn(State::Lookup(CacheStep::Identify, work, legacy), None)
    }
  }
}

fn handle_content(work: Work, legacy: Option<Measurement>, reply: Reply) -> Result<Turn, Never> {
  match reply {
    Reply::Content(key, Some(saved)) => {
      turn(State::Saving, Some(Operation::Save(Some(key), saved)))
    }
    Reply::Content(key, None) => on_miss(work, Some(key), legacy),
    Reply::Revision(_) | Reply::Identified(_) | Reply::Measured(_) | Reply::Saved(_) => {
      turn(State::Lookup(CacheStep::ReadContent, work, legacy), None)
    }
  }
}

fn handle_measured(key: Option<AudioKey>, reply: Reply) -> Result<Turn, Never> {
  match reply {
    Reply::Measured(Ok(measured)) => turn(State::Saving, Some(Operation::Save(key, measured))),
    Reply::Measured(Err(fault)) => turn(State::Finished(Err(fault)), None),
    Reply::Revision(_) | Reply::Identified(_) | Reply::Content(..) | Reply::Saved(_) => {
      turn(State::Measuring(key), None)
    }
  }
}

fn handle_saved(reply: Reply) -> Result<Turn, Never> {
  match reply {
    Reply::Saved(saved) => turn(State::Finished(saved), None),
    Reply::Revision(_) | Reply::Identified(_) | Reply::Content(..) | Reply::Measured(_) => {
      turn(State::Saving, None)
    }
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

    Ok(Stability::from(
      (&self.file, &self.stamp) == (&file, &stamp),
    ))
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
      None => {
        let Ok(saved) = legacy_after_miss(self, song, &inode_record, &name, files);
        saved
      }
    })
  }
}

fn legacy_after_miss(
  cache: &Cache<'_>,
  song: &Source,
  inode_record: &Path,
  name: &super::InodeCacheName,
  files: &mut (impl filesystem::FileSystem + Reader),
) -> Result<Option<Measurement>, Never> {
  match filesystem::metadata(inode_record).run(files) {
    Ok(_) => Ok(None),
    Err(fault) => legacy_if_missing(cache, song, name, fault, files),
  }
}

fn legacy_if_missing(
  cache: &Cache<'_>,
  song: &Source,
  name: &super::InodeCacheName,
  fault: io::Error,
  files: &mut (impl filesystem::FileSystem + Reader),
) -> Result<Option<Measurement>, Never> {
  match fault.kind().cmp(&ErrorKind::NotFound) {
    Ordering::Equal => cached_file(&cache.root.join(name), &song.stamp, files),
    Ordering::Less | Ordering::Greater => Ok(None),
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
    match effect {
      Operation::ReadRevision => self.read_revision(),
      Operation::Identify => Ok(Reply::Identified(self.identify())),
      Operation::ReadContent(key) => self.read_content(key),
      Operation::Measure => Ok(Reply::Measured(scan(
        &mut self.analyser,
        &self.song.path,
        &self.wanted,
        self.services,
      ))),
      Operation::Save(key, measured) => Ok(Reply::Saved(self.save(key, measured))),
    }
  }

  fn read_revision(&mut self) -> Result<Reply, Never> {
    let found = match &self.cache {
      Some(cache) => {
        let Ok(found) = cache.revision_hit(&self.song, self.services.files());
        found
      }
      None => RevisionHit::Uncached,
    };

    Ok(Reply::Revision(found))
  }

  fn read_content(&mut self, key: AudioKey) -> Result<Reply, Never> {
    let saved = match &self.cache {
      Some(cache) => {
        let Ok(path) = cache.audio(&key);
        let Ok(found) = cached_file(&path, &cache.analyser, self.services.files());
        found
      }
      None => None,
    };

    Ok(Reply::Content(key, saved))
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
    let _guard = self.lock_cache()?;
    let files = self.services.files();
    let stability = self.song.check(files)?;

    match stability {
      Stability::Current => self.save_current(key, measured),
      Stability::Modified => Ok(None),
    }
  }

  fn lock_cache(&mut self) -> io::Result<Option<File>> {
    match &self.cache {
      Some(cache) => {
        let locked = owners::lock(cache.root, self.services)?;
        Ok(Some(locked))
      }
      None => Ok(None),
    }
  }

  fn save_current(
    &mut self,
    key: Option<AudioKey>,
    measured: Measurement,
  ) -> io::Result<Option<Measurement>> {
    match CacheHeld::from(self.cache.is_some()) {
      CacheHeld::Present => self.save_cached(key, measured),
      CacheHeld::Absent => Ok(Some(measured)),
    }
  }

  fn save_cached(
    &mut self,
    key: Option<AudioKey>,
    measured: Measurement,
  ) -> io::Result<Option<Measurement>> {
    let files = self.services.files();
    let metadata = filesystem::metadata(Path::new(self.analyser.get_program())).run(files)?;
    let Ok(current) = revision(&metadata);
    let same = match &self.cache {
      Some(cache) => current == cache.analyser,
      None => return Ok(Some(measured)),
    };

    match Stability::from(same) {
      Stability::Current => self.write_index(key, measured),
      Stability::Modified => Ok(None),
    }
  }

  fn write_index(
    &mut self,
    key: Option<AudioKey>,
    measured: Measurement,
  ) -> io::Result<Option<Measurement>> {
    let files = self.services.files();
    let cache = match &self.cache {
      Some(cache) => cache,
      None => return Ok(Some(measured)),
    };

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

    match opened {
      Some(source) => read_opened(source, root, work, wanted, services),
      None => Ok(None),
    }
  }
}

fn read_opened<Services: LoudnessServices>(
  source: Source,
  root: Option<&Path>,
  work: Work,
  wanted: impl Fn() -> Request,
  services: &mut Services,
) -> io::Result<Option<Measurement>> {
  let analyser = Program::Ffmpeg.provide().run(services.programs())?;
  let cache = open_cache(root, &source, &analyser, services)?;
  let mut driver = Driver {
    song: source,
    cache,
    analyser,
    wanted,
    services,
  };
  let program = Index::program(work, None, 5, |effect| {
    move |context: &mut Driver<'_, _, _>| context.perform(effect)
  });

  match program.run(&mut driver) {
    Ok(State::Finished(result)) => result,
    Ok(_) | Err(_) => Err(io::Error::other("audio index did not settle")),
  }
}

fn open_cache<'a, Services: LoudnessServices>(
  root: Option<&'a Path>,
  source: &Source,
  analyser: &Command,
  services: &mut Services,
) -> io::Result<Option<Cache<'a>>> {
  match root {
    Some(at) => {
      let cache = Cache::open(
        at,
        source,
        Path::new(analyser.get_program()),
        services.files(),
      )?;
      Ok(Some(cache))
    }
    None => Ok(None),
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

enum CacheHeld {
  Present,
  Absent,
}

impl From<bool> for CacheHeld {
  fn from(held: bool) -> Self {
    match held {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}
