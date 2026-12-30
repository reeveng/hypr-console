//! What the library knows about each book: its title and its cover.
//!
//!     books-catalog
//!
//! Outside the library, like `panel-pictures` and for the same reason: asking a book
//! its title means opening it, and a cover means unpacking a picture out of it
//! or drawing a first page. The library starts this for the books
//! it has not seen, goes on drawing them under their file names, and reads the
//! catalogue again when it has been written.
//!
//! An EPUB's cover is the picture it names as one, written out as it was
//! packed. A comic's is its first page. A PDF's is its first page drawn,
//! because that is what a PDF's cover is. The pictures are written
//! whole into the cache and the panel's picture store decodes them at the size
//! a cover is drawn, the same way it does every thumbnail on this machine.
//!
//! A book that leaves the folder leaves the catalogue, with its cover.

use console_core_atomic_writes::LocalFiles;
use console_core_places::LocalPlaces;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_application_books::library::{
  self, CatalogueEntry, FileName, Format, InvalidFileName,
};
use console_application_books::open;
use console_application_books::portable_document::{self, Scale};
use console_core_never::Never;

const COVER_TALL: u32 = 900;

fn main() -> ExitCode {
  let Ok(home) = LocalPlaces::run(console_core_places::home());

  let home_3 = match home {
    Some(home_2) => home_2,
    None => {
      eprintln!("books-catalog: HOME is not set, so there is no Books folder to read");

      return ExitCode::FAILURE;
    }
  };

  match update_catalogue(&home_3) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("books-catalog: {fault}");

      ExitCode::FAILURE
    }
  }
}

#[derive(Debug)]
enum CatalogueError {
  Folder(PathBuf, std::io::Error),
  Written(console_core_atomic_writes::Unwritten),
}

impl std::fmt::Display for CatalogueError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      CatalogueError::Folder(at, fault) => write!(to, "{}: {fault}", at.display()),
      CatalogueError::Written(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::error::Error for CatalogueError {}

fn update_catalogue(home: &Path) -> Result<(), CatalogueError> {
  let Ok(folder) = library::books_folder(home);
  let Ok(cache) = library::cache_folder(home);
  let covers = cache.join("covers");
  let at = cache.join(library::CATALOGUE);

  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    &covers,
  ))
  .map_err(|fault| CatalogueError::Folder(covers.clone(), fault))?;

  let Ok(mut catalogue) = LocalFiles::run(library::catalogue(&at));
  let Ok(names) = LocalFiles::run(library::names(&folder));
  let Ok(books) = library::books(&folder, &names, &BTreeMap::new());

  let present: std::collections::BTreeSet<&String> = names.iter().collect();

  catalogue.retain(|name, _| present.contains(name));

  let Ok(()) = add_missing(&books, &covers, &mut catalogue);
  let Ok(text) = library::written_catalogue(&catalogue);

  LocalFiles::run(console_core_atomic_writes::whole(&at, text.as_bytes()))
    .map_err(CatalogueError::Written)
}

#[cfg_attr(
  dylint_lib = "explicit029_no_asking_per_item",
  allow(
    explicit029_no_asking_per_item,
    reason = "a catalogue is a walk over the books the library has not seen, opening each one; that is the whole of the work this program exists to do off the library.s loop, and it is done once per book rather than once per opening"
  )
)]
fn add_missing(
  books: &[library::Book],
  covers: &Path,
  catalogue: &mut BTreeMap<String, CatalogueEntry>,
) -> Result<(), Never> {
  for book in books {
    match catalogue.entry(book.name.clone()) {
      std::collections::btree_map::Entry::Occupied(_) => {}
      std::collections::btree_map::Entry::Vacant(slot) => {
        let Ok(found) = entry(book, covers);

        slot.insert(found);
      }
    }
  }

  Ok(())
}

