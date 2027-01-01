//! Which books there are, what each is called, and which of them a search
//! means.
//!
//! The books are the files in `~/Books` this reader can open: an EPUB, a PDF,
//! or a comic packed as a CBZ. One folder rather than a walk of the whole
//! home, because a PDF in Downloads is as likely to be a payslip as a novel,
//! and a library is a place somebody put things on purpose. The downloads panel
//! puts what it fetches there, and the files panel opens anything else in
//! place.
//!
//! What a book is called is its own title where it says one and its file's
//! name where it does not. Asking every book for its title means opening every
//! book, which is the library taking a second per hundred books to appear; so
//! `books-catalog` asks once, outside the library, and writes the answers beside the
//! covers it made, and the library reads that one file. A book the catalogue has
//! not reached yet is in the library under its file's name until it has.

use console_core_iteration::reject::*;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::{Effect, Reader, Stored, filesystem};
use console_core_never::Never;
use console_device_locations::Base;
use console_core_search::{Catalogue, Match, Query, Term};

pub const CATALOGUE: &str = "catalog";

pub struct FileName<'a>(Cow<'a, str>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidFileName;

impl std::fmt::Display for InvalidFileName {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    to.write_str("a book or cache name must be a single file name")
  }
}

impl std::error::Error for InvalidFileName {}

impl<'a> FileName<'a> {
  pub fn new(name: &'a str) -> Result<Self, InvalidFileName> {
    match (name, name.find(['/', '\0'])) {
      ("" | "." | "..", _) | (_, Some(_)) => Err(InvalidFileName),
      (_, None) => Ok(Self(Cow::Borrowed(name))),
    }
  }

  pub fn note(title: &str) -> Result<FileName<'static>, Never> {
    let named = title.replace(['/', '\0'], "-");

    Ok(FileName(Cow::Owned(format!("{named}.md"))))
  }
}

