//! Host resources supplied when loudness analysis runs.

use std::fs::{File, TryLockError};
use std::io;
use std::process::{Command, ExitStatus};

use console_operating_system_atomic_writes::{LocalFiles, Reader, Writer, filesystem::FileSystem};
use console_device_external_programs::{LocalPrograms, Programs};
use console_device_locations::{LocalPlaces, Locations};
use console_operating_system_processes::pipe::{LocalPipes, PipeService};
use console_operating_system::program_lifetime::{BoundToParent, alongside};
use console_operating_system_waiting::clock::LiveClock;

use super::Effect;

pub trait LoudnessServices {
  type Places: Locations;
  type Files: FileSystem + Reader + Writer;
  type Programs: Programs;
  type Pipes: PipeService;

  fn places(&mut self) -> &mut Self::Places;

  fn files(&mut self) -> &mut Self::Files;

  fn programs(&mut self) -> &mut Self::Programs;

  fn pipes(&mut self) -> &mut Self::Pipes;

  fn lock(&mut self, file: &File) -> io::Result<()>;

  fn try_lock(&mut self, file: &File) -> Result<(), TryLockError>;

  fn try_lock_shared(&mut self, file: &File) -> Result<(), TryLockError>;

  fn start_child(&mut self, command: &mut Command) -> io::Result<BoundToParent>;

  fn wait_for_child(&mut self, child: &mut BoundToParent) -> io::Result<ExitStatus>;
}

pub struct LocalLoudness {
  places: LocalPlaces,
  files: LocalFiles,
  programs: LocalPrograms,
  pipes: LocalPipes,
}

impl LocalLoudness {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| {
      Ok(Self {
        places: LocalPlaces,
        files: LocalFiles,
        programs: LocalPrograms,
        pipes: LocalPipes,
      })
    }
  }
}

impl LoudnessServices for LocalLoudness {
  type Places = LocalPlaces;
  type Files = LocalFiles;
  type Programs = LocalPrograms;
  type Pipes = LocalPipes;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn programs(&mut self) -> &mut Self::Programs {
    &mut self.programs
  }

  fn pipes(&mut self) -> &mut Self::Pipes {
    &mut self.pipes
  }

  fn lock(&mut self, file: &File) -> io::Result<()> {
    file.lock()
  }

  fn try_lock(&mut self, file: &File) -> Result<(), TryLockError> {
    file.try_lock()
  }

  fn try_lock_shared(&mut self, file: &File) -> Result<(), TryLockError> {
    file.try_lock_shared()
  }

  fn start_child(&mut self, command: &mut Command) -> io::Result<BoundToParent> {
    alongside().run(command)
  }

  fn wait_for_child(&mut self, child: &mut BoundToParent) -> io::Result<ExitStatus> {
    LiveClock::run(child.wait())
  }
}
