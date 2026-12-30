//! Each effect borrows its inputs and calls the provider at most once.
//! Providers check all live grants at use and compare the affected versions
//! at commit. They reserve storage and bound each operation before accepting it.

use super::{Classify, Effect, File, Named, Opened, Operation, PlatformError, Version, named};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ItemKind {
  File,
  Directory,
}

#[doc = "A child identity discovered by lookup. Opening it still requires a grant."]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Item {
  pub file: File,
  pub kind: ItemKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectoryEntry<'a> {
  pub item: Item,
  pub name: &'a str,
}

pub trait DirectoryListing {
  type Error: Classify;

  fn next_child<'a>(
    &mut self,
    parent: Opened,
    after: Option<File>,
    name: &'a mut [u8],
  ) -> Result<Option<DirectoryEntry<'a>>, Self::Error>;
}

#[doc = "Read one live child in identity order. Supply the previous file as the"]
#[doc = "exclusive lower bound. A short buffer must leave the name untouched."]
#[must_use = "run the effect to discover one child"]
pub fn next_child<'a, P: DirectoryListing>(
  parent: Opened,
  after: Option<File>,
  name: &'a mut [u8],
) -> impl Effect<Option<DirectoryEntry<'a>>, PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    let output = name;
    provider
      .next_child(parent, after, output)
      .map_err(|source| PlatformError::from(("FileSystem", "next_child", source)))
  }
}

pub trait ItemCreating {
  type Error: Classify;

  fn create(
    &mut self,
    parent: Opened,
    name: &str,
    kind: ItemKind,
    contents: &[u8],
  ) -> Result<Version, Self::Error>;
}

#[must_use = "run the effect to create a child in the opened directory"]
pub fn create<P: ItemCreating>(
  parent: Opened,
  name: &str,
  kind: ItemKind,
  contents: &[u8],
) -> impl Effect<Version, PlatformError<P::Error>, P> {
  named(
    Named {
      method: "create",
      component: name,
    },
    move |provider: &mut P, component| provider.create(parent, component, kind, contents),
  )
}

pub trait ItemCopying {
  type Error: Classify;

  fn duplicate(
    &mut self,
    source: Opened,
    parent: Opened,
    name: &str,
  ) -> Result<Version, Self::Error>;
}

#[must_use = "run the effect to copy the opened version into the destination directory"]
pub fn duplicate<P: ItemCopying>(
  source: Opened,
  parent: Opened,
  name: &str,
) -> impl Effect<Version, PlatformError<P::Error>, P> {
  named(
    Named {
      method: "duplicate",
      component: name,
    },
    move |provider: &mut P, component| provider.duplicate(source, parent, component),
  )
}

pub trait ItemMoving {
  type Error: Classify;

  fn move_to(&mut self, document: Opened, parent: Opened, name: &str) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to move the opened item into the destination directory"]
pub fn move_to<P: ItemMoving>(
  document: Opened,
  parent: Opened,
  name: &str,
) -> impl Effect<(), PlatformError<P::Error>, P> {
  named(
    Named {
      method: "move_to",
      component: name,
    },
    move |provider: &mut P, component| provider.move_to(document, parent, component),
  )
}

pub trait ItemRemoving {
  type Error: Classify;

  fn remove(&mut self, document: Opened) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to remove the opened item"]
pub fn remove<P: ItemRemoving>(document: Opened) -> impl Effect<(), PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    provider
      .remove(document)
      .map_err(|source| PlatformError::from(("FileSystem", "remove", source)))
  }
}

pub trait ItemLookup {
  type Error: Classify;

  fn lookup(&mut self, parent: Opened, name: &str) -> Result<Item, Self::Error>;
}

#[must_use = "run the effect to look up a child of the opened directory"]
pub fn lookup<P: ItemLookup>(
  parent: Opened,
  name: &str,
) -> impl Effect<Item, PlatformError<P::Error>, P> {
  named(
    Named {
      method: "lookup",
      component: name,
    },
    move |provider: &mut P, component| provider.lookup(parent, component),
  )
}

#[doc = "Query the receipt for this document and save operation without repeating the write."]
pub trait SaveReceipts {
  type Error: Classify;

  fn receipt(
    &mut self,
    document: Opened,
    operation: Operation,
  ) -> Result<Option<Version>, Self::Error>;
}

#[must_use = "run the effect to check whether the save committed"]
pub fn receipt<P: SaveReceipts>(
  document: Opened,
  operation: Operation,
) -> impl Effect<Option<Version>, PlatformError<P::Error>, P> {
  move |provider: &mut P| {
    provider
      .receipt(document, operation)
      .map_err(|source| PlatformError::from(("FileSystem", "receipt", source)))
  }
}
