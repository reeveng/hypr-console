//! Host process lifetimes and detached child handles.

use console_core_never::Never;
use std::io;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Output};

use crate::Effect;
#[cfg(unix)]
use console_core_processes::commands::{self, COMMAND_BUDGET, COMMAND_TIMEOUT};

pub trait Children {
  fn try_wait(&mut self, child: &mut Child) -> io::Result<Option<ExitStatus>>;

  fn wait(&mut self, child: &mut Child) -> io::Result<ExitStatus>;

  fn collect(&mut self, child: Child) -> io::Result<Output>;

  fn kill(&mut self, child: &mut Child) -> io::Result<()>;
}

pub struct LocalChildren;

impl LocalChildren {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.run(&mut Self)
  }
}

impl Children for LocalChildren {
  fn try_wait(&mut self, child: &mut Child) -> io::Result<Option<ExitStatus>> {
    child.try_wait()
  }

  #[cfg(unix)]
  fn wait(&mut self, child: &mut Child) -> io::Result<ExitStatus> {
    drop(child.stdin.take());
    commands::wait_child(child, COMMAND_TIMEOUT)
  }

  #[cfg(not(unix))]
  fn wait(&mut self, child: &mut Child) -> io::Result<ExitStatus> {
    child.wait()
  }

  #[cfg(unix)]
  fn collect(&mut self, child: Child) -> io::Result<Output> {
    commands::collect_child(child, COMMAND_BUDGET, &mut commands::IgnoreOutput)
  }

  #[cfg(not(unix))]
  fn collect(&mut self, child: Child) -> io::Result<Output> {
    child.wait_with_output()
  }

  fn kill(&mut self, child: &mut Child) -> io::Result<()> {
    child.kill()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insistence {
  Ask,
  Insist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
  Yes,
  Gone,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Interruption {
  #[default]
  None,
  Requested,
  Insisting,
}

impl Interruption {
  pub fn again(self) -> Result<(Insistence, Interruption), Never> {
    Ok(match self {
      Interruption::None => (Insistence::Ask, Interruption::Requested),
      Interruption::Requested | Interruption::Insisting => {
        (Insistence::Insist, Interruption::Insisting)
      }
    })
  }
}

#[derive(Debug)]
pub struct Detached {
  child: Child,
}

#[must_use]
pub fn let_go() -> impl crate::Effect<Detached, io::Error, Command> {
  |command: &mut Command| {
    let child = command.spawn()?;

    Ok(Detached { child })
  }
}

impl Detached {
  pub fn take_stdin(&mut self) -> Result<Option<ChildStdin>, Never> {
    Ok(self.child.stdin.take())
  }

  pub fn take_stdout(&mut self) -> Result<Option<ChildStdout>, Never> {
    Ok(self.child.stdout.take())
  }

  pub fn take_stderr(&mut self) -> Result<Option<ChildStderr>, Never> {
    Ok(self.child.stderr.take())
  }

  #[must_use]
  pub fn still<Dependency: Children>(&mut self) -> impl Effect<Still, Never, Dependency> {
    move |children: &mut Dependency| still(children.try_wait(&mut self.child))
  }

  #[must_use]
  pub fn try_wait<Dependency: Children>(
    &mut self,
  ) -> impl Effect<Option<ExitStatus>, io::Error, Dependency> {
    move |children: &mut Dependency| children.try_wait(&mut self.child)
  }

  #[must_use]
  pub fn wait<Dependency: Children>(&mut self) -> impl Effect<ExitStatus, io::Error, Dependency> {
    move |children: &mut Dependency| children.wait(&mut self.child)
  }

  #[must_use]
  pub fn wait_with_output<Dependency: Children>(
    self,
  ) -> impl Effect<Output, io::Error, Dependency> {
    move |children: &mut Dependency| children.collect(self.child)
  }

  #[must_use]
  pub fn kill<Dependency: Children>(&mut self) -> impl Effect<(), io::Error, Dependency> {
    move |children: &mut Dependency| children.kill(&mut self.child)
  }

  pub fn id(&self) -> Result<u32, Never> {
    Ok(self.child.id())
  }
}

#[must_use]
pub fn reap<Dependency: Children>(
  started: Vec<Detached>,
) -> impl Effect<Vec<Detached>, Never, Dependency> {
  move |children: &mut Dependency| {
    let mut running = Vec::new();

    for mut one in started {
      let Ok(still) = one.still().run(children);

      match still {
        Still::Running => running.push(one),
        Still::Ended => {}
      }
    }

    Ok(running)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Still {
  Running,
  Ended,
}

fn still(status: io::Result<Option<ExitStatus>>) -> Result<Still, Never> {
  Ok(match status {
    Ok(None) => Still::Running,
    Ok(Some(_ended)) => Still::Ended,
    Err(_unasked) => Still::Ended,
  })
}
