//! What kind of thing a file is, by the name it has.
//!
//! Three crates asked GTK this -- the files panel for every row it draws, the
//! thumbnails behind it, and the viewer deciding whether a thing is a
//! photograph or a film -- and gio's answer was never gio's. It is
//! shared-mime-info's table, which is on the machine as `globs2`: one line per
//! pattern, a weight, the type it means, and the pattern itself. So the toolkit
//! was a way of reading a file this desktop can read.
//!
//! **The name and not the contents.** gio calls this a fast content type and
//! the word is the argument for it: sniffing the first bytes of two hundred
//! files to draw one folder is work a listing cannot afford, and the name is
//! right for everything a person keeps. What it is wrong for -- a file with no
//! ending, a file named wrongly -- is a row that says the wrong thing rather
//! than a panel that stalls, and the viewer refuses it at the point where it
//! would have to decode it anyway.
//!
//! **Which pattern wins is the spec's order, not the file's.** A literal name
//! beats a pattern (`makefile` is not `*.file`), the longest ending beats a
//! shorter one (`.tar.gz` before `.gz`), and weight breaks what is left. A
//! table read in the order it happens to be written answers `image/jpeg` for
//! one machine's JPEG and `image/jp2` for another's, which is the kind of
//! disagreement nobody finds by reading the code.
//!
//! **A pattern with a `cs` flag is the case-sensitive one**, which is how `*.C`
//! stays C++ while `*.c` is C. Everything else is matched with the name folded
//! down, because a photograph called `BEACH.JPG` is a photograph.
//!
//! `Table::parse` accepts the text of a `globs2` table. It skips records
//! without a numeric weight, a media type, or a pattern.
//! `MimeType` holds a type and subtype as recorded by the database.

#![no_std]
#![forbid(unsafe_code)]

use console_core_iteration::reject::*;

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

use alloc::{
  borrow::Cow,
  collections::{BTreeMap, btree_map::Entry},
  format,
  string::{String, ToString},
  vec::Vec,
};
use core::cmp::Ordering;
#[cfg(feature = "std")]
use std::path::{Path, PathBuf};

#[cfg(feature = "std")]
use console_core_atomic_writes::{Effect, Reader, read_text};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;