fn entry(book: &library::Book, covers: &Path) -> Result<CatalogueEntry, Never> {
  let read = match book.format {
    Format::Publication => from_publication(book, covers),
    Format::Comic => from_comic(book, covers),
    Format::PortableDocument => from_portable_document(book, covers),
  };

  Ok(match read {
    Ok(entry) => entry,
    Err(fault) => {
      eprintln!("books-catalog: {}: {fault}", book.path.display());

      CatalogueEntry {
        title: book.title.clone(),
        cover: None,
      }
    }
  })
}

fn write_cover(
  covers: &Path,
  book: &library::Book,
  cover: CoverImage<'_>,
) -> Result<Option<PathBuf>, Never> {
  let Ok(ending) = open::extension(cover.name);
  let at = match cover_path(covers, book, &ending) {
    Ok(at) => at,
    Err(InvalidFileName) => return Ok(None),
  };

  Ok(
    match LocalFiles::run(console_core_atomic_writes::whole(&at, cover.bytes)) {
      Ok(()) => Some(at),
      Err(fault) => {
        eprintln!("books-catalog: {fault}");

        None
      }
    },
  )
}

fn cover_path(
  covers: &Path,
  book: &library::Book,
  ending: &str,
) -> Result<PathBuf, InvalidFileName> {
  let file_name = format!("{}.{ending}", book.name);
  let checked = FileName::new(&file_name)?;

  Ok(covers.join(checked))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CoverImage<'a> {
  name: &'a str,
  bytes: &'a [u8],
}

fn archive_cover(
  archive: &open::Archive,
  name: Option<&str>,
  covers: &Path,
  book: &library::Book,
) -> Result<Option<PathBuf>, open::BookError> {
  let named = match name {
    Some(named) => named,
    None => return Ok(None),
  };
  let bytes = archive.extract(named)?;
  let Ok(written) = write_cover(
    covers,
    book,
    CoverImage {
      name: named,
      bytes: &bytes,
    },
  );
  Ok(written)
}

fn from_publication(
  book: &library::Book,
  covers: &Path,
) -> Result<CatalogueEntry, open::BookError> {
  let opened = open::publication(&book.path)?;

  let title = match &opened.publication.title {
    Some(title) => title.clone(),
    None => book.title.clone(),
  };

  let cover = archive_cover(
    &opened.archive,
    opened.publication.cover.as_deref(),
    covers,
    book,
  )?;

  Ok(CatalogueEntry { title, cover })
}

fn from_comic(book: &library::Book, covers: &Path) -> Result<CatalogueEntry, open::BookError> {
  let opened = open::comic(&book.path)?;

  let cover = archive_cover(
    &opened.archive,
    opened.pages.first().map(String::as_str),
    covers,
    book,
  )?;

  Ok(CatalogueEntry {
    title: book.title.clone(),
    cover,
  })
}

fn from_portable_document(
  book: &library::Book,
  covers: &Path,
) -> Result<CatalogueEntry, open::BookError> {
  let png = match cover_path(covers, book, "png") {
    Ok(png) => png,
    Err(InvalidFileName) => {
      return Ok(CatalogueEntry {
        title: book.title.clone(),
        cover: None,
      });
    }
  };
  from_png(book, png)
}

fn from_png(book: &library::Book, png: PathBuf) -> Result<CatalogueEntry, open::BookError> {
  let document =
    console_core_atomic_writes::LocalFiles::run(portable_document::opened(&book.path))
      .map_err(|fault| open::BookError::Document(book.path.clone(), fault))?;
  let drawn = document
    .png(0, Scale::Tall(COVER_TALL))
    .map_err(|fault| open::BookError::Document(book.path.clone(), fault))?;

  let cover =
    match drawn.map(|bytes| LocalFiles::run(console_core_atomic_writes::whole(&png, &bytes))) {
      Some(Ok(())) => Some(png),
      Some(Err(fault)) => {
        eprintln!("books-catalog: {fault}");

        None
      }
      None => None,
    };

  Ok(CatalogueEntry {
    title: book.title.clone(),
    cover,
  })
}
