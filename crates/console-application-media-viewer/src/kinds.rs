//! What this panel can show, and what it cannot.
//!
//! Two kinds of thing, and the difference between them is the whole of what
//! the card does differently: a photograph is looked at and a film is watched.
//! One wants zooming and the other wants a transport, and nothing else about
//! the card changes.
//!
//! # The families are not written here
//!
//! Which types are pictures and which are film is this desktop's opinion, and
//! it is already written down once, in `console_application_settings::defaults::KINDS`.
//! Saying it again here would be the fault that entry exists to record: a kind
//! of thing is a family of types, and the type left out of the second copy is
//! the one that opens somewhere surprising.
//!
//! So what is here is the *shape* of the question -- given a type, is this a
//! picture, a film, or nothing this panel knows -- read off the prefix, which
//! is the one thing about a media type that is not this desktop's opinion.
//! `tests/the_families.rs` crosses what this panel's desktop file claims
//! against that list, from both ends, so a type added there and not to the
//! desktop file is a failing test rather than a file that opens in a browser.
//! The Media catalogue retains the original MIME type even if decoding fails.

use console_device_content_types::MimeType;
use console_core_never::Never;
use console_core_words::Words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Kind {
  #[words(says = "picture")]
  Picture,
  #[words(says = "film")]
  Film,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaType {
  kind: Kind,
  mime: MimeType,
}

impl MediaType {
  pub fn from_mime(mime: &MimeType) -> Result<Option<Self>, Never> {
    let Ok(classified) = of(mime);

    Ok(classified.map(|kind| Self {
      kind,
      mime: mime.clone(),
    }))
  }

  pub fn kind(&self) -> Result<Kind, Never> {
    Ok(self.kind)
  }

  pub fn mime(&self) -> Result<&MimeType, Never> {
    Ok(&self.mime)
  }
}

pub fn of(mime: &MimeType) -> Result<Option<Kind>, Never> {
  let Ok(family) = mime.family();

  from_family(family)
}

fn from_family(family: &str) -> Result<Option<Kind>, Never> {
  Ok(
    match (
      family.eq_ignore_ascii_case("image"),
      family.eq_ignore_ascii_case("video"),
    ) {
      (true, true) | (true, false) => Some(Kind::Picture),
      (false, true) => Some(Kind::Film),
      (false, false) => None,
    },
  )
}

pub fn shows(mime: &MimeType) -> Result<Shows, Never> {
  let Ok(of) = of(mime);

  Ok(match of {
    Some(Kind::Picture | Kind::Film) => Shows::It,
    None => Shows::Not,
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
  It,
  Not,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn classify(written: &str) -> Result<Option<Kind>, Never> {
    match MimeType::parse(written) {
      Ok(Some(mime)) => of(&mime),
      Ok(None) => Ok(None),
    }
  }

  #[test]
  fn a_photograph_is_a_picture_and_a_film_is_a_film() {
    assert_eq!(classify("image/jpeg"), Ok(Some(Kind::Picture)));
    assert_eq!(classify("image/png"), Ok(Some(Kind::Picture)));
    assert_eq!(classify("video/mp4"), Ok(Some(Kind::Film)));
    assert_eq!(classify("video/matroska"), Ok(Some(Kind::Film)));
  }

  #[test]
  fn a_type_nothing_here_names_is_still_placed_by_its_prefix() {
    assert_eq!(classify("image/x-canon-cr2"), Ok(Some(Kind::Picture)));
    assert_eq!(classify("video/x-ms-wmv"), Ok(Some(Kind::Film)));
  }

  #[test]
  fn music_and_writing_are_not_this_panels_business() {
    assert_eq!(classify("audio/mpeg"), Ok(None));
    assert_eq!(classify("audio/x-opus+ogg"), Ok(None));
    assert_eq!(classify("text/plain"), Ok(None));
    assert_eq!(classify("inode/directory"), Ok(None));
    assert_eq!(shows(&MimeType::FLAC), Ok(Shows::Not));
  }

  #[test]
  fn the_prefix_is_the_front_of_the_type_and_not_a_word_in_it() {
    assert_eq!(classify("application/vnd.image-thing"), Ok(None));
    assert_eq!(classify("text/video-script"), Ok(None));
    assert_eq!(classify(""), Ok(None));
  }

  #[test]
  fn each_kind_says_what_it_is_in_a_word() {
    assert_eq!(Kind::Picture.says(), Ok("picture"));
    assert_eq!(Kind::Film.says(), Ok("film"));

    for kind in [Kind::Picture, Kind::Film] {
      let Ok(said) = kind.says();

      assert!(!said.is_empty());
      assert_eq!(said, said.to_lowercase(), "said at the top of a sentence");
    }
  }
}