#[cfg(feature = "std")]
pub const GLOBS: &str = "/usr/share/mime/globs2";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MimeType(Cow<'static, str>);

impl MimeType {
  pub const PNG: Self = Self(Cow::Borrowed("image/png"));
  pub const JPEG: Self = Self(Cow::Borrowed("image/jpeg"));
  pub const WEBP: Self = Self(Cow::Borrowed("image/webp"));
  pub const GIF: Self = Self(Cow::Borrowed("image/gif"));
  pub const TIFF: Self = Self(Cow::Borrowed("image/tiff"));
  pub const BMP: Self = Self(Cow::Borrowed("image/bmp"));
  pub const AVIF: Self = Self(Cow::Borrowed("image/avif"));
  pub const HEIF: Self = Self(Cow::Borrowed("image/heif"));
  pub const HTML: Self = Self(Cow::Borrowed("text/html"));
  pub const XHTML: Self = Self(Cow::Borrowed("application/xhtml+xml"));
  pub const PLAIN_TEXT: Self = Self(Cow::Borrowed("text/plain"));
  pub const TEXT_WILDCARD: Self = Self(Cow::Borrowed("text/*"));
  pub const MAILTO_HANDLER: Self = Self(Cow::Borrowed("x-scheme-handler/mailto"));
  pub const MAIL_MESSAGE: Self = Self(Cow::Borrowed("message/rfc822"));
  pub const CALENDAR: Self = Self(Cow::Borrowed("text/calendar"));
  pub const HTTPS_HANDLER: Self = Self(Cow::Borrowed("x-scheme-handler/https"));
  pub const HTTP_HANDLER: Self = Self(Cow::Borrowed("x-scheme-handler/http"));
  pub const VIDEO_MP4: Self = Self(Cow::Borrowed("video/mp4"));
  pub const MATROSKA: Self = Self(Cow::Borrowed("video/matroska"));
  pub const X_MATROSKA: Self = Self(Cow::Borrowed("video/x-matroska"));
  pub const WEBM: Self = Self(Cow::Borrowed("video/webm"));
  pub const QUICKTIME: Self = Self(Cow::Borrowed("video/quicktime"));
  pub const AVI: Self = Self(Cow::Borrowed("video/vnd.avi"));
  pub const VIDEO_OGG: Self = Self(Cow::Borrowed("video/ogg"));
  pub const MPEG_AUDIO: Self = Self(Cow::Borrowed("audio/mpeg"));
  pub const FLAC: Self = Self(Cow::Borrowed("audio/flac"));
  pub const OGG_AUDIO: Self = Self(Cow::Borrowed("audio/ogg"));
  pub const OPUS_OGG: Self = Self(Cow::Borrowed("audio/x-opus+ogg"));
  pub const VORBIS_OGG: Self = Self(Cow::Borrowed("audio/x-vorbis+ogg"));
  pub const FLAC_OGG: Self = Self(Cow::Borrowed("audio/x-flac+ogg"));
  pub const MPEG_4_AUDIO: Self = Self(Cow::Borrowed("audio/mp4"));
  pub const AAC: Self = Self(Cow::Borrowed("audio/aac"));
  pub const WAVE: Self = Self(Cow::Borrowed("audio/vnd.wave"));
  pub const DIRECTORY: Self = Self(Cow::Borrowed("inode/directory"));

  pub fn parse(written: &str) -> Result<Option<Self>, Never> {
    let parts = written.split_once('/').reject(|(family, subtype)| {
      !matches!((family.len(), subtype.len()), (1.., 1..))
        || !family.bytes().chain(subtype.bytes()).all(|byte| {
          matches!(
            byte,
            b'!' | b'#'..=b'\'' | b'*' | b'+' | b'-' | b'.' | b'0'..=b'9' |
            b'A'..=b'Z' | b'^'..=b'z' | b'|' | b'~'
          )
        })
    });

    Ok(parts.map(|_| Self(Cow::Owned(written.to_string()))))
  }

  pub fn parts(&self) -> Result<(&str, &str), Never> {
    Ok(match self.0.split_once('/') {
      Some(parts) => parts,
      None => ("", ""),
    })
  }

  pub fn family(&self) -> Result<&str, Never> {
    let Ok((family, _subtype)) = self.parts();

    Ok(family)
  }
}

impl AsRef<str> for MimeType {
  fn as_ref(&self) -> &str {
    &self.0
  }
}

impl core::fmt::Display for MimeType {
  fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    formatter.write_str(self.as_ref())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Letters {
  AsWritten,
  Folded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Pattern {
  weight: u32,
  kind: MimeType,
  letters: Letters,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
  named: BTreeMap<String, Pattern>,
  ending: BTreeMap<String, Pattern>,
  other: Vec<(Glob, Pattern)>,
}

#[cfg(feature = "std")]
#[derive(Debug)]
pub enum TableError {
  Read(PathBuf, std::io::Error),
}

#[cfg(feature = "std")]
impl core::fmt::Display for TableError {
  fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    match self {
      TableError::Read(at, why) => write!(to, "{}: {why}", at.display()),
    }
  }
}

#[cfg(feature = "std")]
impl core::error::Error for TableError {
  fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
    match self {
      TableError::Read(_, fault) => Some(fault),
    }
  }
}

impl Table {
  #[cfg(feature = "std")]
  #[must_use = "this effect does nothing until it is run"]
  pub fn read<Dependency: Reader>(at: &Path) -> impl Effect<Table, TableError, Dependency> {
    move |files: &mut Dependency| {
      let said = match read_text(at).run(files) {
        Ok(said) => said,
        Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
          Ordering::Equal => return Ok(Table::default()),
          Ordering::Less | Ordering::Greater => {
            return Err(TableError::Read(at.to_path_buf(), fault));
          }
        },
      };
      let Ok(table) = Table::parse(&said);

      Ok(table)
    }
  }

  #[cfg(feature = "std")]
  #[must_use = "this effect does nothing until it is run"]
  pub fn here<Dependency: Reader>() -> impl Effect<Table, TableError, Dependency> {
    Table::read(Path::new(GLOBS))
  }

  pub fn of(&self, name: &str) -> Result<Option<&str>, Never> {
    let Ok(found) = self.mime(name);

    Ok(found.map(AsRef::as_ref))
  }

  pub fn mime(&self, name: &str) -> Result<Option<&MimeType>, Never> {
    let folded = name.to_lowercase();
    let spelled = Name {
      written: name,
      folded: &folded,
    };

    let named = self
      .named
      .get(name)
      .reject(|found| found.letters != Letters::AsWritten)
      .or_else(|| {
        self
          .named
          .get(&folded)
          .reject(|found| found.letters != Letters::Folded)
      });

    match named {
      Some(found) => return Ok(Some(&found.kind)),
      None => {}
    }

    let Ok(ending) = self.by_ending(spelled);

    match ending {
      Some(found) => return Ok(Some(found)),
      None => {}
    }

    self.by_pattern(spelled)
  }

  fn by_ending(&self, name: Name<'_>) -> Result<Option<&MimeType>, Never> {
    let mut best: Option<(&str, &Pattern)> = None;

    for (ending, found) in &self.ending {
      let Ok(said) = name.as_matched(found.letters);

      let by_ending_matched = match Matched::from(said.len() > ending.len()) {
        Matched::Yes => Matched::from(said.ends_with(ending.as_str())),
        Matched::No => Matched::No,
      };

      match by_ending_matched {
        Matched::Yes => {}
        Matched::No => continue,
      }

      best = match best {
        Some(had) => match (ending.len(), found.weight).cmp(&(had.0.len(), had.1.weight)) {
          Ordering::Greater => Some((ending, found)),
          Ordering::Equal | Ordering::Less => Some(had),
        },
        None => Some((ending, found)),
      };
    }

    Ok(best.map(|(_, found)| &found.kind))
  }

  fn by_pattern(&self, name: Name<'_>) -> Result<Option<&MimeType>, Never> {
    let mut best: Option<(u32, &MimeType)> = None;

    for (glob, found) in &self.other {
      let Ok(said) = name.as_matched(found.letters);
      let Ok(matched) = glob.matches(said);

      match matched {
        Matched::Yes => {
          let mine = (found.weight, &found.kind);

          best = match best {
            Some(had) => match mine.0.cmp(&had.0) {
              Ordering::Greater => Some(mine),
              Ordering::Equal | Ordering::Less => Some(had),
            },
            None => Some(mine),
          };
        }
        Matched::No => {}
      }
    }

    Ok(best.map(|(_, kind)| kind))
  }
}

