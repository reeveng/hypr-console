//! Choose storage when running the effect. Borrowed messages cannot escape
//! their inputs. Desktop requests that cross a queue use owned messages.

use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Deref;

use console_core_fixed_capacity_vectors::FixedVec;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;

use crate::background_job::{Action, FileOperation, Work};
use crate::{Command, Executable};

pub type OwnedText = String;
pub type Words = Vec<OwnedText>;
pub type OwnedBatch<Text> = Vec<Work<Text>>;
pub type Arguments<'a, S> = <S as Storage<'a>>::List<<S as Storage<'a>>::Text>;
pub type Request<'a, S> = Action<
  <S as Storage<'a>>::Text,
  <S as Storage<'a>>::List<Work<<S as Storage<'a>>::Text>>,
  Arguments<'a, S>,
>;

pub trait Storage<'a> {
  type Text: AsRef<str> + Clone;
  type List<T: Clone>: Deref<Target = [T]>;
  type Error;

  fn text(&mut self, input: &'a str) -> Result<Self::Text, Self::Error>;

  #[doc = "Create an empty list sized for one output per input."]
  fn list_for<T: Clone>(&mut self, inputs: &[impl Sized]) -> Result<Self::List<T>, Self::Error>;

  fn push<T: Clone>(&mut self, list: &mut Self::List<T>, value: T) -> Result<(), Self::Error>;
}

pub struct Owned;

impl Storage<'_> for Owned {
  type Text = String;
  type List<T: Clone> = Vec<T>;
  type Error = Never;

  fn text(&mut self, input: &str) -> Result<String, Never> {
    Ok(String::from(input))
  }

  fn list_for<T: Clone>(&mut self, inputs: &[impl Sized]) -> Result<Vec<T>, Never> {
    Ok(Vec::with_capacity(inputs.len()))
  }

  fn push<T: Clone>(&mut self, list: &mut Vec<T>, value: T) -> Result<(), Never> {
    list.push(value);
    Ok(())
  }
}

#[doc = "Borrow text verbatim and bound the number of items stored inline."]
pub struct Inline<const N: usize>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Full;

impl<'a, const N: usize> Storage<'a> for Inline<N> {
  type Text = &'a str;
  type List<T: Clone> = FixedVec<T, N>;
  type Error = Full;

  fn text(&mut self, input: &'a str) -> Result<&'a str, Full> {
    Ok(input)
  }

  fn list_for<T: Clone>(&mut self, inputs: &[impl Sized]) -> Result<FixedVec<T, N>, Full> {
    (inputs.len() <= N).then(FixedVec::new).ok_or(Full)
  }

  fn push<T: Clone>(&mut self, list: &mut FixedVec<T, N>, value: T) -> Result<(), Full> {
    list.try_push(value).map_err(|_| Full)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn command<'a, S: Storage<'a>>(
  program: Executable,
  words: &'a [&'a str],
) -> impl Effect<Command<Arguments<'a, S>>, S::Error, S> {
  move |store: &mut S| {
    let mut arguments = store.list_for(words)?;

    for word in words {
      let value = store.text(word)?;
      store.push(&mut arguments, value)?;
    }

    Ok(Command { program, arguments })
  }
}

fn file_operation<'a, S: Storage<'a>>(
  store: &mut S,
  operation: FileOperation<&'a str>,
) -> Result<FileOperation<S::Text>, S::Error> {
  match operation {
    FileOperation::ConvertFolder => Ok(FileOperation::ConvertFolder),
    FileOperation::RenderWallpaper => Ok(FileOperation::RenderWallpaper),
    FileOperation::Extract { folder } => store
      .text(folder)
      .map(|name| FileOperation::Extract { folder: name }),
    FileOperation::Copy { into } => store
      .text(into)
      .map(|path| FileOperation::Copy { into: path }),
    FileOperation::Move { into } => store
      .text(into)
      .map(|path| FileOperation::Move { into: path }),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn job<'a, S: Storage<'a>>(work: Work<&'a str>) -> impl Effect<Work<S::Text>, S::Error, S> {
  move |store: &mut S| {
    Ok(match work {
      Work::Download { media, url, title } => {
        let address = store.text(url)?;
        let label = store.text(title)?;
        Work::Download {
          media,
          url: address,
          title: label,
        }
      }
      Work::ConvertMusic => Work::ConvertMusic,
      Work::AnalyzeMusic => Work::AnalyzeMusic,
      Work::Artwork { album, lookup } => {
        let name = store.text(album)?;
        let query = store.text(lookup)?;
        Work::Artwork {
          album: name,
          lookup: query,
        }
      }
      Work::File { path, operation } => {
        let source = store.text(path)?;
        let action = file_operation(store, operation)?;
        Work::File {
          path: source,
          operation: action,
        }
      }
      Work::DictationModel => Work::DictationModel,
      Work::DictationEngine => Work::DictationEngine,
      Work::BrowserDownload {
        id,
        address,
        filename,
      } => {
        let key = store.text(id)?;
        let url = store.text(address)?;
        let name = store.text(filename)?;
        Work::BrowserDownload {
          id: key,
          address: url,
          filename: name,
        }
      }
      Work::Install { package, title } => {
        let name = store.text(package)?;
        let label = store.text(title)?;
        Work::Install {
          package: name,
          title: label,
        }
      }
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn batch<'a, S: Storage<'a>>(
  items: &'a [Work<&'a str>],
) -> impl Effect<Request<'a, S>, S::Error, S> {
  move |store: &mut S| {
    let mut jobs = store.list_for(items)?;

    for item in items {
      let value = job(item.clone()).run(store)?;
      store.push(&mut jobs, value)?;
    }

    Ok(Action::Batch(jobs))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_external_programs::Program;

  #[test]
  fn the_same_command_runs_with_owned_or_bounded_storage() {
    let program = Executable::External(Program::True);
    let words = ["alpha", "beta"];
    let Ok(owned) = command(program, &words).provide_service(Owned).run(&mut ());
    let borrowed = command(program, &words)
      .provide_service(Inline::<2>)
      .run(&mut ());
    assert_eq!(owned.arguments, words);
    assert_eq!(
      borrowed.as_ref().map(|value| value.arguments.as_slice()),
      Ok(words.as_slice())
    );
    assert_eq!(command(program, &words).run(&mut Inline::<1>), Err(Full));
  }

  #[test]
  fn a_full_batch_never_returns_a_partial_request() {
    let items = [
      Work::File {
        path: "a",
        operation: FileOperation::Copy { into: "b" },
      },
      Work::AnalyzeMusic,
    ];
    let request = batch(&items).run(&mut Inline::<2>);
    assert!(matches!(request, Ok(Action::Batch(jobs)) if jobs.as_slice() == items));
    assert_eq!(batch(&items).run(&mut Inline::<1>), Err(Full));
    let Ok(owned) = batch(&items).run(&mut Owned);
    assert!(matches!(owned, Action::Batch(jobs) if jobs.len() == 2));
  }
}