impl AsRef<Path> for FileName<'_> {
  fn as_ref(&self) -> &Path {
    Path::new(&*self.0)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
  Publication,
  PortableDocument,
  Comic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
  pub path: PathBuf,
  pub name: String,
  pub format: Format,
  pub title: String,
  pub cover: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueEntry {
  pub title: String,
  pub cover: Option<PathBuf>,
}

pub fn books_folder(home: &Path) -> Result<PathBuf, Never> {
  console_device_locations::books_under(home)
}

#[must_use = "this effect does nothing until it is run"]
pub fn names<Files: filesystem::FileSystem>(
  folder: &Path,
) -> impl Effect<Vec<String>, Never, Files> {
  move |files: &mut Files| {
    let entries = match filesystem::read_directory(folder).run(files) {
      Ok(entries) => entries,
      Err(_unreadable) => return Ok(Vec::new()),
    };

    Ok(
      entries
        .flatten()
        .flat_map(|entry| match entry.file_name().into_string() {
          Ok(name) => Some(name),
          Err(_the_filename_is_not_text) => None,
        })
        .collect(),
    )
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn catalogue<Files: Reader>(
  at: &Path,
) -> impl Effect<BTreeMap<String, CatalogueEntry>, Never, Files> {
  move |files: &mut Files| {
    let Ok(contents) = console_operating_system_atomic_writes::read(at).run(files);

    match contents {
      Stored::Text(text) => read_catalogue(&text),
      Stored::Absent | Stored::Failed(_) => Ok(BTreeMap::new()),
    }
  }
}

pub fn cache_folder(home: &Path) -> Result<PathBuf, Never> {
  let Ok(ours) = Base::Cache.application_under(home);

  Ok(ours.join("books"))
}

pub fn format_of(name: &str) -> Result<Option<Format>, Never> {
  let ending = match name.rsplit_once('.') {
    Some((_, ending)) => ending.to_ascii_lowercase(),
    None => return Ok(None),
  };

  format_of_with_ending(&ending)
}

fn format_of_with_ending(ending: &String) -> Result<Option<Format>, Never> {
  Ok(match ending.as_str() {
    "epub" => Some(Format::Publication),
    "pdf" => Some(Format::PortableDocument),
    "cbz" => Some(Format::Comic),
    _ => None,
  })
}

pub fn read_catalogue(text: &str) -> Result<BTreeMap<String, CatalogueEntry>, Never> {
  let mut found = BTreeMap::new();

  for line in text.lines() {
    let mut parts = line.split('\t');

    match (parts.next(), parts.next(), parts.next()) {
      (Some(name), Some(title), cover) => {
        let cover_3 = cover
          .reject(|cover_2| cover_2.is_empty())
          .map(PathBuf::from);

        found.insert(
          name.to_string(),
          CatalogueEntry {
            title: title.to_string(),
            cover: cover_3,
          },
        );
      }
      (None, _, _) | (_, None, _) => {}
    }
  }

  Ok(found)
}

pub fn written_catalogue(entries: &BTreeMap<String, CatalogueEntry>) -> Result<String, Never> {
  let mut text = String::new();

  for (name, catalogued) in entries {
    let cover = match &catalogued.cover {
      Some(cover) => cover.display().to_string(),
      None => String::new(),
    };

    text.push_str(&format!(
      "{name}\t{}\t{cover}\n",
      catalogued.title.replace(['\t', '\n'], " ")
    ));
  }

  Ok(text)
}

pub fn books(
  folder: &Path,
  names: &[String],
  catalogue: &BTreeMap<String, CatalogueEntry>,
) -> Result<Vec<Book>, Never> {
  let mut books = Vec::new();

  for name in names {
    let file_name = match FileName::new(name) {
      Ok(file_name) => file_name,
      Err(InvalidFileName) => continue,
    };
    let Ok(format) = format_of(name);

    let format_3 = match format {
      Some(format_2) => format_2,
      None => continue,
    };

    let Ok((title, cover)) = books_for_names(catalogue, name);

    books.push(Book {
      path: folder.join(file_name),
      name: name.clone(),
      format: format_3,
      title,
      cover,
    });
  }

  books.sort_by_cached_key(|book| book.title.to_lowercase());

  Ok(books)
}

fn books_for_names(
  catalogue: &BTreeMap<String, CatalogueEntry>,
  name: &str,
) -> Result<(String, Option<PathBuf>), Never> {
  Ok(match catalogue.get(name) {
    Some(catalogued) => (catalogued.title.clone(), catalogued.cover.clone()),
    None => {
      let Ok(title) = console_core_file_names::title(name);

      (title, None)
    }
  })
}

#[derive(Default)]
pub struct Shelf(Catalogue<Book>);

impl Shelf {
  pub fn new(books: Vec<Book>) -> Result<Self, Never> {
    let mut titles = Catalogue::default();

    for book in books {
      let Ok(title) = Term::new(&book.title);
      let Ok(()) = titles.add(book, [title]);
    }

    Ok(Self(titles))
  }

  pub fn search(&self, text: &str) -> Result<Vec<&Book>, Never> {
    let Ok(query) = Query::new(text.trim());
    self.0.matching(&query)
  }
}

pub fn search<'a>(books: &'a [Book], search: &str) -> Result<Vec<&'a Book>, Never> {
  let Ok(query) = Query::new(search.trim());

  Ok(
    books
      .iter()
      .reject(|book| query.matches_text(&book.title) == Ok(Match::Absent))
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn names(text: &[&str]) -> Result<Vec<String>, Never> {
    Ok(text.iter().map(|name| (*name).to_string()).collect())
  }

  #[test]
  fn the_library_can_only_list_children_of_the_books_folder() {
    let Ok(names) = names(&[
      "/manual.pdf",
      "../outside.pdf",
      "nested/edition.epub",
      " manual.pdf",
    ]);
    let Ok(found) = books(Path::new("/b"), &names, &BTreeMap::new());
    let paths: Vec<&Path> = found.iter().map(|book| book.path.as_path()).collect();

    assert_eq!(paths, vec![Path::new("/b/ manual.pdf")]);
  }

  #[test]
  fn the_library_is_the_books_in_the_folder_by_title_and_nothing_else() {
    let mut catalogue = BTreeMap::new();
    catalogue.insert(
      "pg2701.epub".to_string(),
      CatalogueEntry {
        title: "Moby Dick".to_string(),
        cover: Some(PathBuf::from("/c/moby.jpg")),
      },
    );

    let Ok(names) = names(&["pg2701.epub", "notes.txt", "Akira_01.cbz", "manual.PDF"]);
    let Ok(books) = books(Path::new("/b"), &names, &catalogue);
    let titles: Vec<(&str, Format)> = books
      .iter()
      .map(|book| (book.title.as_str(), book.format))
      .collect();

    assert_eq!(
      titles,
      vec![
        ("Akira 01", Format::Comic),
        ("manual", Format::PortableDocument),
        ("Moby Dick", Format::Publication)
      ]
    );
    assert_eq!(
      books.last().and_then(|book| book.cover.clone()),
      Some(PathBuf::from("/c/moby.jpg"))
    );
  }

  #[test]
  fn a_book_downloads_kept_is_on_the_shelf_under_the_title_downloads_showed() {
    let Ok(names) = names(&["Meditations [2680].epub"]);
    let Ok(books) = books(Path::new("/b"), &names, &BTreeMap::new());
    let titles: Vec<&str> = books.iter().map(|book| book.title.as_str()).collect();

    assert_eq!(titles, vec!["Meditations"]);
  }

  #[test]
  fn a_search_is_any_part_of_a_title_in_any_case() {
    let Ok(names) = names(&[
      "The Martian.epub",
      "Moby Dick.epub",
      "Martian Chronicles.pdf",
    ]);
    let Ok(books) = books(Path::new("/b"), &names, &BTreeMap::new());
    let Ok(found) = search(&books, " marTIAN ");
    let titles: Vec<&str> = found.iter().map(|book| book.title.as_str()).collect();

    assert_eq!(titles, vec!["Martian Chronicles", "The Martian"]);
  }

  #[test]
  fn searching_the_shelf_keeps_library_order_across_queries() {
    let Ok(names) = names(&["A Cat.pdf", "Cat.epub", "Other.cbz"]);
    let Ok(books) = books(Path::new("/b"), &names, &BTreeMap::new());
    let Ok(shelf) = Shelf::new(books);
    let Ok(found) = shelf.search(" CAT ");
    let titles: Vec<_> = found.iter().map(|book| book.title.as_str()).collect();
    assert_eq!(titles, ["A Cat", "Cat"]);
    let Ok(all) = shelf.search("  ");
    assert_eq!(all.len(), 3);
    let Ok(none) = shelf.search("dog");
    assert!(none.is_empty());
  }

  #[test]
  fn the_catalogue_is_read_back_as_it_was_written() {
    let mut entries = BTreeMap::new();
    entries.insert(
      "a.epub".to_string(),
      CatalogueEntry {
        title: "A\ttitle".to_string(),
        cover: None,
      },
    );
    entries.insert(
      "b.pdf".to_string(),
      CatalogueEntry {
        title: "B".to_string(),
        cover: Some(PathBuf::from("/c/b.png")),
      },
    );

    let Ok(text) = written_catalogue(&entries);
    let Ok(read) = read_catalogue(&text);

    assert_eq!(
      read.get("a.epub").map(|entry| entry.title.as_str()),
      Some("A title")
    );
    assert_eq!(
      read.get("b.pdf").and_then(|entry| entry.cover.clone()),
      Some(PathBuf::from("/c/b.png"))
    );
  }
}