#[derive(Debug, Clone, Copy)]
struct Name<'a> {
  written: &'a str,
  folded: &'a str,
}

impl<'a> Name<'a> {
  fn as_matched(&self, letters: Letters) -> Result<&'a str, Never> {
    Ok(match letters {
      Letters::AsWritten => self.written,
      Letters::Folded => self.folded,
    })
  }
}

#[cfg(feature = "std")]
pub fn mime_at<'table>(
  table: &'table Table,
  path: &Path,
) -> Result<Option<&'table MimeType>, Never> {
  match path.file_name().and_then(|name| name.to_str()) {
    Some(name) => table.mime(name),
    None => Ok(None),
  }
}

const AN_ENDING: &str = "*.";

impl Table {
  pub fn parse(said: &str) -> Result<Table, Never> {
    let mut table = Table::default();

    for line in said.lines() {
      let line_2 = line.trim_end();

      match line_2.as_bytes() {
        [] | [b'#', ..] => continue,
        [_, ..] => {}
      }

      let mut parts = line_2.split(':');

      let weight = match parts.next().map(str::parse::<u32>) {
        Some(Ok(weight)) => weight,
        Some(Err(_a_weight_that_is_not_a_number)) => continue,
        None => continue,
      };

      let kind = parts.next();
      let glob = parts.next();
      let Ok(letters) = Self::parse_line(&mut parts);

      let (kind_3, glob_3) = match (kind, glob) {
        (Some(kind_2), Some(glob_2)) => (kind_2, glob_2),
        (None, _) | (_, None) => continue,
      };

      let mime = match MimeType::parse(kind_3) {
        Ok(Some(mime)) => mime,
        Ok(None) => continue,
      };
      let found = Pattern {
        weight,
        kind: mime,
        letters,
      };
      let wild = glob_3.contains(['*', '?', '[']);
      let ending = glob_3
        .strip_prefix(AN_ENDING)
        .reject(|rest| rest.contains(['*', '?', '[']));

      match (wild, ending) {
        (false, _) => {
          let Ok(()) = insert_heaviest(&mut table.named, glob_3.to_string(), found);
        }
        (true, Some(suffix)) => {
          let Ok(()) = insert_heaviest(&mut table.ending, format!(".{suffix}"), found);
        }
        (true, None) => {
          let Ok(read) = Glob::read(glob_3);

          table.other.push((read, found));
        }
      }
    }

    Ok(table)
  }

