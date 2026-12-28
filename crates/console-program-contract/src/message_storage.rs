//! Choose storage when running the effect. Borrowed messages cannot escape
//! their inputs. Desktop requests that cross a queue use owned messages.

use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Deref;

use console_core_fixed_capacity_vectors::FixedVec;
use console_core_never::Never;
use console_core_state_machine::portable::Effect;

use crate::background_job::{Action, DownloadJob, FileOperation, Work};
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

#[doc = "Cumulative limits on owned message construction. Each nonempty buffer"]
#[doc = "requests one allocation. List bytes include the element slots. Text bytes"]
#[doc = "count the UTF-8 data separately. Dropping a message does not refund work."]
#[doc = "Allocator overhead and subsequent copies outside this provider are excluded."]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgeted {
  pub allocations_left: u32,
  pub bytes_left: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageError {
  AllocationLimit,
  ByteLimit,
  ReservationFailed,
  ListFull,
}

impl Budgeted {
  fn reserve<Buffer>(
    &mut self,
    buffer: &mut Buffer,
    bytes: u64,
    allocate: impl FnOnce(&mut Buffer) -> Result<(), alloc::collections::TryReserveError>,
  ) -> Result<(), StorageError> {
    match bytes {
      0 => return Ok(()),
      1.. => {}
    }

    let allocations = self
      .allocations_left
      .checked_sub(1)
      .ok_or(StorageError::AllocationLimit)?;
    let remaining = self
      .bytes_left
      .checked_sub(bytes)
      .ok_or(StorageError::ByteLimit)?;
    allocate(buffer).map_err(|_| StorageError::ReservationFailed)?;

    self.allocations_left = allocations;
    self.bytes_left = remaining;
    Ok(())
  }
}

impl Storage<'_> for Budgeted {
  type Text = String;
  type List<T: Clone> = Vec<T>;
  type Error = StorageError;

  fn text(&mut self, input: &str) -> Result<String, StorageError> {
    let mut owned = String::new();
    let bytes = u64::try_from(input.len()).map_err(|_| StorageError::ByteLimit)?;
    self.reserve(&mut owned, bytes, |buffer| {
      buffer.try_reserve_exact(input.len())
    })?;
    owned.push_str(input);
    Ok(owned)
  }

  fn list_for<T: Clone>(&mut self, inputs: &[impl Sized]) -> Result<Vec<T>, StorageError> {
    let mut list = Vec::new();
    let layout =
      core::alloc::Layout::array::<T>(inputs.len()).map_err(|_| StorageError::ByteLimit)?;
    let bytes = u64::try_from(layout.size()).map_err(|_| StorageError::ByteLimit)?;
    self.reserve(&mut list, bytes, |buffer| {
      buffer.try_reserve_exact(inputs.len())
    })?;
    Ok(list)
  }

  fn push<T: Clone>(&mut self, list: &mut Vec<T>, value: T) -> Result<(), StorageError> {
    (list.len() < list.capacity())
      .then_some(())
      .ok_or(StorageError::ListFull)?;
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
  move |store: &mut S| match work {
    Work::BuiltIn(task) => Ok(Work::BuiltIn(task)),
    Work::Download(task) => store_download(store, task).map(Work::Download),
    Work::Artwork { album, lookup } => {
      store_pair(store, (album, lookup)).map(|(stored, key)| Work::Artwork {
        album: stored,
        lookup: key,
      })
    }
    Work::Install { package, title } => {
      store_pair(store, (package, title)).map(|(stored, label)| Work::Install {
        package: stored,
        title: label,
      })
    }
    Work::File { path, operation } => store_file(store, path, operation),
  }
}

fn store_pair<'a, S: Storage<'a>>(
  store: &mut S,
  (first, second): (&'a str, &'a str),
) -> Result<(S::Text, S::Text), S::Error> {
  let left = store.text(first)?;
  let right = store.text(second)?;

  Ok((left, right))
}

fn store_file<'a, S: Storage<'a>>(
  store: &mut S,
  path: &'a str,
  operation: FileOperation<&'a str>,
) -> Result<Work<S::Text>, S::Error> {
  let source = store.text(path)?;
  let action = file_operation(store, operation)?;

  Ok(Work::File {
    path: source,
    operation: action,
  })
}

fn store_download<'a, S: Storage<'a>>(
  store: &mut S,
  task: DownloadJob<&'a str>,
) -> Result<DownloadJob<S::Text>, S::Error> {
  Ok(match task {
    DownloadJob::Media { media, url, title } => {
      let (address, label) = store_pair(store, (url, title))?;

      DownloadJob::Media {
        media,
        url: address,
        title: label,
      }
    }
    DownloadJob::Browser {
      id,
      address,
      filename,
    } => {
      let key = store.text(id)?;
      let (url, name) = store_pair(store, (address, filename))?;

      DownloadJob::Browser {
        id: key,
        address: url,
        filename: name,
      }
    }
  })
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
  fn owned_commands_reserve_one_list_and_only_nonempty_text() -> Result<(), StorageError> {
    let program = Executable::External(Program::True);
    let words = ["alpha", "", "β"];
    let bytes = u64::try_from(size_of::<[String; 3]>()).map_err(|_| StorageError::ByteLimit)?;
    let bytes_left = bytes.checked_add(7).ok_or(StorageError::ByteLimit)?;
    let mut store = Budgeted {
      allocations_left: 3,
      bytes_left,
    };
    let request = command(program, &words).run(&mut store)?;
    assert_eq!(request.arguments, words);
    assert_eq!(
      store,
      Budgeted {
        allocations_left: 0,
        bytes_left: 0
      }
    );
    assert_eq!(store.text(""), Ok(String::new()));
    assert_eq!(store.text("x"), Err(StorageError::AllocationLimit));
    Ok(())
  }

  #[test]
  fn a_refusal_keeps_the_unused_allowance_and_never_grows_a_full_list() {
    let mut store = Budgeted {
      allocations_left: 1,
      bytes_left: 3,
    };
    assert_eq!(store.text("four"), Err(StorageError::ByteLimit));
    assert_eq!(store.push(&mut Vec::new(), 5), Err(StorageError::ListFull));
    assert_eq!(store.text("abc"), Ok(String::from("abc")));
    assert_eq!(
      store,
      Budgeted {
        allocations_left: 0,
        bytes_left: 0
      }
    );
  }

  #[test]
  fn a_full_batch_never_returns_a_partial_request() {
    let items = [
      Work::File {
        path: "a",
        operation: FileOperation::Copy { into: "b" },
      },
      Work::BuiltIn(crate::background_job::BuiltInJob::AnalyzeMusic),
    ];
    let request = batch(&items).run(&mut Inline::<2>);
    assert!(matches!(request, Ok(Action::Batch(jobs)) if jobs.as_slice() == items));
    assert_eq!(batch(&items).run(&mut Inline::<1>), Err(Full));
    let mut list_and_source = Budgeted {
      allocations_left: 2,
      bytes_left: u64::MAX,
    };
    assert_eq!(
      batch(&items).run(&mut list_and_source),
      Err(StorageError::AllocationLimit)
    );
    assert_eq!(list_and_source.allocations_left, 0);
    let Ok(owned) = batch(&items).run(&mut Owned);
    assert!(matches!(owned, Action::Batch(jobs) if jobs.len() == 2));
  }
}
