//! Admit the installed executable once and dispatch each invocation in a fresh context.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use console_core_checksums::sha256::Sha256;
use console_core_never::Never;
use console_core_state_machine::identity::{Context, Generation, Program};
use console_kernel::files::{ContentHash, Digest, FileId, Files, Operation, Path};
use console_kernel::programs::{Candidate, Fault, Session};
use console_kernel::software::{Kind, Name, Object, Store, StorePath};
use console_operating_system_consoleos_process_supervision::execute;

#[derive(Clone)]
pub struct Content;

impl Digest for Content {
  fn digest_parts<'a>(
    &self,
    parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never> {
    let mut hash = Sha256::default();

    for part in parts {
      let Ok(()) = hash.update(part);
    }

    let Ok(bytes) = hash.finalize();
    Ok(ContentHash(bytes))
  }
}

pub struct Application {
  session: Session<Content>,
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
      bytes: Vec::new(),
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
    Ok(Self {
      session,
      path,
      program,
    })
  }

  pub fn run<Value, Failure>(
    &mut self,
    invoke: impl FnOnce(Context, &[u8]) -> Result<Value, Failure>,
  ) -> Result<Result<Value, Failure>, Fault> {
    execute(&mut self.session, self.program, &self.path, invoke)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_failed_invocation_is_reaped_before_the_next_one() -> Result<(), Fault> {
    let mut app = Application::admit(Program(1), "calc", alloc::vec![42], FileId([1; 16]))?;
    let first = app.run(|context, _| Err::<(), _>(context))?;
    let second = app.run(|context, image| {
      assert_eq!(image, &[42]);
      Ok::<_, Never>(context)
    })?;
    let Ok(live) = second;
    assert_ne!(first, Err(live));
    assert_eq!(app.session.generation_of(live), Err(Fault::NotRunning));
    Ok(())
  }
}