  fn parse_line(parts: &mut core::str::Split<'_, char>) -> Result<Letters, Never> {
    Ok(match parts.next() {
      Some("cs") => Letters::AsWritten,
      Some(_another_flag) => Letters::Folded,
      None => Letters::Folded,
    })
  }
}

fn insert_heaviest(
  into: &mut BTreeMap<String, Pattern>,
  key: String,
  found: Pattern,
) -> Result<(), Never> {
  match into.entry(key) {
    Entry::Occupied(mut slot) => match found.weight.cmp(&slot.get().weight) {
      Ordering::Greater => {
        slot.insert(found);
      }
      Ordering::Equal | Ordering::Less => {}
    },
    Entry::Vacant(slot) => {
      slot.insert(found);
    }
  }

  Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Matched {
  Yes,
  No,
}

impl From<bool> for Matched {
  fn from(matched: bool) -> Self {
    match matched {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
  Any,
  One,
  Letter(char),
  Class(Vec<char>),
  Unclosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Glob {
  tokens: Vec<Token>,
}

impl Glob {
  fn read(written: &str) -> Result<Glob, Never> {
    let read = iterate(
      (written.chars(), Vec::new()),
      |(mut letters, mut tokens)| {
        let token = match letters.next() {
          Some('*') => Token::Any,
          Some('?') => Token::One,
          Some('[') => match letters.as_str().split_once(']') {
            Some((held, rest)) => {
              let class = Token::Class(held.chars().collect());
              letters = rest.chars();

              class
            }
            None => Token::Unclosed,
          },
          Some(letter) => Token::Letter(letter),
          None => return Ok(Step::Halt(tokens)),
        };

        tokens.push(token);

        Ok(Step::Again((letters, tokens)))
      },
    );

    Ok(Glob {
      tokens: match read {
        Ok(tokens) => tokens,
        Err(Endless) => Vec::new(),
      },
    })
  }

  fn matches(&self, said: &str) -> Result<Matched, Never> {
    let said_2: Vec<char> = said.chars().collect();
    let start = Place {
      at: (&self.tokens, &said_2),
      last_any: None,
    };

    let answered = iterate(start, Place::step);

    Ok(match answered {
      Ok(answer) => answer,
      Err(Endless) => Matched::No,
    })
  }
}

type Along<'a> = (&'a [Token], &'a [char]);

#[derive(Debug, Clone, Copy)]
struct Place<'a> {
  at: Along<'a>,
  last_any: Option<Along<'a>>,
}

impl<'a> Place<'a> {
  fn step(self) -> Result<Step<Place<'a>, Matched>, Never> {
    let Place { at, last_any } = self;

    let (letter, letters_after) = match at.1.split_first() {
      Some(split) => split,
      None => {
        return Ok(Step::Halt(Matched::from(
          at.0.iter().all(|token| *token == Token::Any),
        )));
      }
    };

    let (token, tokens_after) = match at.0.split_first() {
      Some((token, tokens_after)) => (Some(token), tokens_after),
      None => (None, at.0),
    };

    let fits = match token {
      Some(Token::Any) => {
        let at_2 = (tokens_after, at.1);

        return Ok(Step::Again(Place {
          at: at_2,
          last_any: Some(at_2),
        }));
      }
      Some(Token::One) => Matched::Yes,
      Some(Token::Letter(one)) => Matched::from(one == letter),
      Some(Token::Class(held)) => {
        let Ok(inside) = one_of(held, *letter);

        inside
      }
      Some(Token::Unclosed) | None => Matched::No,
    };

    Ok(match (fits, last_any) {
      (Matched::Yes, _) => Step::Again(Place {
        at: (tokens_after, letters_after),
        last_any,
      }),
      (Matched::No, Some((after, from))) => {
        let Ok(from_next) = Self::step_from_next(from);
        let at_3 = (after, from_next);

        Step::Again(Place {
          at: at_3,
          last_any: Some(at_3),
        })
      }
      (Matched::No, None) => Step::Halt(Matched::No),
    })
  }

  fn step_from_next(from: &[char]) -> Result<&[char], Never> {
    Ok(match from.split_first() {
      Some((_, from_next)) => from_next,
      None => from,
    })
  }
}

fn one_of(held: &[char], letter: char) -> Result<Matched, Never> {
  let mut rest = held;

  for _ in held {
    let (matches, after) = match rest {
      [] => break,
      [first, '-', last, after @ ..] => ((*first..=*last).contains(&letter), after),
      [one, after @ ..] => (*one == letter, after),
    };

    match Matched::from(matches) {
      Matched::Yes => return Ok(Matched::Yes),
      Matched::No => rest = after,
    }
  }

  Ok(Matched::No)
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::boxed::Box;
  use core::error::Error;

  const SAID: &str = "# a head\n\
        50:image/jpeg:*.jpg\n\
        50:image/jpeg:*.jpeg\n\
        50:application/gzip:*.gz\n\
        50:application/x-compressed-tar:*.tar.gz\n\
        50:text/x-csrc:*.c:cs\n\
        50:text/x-c++src:*.C:cs\n\
        50:text/x-makefile:makefile\n\
        60:application/x-sharedlib:*.so.[0-9]*\n\
        50:text/x-scons:sconscript.*\n";

  fn table() -> Result<Table, Never> {
    Table::parse(SAID)
  }

  #[test]
  fn an_ending_says_what_a_photograph_is() -> Result<(), Box<dyn Error>> {
    let table = table()?;

    assert_eq!(table.of("beach.jpg"), Ok(Some("image/jpeg")));
    assert_eq!(table.of("beach.jpeg"), Ok(Some("image/jpeg")));

    Ok(())
  }

  #[test]
  fn the_longest_ending_wins_so_an_archive_is_not_its_wrapper() -> Result<(), Box<dyn Error>> {
    let table = table()?;

    assert_eq!(
      table.of("console.tar.gz"),
      Ok(Some("application/x-compressed-tar"))
    );
    assert_eq!(table.of("console.gz"), Ok(Some("application/gzip")));

    Ok(())
  }

  #[test]
  fn a_name_that_is_the_whole_pattern_beats_an_ending() -> Result<(), Box<dyn Error>> {
    let table = table()?;

    assert_eq!(table.of("makefile"), Ok(Some("text/x-makefile")));
    assert_eq!(table.of("Makefile"), Ok(Some("text/x-makefile")));

    Ok(())
  }

  #[test]
  fn a_case_sensitive_pattern_is_the_one_that_tells_two_languages_apart()
  -> Result<(), Box<dyn Error>> {
    let table = table()?;

    assert_eq!(table.of("main.c"), Ok(Some("text/x-csrc")));
    assert_eq!(table.of("main.C"), Ok(Some("text/x-c++src")));

    Ok(())
  }

  #[test]
  fn a_photograph_shouted_is_still_a_photograph() -> Result<(), Box<dyn Error>> {
    let table = table()?;

    assert_eq!(table.of("BEACH.JPG"), Ok(Some("image/jpeg")));

    Ok(())
  }

  #[test]
  fn an_unfamiliar_subtype_keeps_its_family_and_spelling() {
    let Ok(table) = Table::parse("50:image/vnd.example-format:*.example\n");
    let Ok(detected) = table.mime("picture.example");

    assert_eq!(
      detected.map(|mime| (mime.family(), mime.as_ref())),
      Some((Ok("image"), "image/vnd.example-format"))
    );
    assert_eq!(MimeType::parse("image"), Ok(None));
    assert_eq!(MimeType::parse("image/"), Ok(None));
  }

  #[test]
  fn a_pattern_that_is_neither_a_name_nor_an_ending_is_still_matched()
  -> Result<(), Box<dyn Error>> {
    let table = table()?;

    assert_eq!(table.of("libc.so.6"), Ok(Some("application/x-sharedlib")));
    assert_eq!(table.of("sconscript.build"), Ok(Some("text/x-scons")));

    Ok(())
  }

  #[test]
  fn a_glob_goes_back_to_its_last_star_rather_than_giving_up() {
    let matched = |written: &str, said: &str| {
      let Ok(glob) = Glob::read(written);
      let Ok(matched) = glob.matches(said);

      matched
    };

    assert_eq!(matched("*.so.[0-9]*", "libc.so.so.6"), Matched::Yes);
    assert_eq!(matched("a?c*", "abcdef"), Matched::Yes);
    assert_eq!(matched("a?c", "ac"), Matched::No);
    assert_eq!(matched("*[a-c]x", "zzbx"), Matched::Yes);
    assert_eq!(matched("*[a-c]x", "zzdx"), Matched::No);
    assert_eq!(matched("*[ab", "za"), Matched::No);
    assert_eq!(matched("**", ""), Matched::Yes);
  }

  #[test]
  fn a_name_nothing_in_the_table_knows_is_nothing_rather_than_a_guess()
  -> Result<(), Box<dyn Error>> {
    let table = table()?;

    assert_eq!(table.of("notes"), Ok(None));
    assert_eq!(table.of("beach.jpgx"), Ok(None));
    #[cfg(feature = "std")]
    assert_eq!(mime_at(&table, Path::new("/home/someone/notes")), Ok(None));

    Ok(())
  }

  #[cfg(feature = "std")]
  #[test]
  fn an_absent_table_is_empty_and_a_read_failure_keeps_its_kind() -> Result<(), TableError> {
    use std::io::{self, ErrorKind};

    struct ReadError(ErrorKind);

    impl Reader for ReadError {
      fn bytes_up_to(&mut self, _: &Path, _: u64) -> io::Result<Vec<u8>> {
        Err(io::Error::from(self.0))
      }
    }

    let at = Path::new("globs2");
    let empty = Table::read(at).run(&mut ReadError(ErrorKind::NotFound))?;

    assert_eq!(empty, Table::default());
    assert!(matches!(
      Table::read(at).run(&mut ReadError(ErrorKind::PermissionDenied)),
      Err(TableError::Read(path, fault)) if path == at && fault.kind() == ErrorKind::PermissionDenied
    ));

    Ok(())
  }

  #[cfg(feature = "std")]
  #[test]
  fn the_table_the_machine_carries_is_the_one_a_folder_is_read_with() -> Result<(), Box<dyn Error>>
  {
    let here = console_core_atomic_writes::LocalFiles::run(Table::here())?;

    assert_eq!(here.of("beach.jpg"), Ok(Some("image/jpeg")));
    assert_eq!(here.of("song.flac"), Ok(Some("audio/flac")));
    let film = here.of("film.mkv");

    assert!(
      matches!(film, Ok(Some(said)) if said.starts_with("video/") && said.ends_with("matroska")),
      "a film is a film whichever of the two names this machine's table keeps: {film:?}"
    );

    Ok(())
  }
}
