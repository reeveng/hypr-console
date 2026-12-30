//! Admit the installed executable once and dispatch each invocation in a fresh context.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use console_core_state_machine::{
  identity::{Context, Generation, Program},
  portable::Effect,
};
use console_operating_system_consoleos_file_versions::{FileId, Files, Operation, Path};
use console_operating_system_consoleos_process_supervision::supervise;
use console_operating_system_consoleos_programs::{Candidate, Execution, Fault, Session};
use console_operating_system_consoleos_software::{Kind, Name, Object, Store, StorePath};

pub use console_operating_system_consoleos_file_versions::Content;

pub struct Application {
  session: Session<Content, Execution>,
  path: StorePath,
  program: Program,
}

fn install_image(label: &str, image: Vec<u8>) -> Result<(Store<Content>, StorePath), Fault> {
  console_operating_system_consoleos_login::validate_image(&image)
    .map_err(|_| Fault::NotAProgram)?;
  let Ok(mut software) = Store::new(Content);
  let name = Name::new(String::from(label))?;
  let object = Object {
    kind: Kind::Program,
    references: Default::default(),
    content: image,
  };
  let Ok(path) = software.path(&name, &object);
  software.add(&path, object)?;
  Ok((software, path))
}

impl Application {
  #[doc = "The loader has already compared the installed bytes with the approved generation."]
  pub fn admit(
    program: Program,
    label: &str,
    image: Vec<u8>,
    settings: FileId,
  ) -> Result<Self, Fault> {
    let (software, path) = install_image(label, image)?;
    let Ok(empty) = Files::new(Content);
    let files = empty.apply(&[Operation::Create {
      file: settings,
      at: Path(String::from("settings")),
      bytes: &[],
    }])?;
    let Ok(mut session) = Session::open(software, files);
    let generation = Generation(1);
    session.install(generation, path.clone())?;
    session.admit(Candidate {
      generation,
      program,
      path: &path,
      settings,
      kinds: &[],
    })?;
    let Ok(execution) = session.into_execution();
    Ok(Self {
      session: execution,
      path,
      program,
    })
  }

  #[doc = "Defer launch until the admitted application is supplied by the caller."]
  #[must_use = "run this effect against the admitted application to invoke it"]
  pub fn invocation<Value, Failure>(
    invoke: impl FnOnce(Context, &[u8]) -> Result<Value, Failure>,
  ) -> impl Effect<Result<Value, Failure>, Fault, Self> {
    move |app: &mut Self| supervise(app.program, &app.path, invoke).run(&mut app.session)
  }

  pub fn run<Value, Failure>(
    &mut self,
    invoke: impl FnOnce(Context, &[u8]) -> Result<Value, Failure>,
  ) -> Result<Result<Value, Failure>, Fault> {
    Self::invocation(invoke).run(self)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_never::Never;

  #[test]
  fn cancelled_and_refused_launches_consume_no_context() -> Result<(), Fault> {
    assert!(matches!(
      Application::admit(Program(1), "calc", Vec::new(), FileId([1; 16])),
      Err(Fault::NotAProgram)
    ));
    let mut app = Application::admit(Program(1), "calc", alloc::vec![42], FileId([1; 16]))?;
    let invoke = |context, _: &[u8]| Ok::<_, Never>(context);
    drop(Application::invocation(invoke));
    let refused = supervise(Program(2), &app.path, invoke).run(&mut app.session);
    assert_eq!(refused, Err(Fault::UnknownProgram));
    assert_eq!(
      Application::invocation(invoke).run(&mut app),
      Ok(Ok(Context(1)))
    );
    Ok(())
  }

  #[test]
  fn denied_executable_is_reaped_without_dispatch() -> Result<(), Fault> {
    let mut app = Application::admit(Program(1), "calc", alloc::vec![42], FileId([1; 16]))?;
    let mut denied = app.path.clone();
    let other = Name::new(String::from("other"))?;
    denied.name = other;
    let result =
      supervise(app.program, &denied, |context, _| Ok::<_, Never>(context)).run(&mut app.session);
    assert_eq!(result, Err(Fault::Denied));
    assert_eq!(app.session.join(Context(1)), Err(Fault::NotRunning));
    assert_eq!(
      app.run(|context, _| Ok::<_, Never>(context)),
      Ok(Ok(Context(2)))
    );
    Ok(())
  }

  #[test]
  fn a_failed_invocation_is_reaped_before_the_next_one() -> Result<(), Fault> {
    let mut app = Application::admit(Program(1), "calc", alloc::vec![42], FileId([1; 16]))?;
    let first = app.run(|context, _| Err::<(), _>(context))?;
    assert_eq!(first, Err(Context(1)));
    assert_eq!(app.session.join(Context(1)), Err(Fault::NotRunning));
    let second = app.run(|context, image| {
      assert_eq!(image, &[42]);
      Ok::<_, Never>(context)
    })?;
    let Ok(live) = second;
    assert_ne!(first, Err(live));
    assert_eq!(app.session.join(live), Err(Fault::NotRunning));
    Ok(())
  }
}
