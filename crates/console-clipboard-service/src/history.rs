//! In-memory clipboard history and its bounded panel preview.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::collections::VecDeque;

pub use console_clipboard_client::{Capture, MAX_TEXT_BYTES, Preview};
use console_clipboard_client::{PREVIEW_CHARS, PreviewLabel};
use console_content_types::MimeType;
use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

const MAX_ENTRIES: u32 = 40;
const MAX_HISTORY_BYTES: u32 = 32 * 1024 * 1024;
const MAX_IMAGE_BYTES: u32 = 8 * 1024 * 1024;

pub const OWN_OFFER: &str = "application/x-console-clipboard-history";
pub static PNG: MimeType = MimeType::PNG;
const TEXT_TYPES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
static IMAGE_TYPES: [MimeType; 5] = [
  MimeType::PNG,
  MimeType::JPEG,
  MimeType::WEBP,
  MimeType::GIF,
  MimeType::BMP,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
  Text,
  Image(&'static MimeType),
}

impl Format {
  pub fn limit(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Text => MAX_TEXT_BYTES,
      Self::Image(_) => MAX_IMAGE_BYTES,
    })
  }

  pub fn offered(self) -> Result<Vec<&'static str>, Never> {
    Ok(match self {
      Self::Text => TEXT_TYPES.to_vec(),
      Self::Image(mime) => vec![mime.as_ref()],
    })
  }
}

pub fn format(offered: &[String]) -> Result<Option<(Format, &str)>, Never> {
  let private = offered.iter().find(|mime| {
    [
      OWN_OFFER,
      "x-kde-passwordManagerHint",
      "application/x-kde-passwordManagerHint",
    ]
    .into_iter()
    .any(|candidate| mime.eq_ignore_ascii_case(candidate))
  });

  match private {
    Some(_private_offer) => return Ok(None),
    None => {}
  }

  let matching = |name: &str| offered.iter().find(|mime| mime.eq_ignore_ascii_case(name));

  Ok(
    TEXT_TYPES
      .iter()
      .find_map(|name| matching(name).map(|mime| (Format::Text, mime.as_str())))
      .or_else(|| {
        IMAGE_TYPES.iter().find_map(|image| {
          matching(image.as_ref()).map(|wire| (Format::Image(image), wire.as_str()))
        })
      }),
  )
}

#[derive(Clone, PartialEq, Eq)]
pub struct Contents {
  pub format: Format,
  pub bytes: Bytes,
}

impl Contents {
  pub fn length(&self) -> Result<u32, Never> {
    fitted(self.bytes.len())
  }

  fn preview(&self) -> Result<Option<PreviewLabel>, Never> {
    let text = match self.format {
      Format::Text => match std::str::from_utf8(&self.bytes) {
        Ok(text) => text,
        Err(_invalid_utf8) => return Ok(None),
      },
      Format::Image(mime) => {
        let Ok((_family, subtype)) = mime.parts();

        return PreviewLabel::bounded(format!("Image ({})", subtype.to_uppercase()));
      }
    };
    Self::preview_with_text(text)
  }

  fn preview_with_text(text: &str) -> Result<Option<PreviewLabel>, Never> {
    let mut chars = text
      .split_whitespace()
      .flat_map(|word| word.chars().chain([' ']))
      .reject(|letter| letter.is_control());
    let Ok(limit) = index(PREVIEW_CHARS);
    let mut label: String = chars.by_ref().take(limit).collect();
    label.truncate(label.trim_end().len());

    label.extend(chars.find(|letter| *letter != ' ').map(|_| '…'));

    PreviewLabel::bounded(match label.as_str() {
      "" => "Whitespace".to_string(),
      _nonempty => label,
    })
  }
}

struct Entry {
  id: u64,
  label: PreviewLabel,
  contents: Contents,
}

#[derive(Default)]
pub struct History {
  entries: VecDeque<Entry>,
  next: u64,
  bytes: u32,
  pub capture: Capture,
}

impl History {
  pub fn new(capture: Capture, start: u64) -> Result<Self, Never> {
    Ok(Self {
      next: start,
      capture,
      ..Self::default()
    })
  }

  pub fn remember(&mut self, contents: Contents) -> Result<(), Never> {
    match (self.capture, contents.bytes.as_ref()) {
      (Capture::Paused, _) | (Capture::Recording, []) => return Ok(()),
      (Capture::Recording, [_, ..]) => {}
    }

    let Ok(length) = contents.length();
    let Ok(limit) = contents.format.limit();

    match length.cmp(&limit) {
      std::cmp::Ordering::Greater => return Ok(()),
      std::cmp::Ordering::Equal | std::cmp::Ordering::Less => {}
    }

    self.remember_find_map(contents, length)
  }

  fn remember_find_map(&mut self, contents: Contents, length: u32) -> Result<(), Never> {
    let existing = self
      .entries
      .iter()
      .zip(0_u32..)
      .find_map(|(entry, position)| (entry.contents == contents).then_some(position));

    match existing {
      Some(position) => {
        let Ok(_promoted) = self.promote(position);
        return Ok(());
      }
      None => {}
    }

    let Ok(preview) = contents.preview();
    let label = match preview {
      Some(label) => label,
      None => return Ok(()),
    };

    self.next = self.next.wrapping_add(1);
    self.bytes = self.bytes.within_limits_add(length);
    self.entries.push_front(Entry {
      id: self.next,
      label,
      contents,
    });

    self.trim()
  }

  fn trim(&mut self) -> Result<(), Never> {
    let Ok(count) = fitted::<_, u32>(self.entries.len());

    for _ in 0..count {
      let Ok(remaining) = fitted::<_, u32>(self.entries.len());

      match (
        remaining.cmp(&MAX_ENTRIES),
        self.bytes.cmp(&MAX_HISTORY_BYTES),
      ) {
        (Ordering::Greater, _) | (_, Ordering::Greater) => {}
        (Ordering::Less | Ordering::Equal, Ordering::Less | Ordering::Equal) => break,
      }

      match self.entries.pop_back() {
        Some(entry) => {
          let Ok(length) = entry.contents.length();
          self.bytes = self.bytes.within_limits_subtract(length);
        }
        None => break,
      }
    }

    Ok(())
  }

  pub fn previews(&self) -> Result<Vec<Preview>, Never> {
    match self.capture {
      Capture::Paused => return Ok(Vec::new()),
      Capture::Recording => {}
    }

    Ok(
      self
        .entries
        .iter()
        .map(|entry| Preview {
          id: entry.id,
          label: entry.label.clone(),
        })
        .collect(),
    )
  }

  pub fn restore(&mut self, id: u64) -> Result<Option<&Contents>, Never> {
    match self.capture {
      Capture::Paused => return Ok(None),
      Capture::Recording => {}
    }

    let selected = self
      .entries
      .iter()
      .zip(0_u32..)
      .find_map(|(entry, position)| (entry.id == id).then_some(position));

    match selected {
      Some(position) => self.promote(position),
      None => Ok(None),
    }
  }

  fn promote(&mut self, position: u32) -> Result<Option<&Contents>, Never> {
    let Ok(at) = index(position);

    match self.entries.remove(at) {
      Some(entry) => {
        self.entries.push_front(entry);
        Ok(self.entries.front().map(|entry_2| &entry_2.contents))
      }
      None => Ok(None),
    }
  }

  pub fn clear(&mut self) -> Result<(), Never> {
    self.entries.clear();
    self.bytes = 0;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use std::io;

  use super::*;

  fn text(bytes: &[u8]) -> Result<Contents, Never> {
    Ok(Contents {
      format: Format::Text,
      bytes: Bytes::from(bytes.to_vec()),
    })
  }

  #[test]
  #[ignore = "million-item release benchmark"]
  fn million_clipboard_updates() {
    let Ok(mut history) = History::new(Capture::Recording, 0);

    for id in 1..=1_000_000 {
      let Ok(contents) = text(format!("Entry {id}").as_bytes());
      let Ok(()) = history.remember(contents);
    }

    let Ok(previews) = history.previews();
    assert!(
      previews
        .iter()
        .map(|preview| preview.id)
        .eq((999_961..=1_000_000).rev())
    );
    let Ok(missing) = history.restore(999_960);
    assert!(missing.is_none());
    let Ok(oldest) = history.restore(999_961);
    assert_eq!(
      oldest.map(|one| one.bytes.as_ref()),
      Some(b"Entry 999961".as_slice())
    );
    let Ok(()) = history.clear();
    assert_eq!(history.bytes, 0);
  }

  #[test]
  fn preview_and_restore_keep_distinct_payloads_with_the_same_label() -> io::Result<()> {
    let mut history = History::default();
    let Ok(multiline) = text(b"first\nline");
    let Ok(single_line) = text(b"first line");
    let Ok(()) = history.remember(multiline);
    let Ok(()) = history.remember(single_line.clone());
    let Ok(previews) = history.previews();

    let (newest, oldest) = match previews.as_slice() {
      [newest, oldest] => (newest, oldest),
      _unexpected_count => return Err(io::Error::other("expected exactly two previews")),
    };

    assert_eq!(newest.label, oldest.label);

    let Ok(restored) = history.restore(oldest.id);
    let contents = restored.ok_or_else(|| io::Error::other("missing saved multiline text"))?;
    assert_eq!(contents.bytes.as_ref(), b"first\nline");

    let Ok(()) = history.remember(single_line);
    let Ok(current) = history.previews();
    assert_eq!(current.first().map(|preview| preview.id), Some(newest.id));

    Ok(())
  }

  #[test]
  fn privacy_hides_older_entries_and_skips_new_copies() -> io::Result<()> {
    let mut history = History::default();
    let Ok(saved_text) = text(b"saved");
    let Ok(unrecorded) = text(b"secret");
    let Ok(next) = text(b"next");
    let Ok(()) = history.remember(saved_text);
    let Ok(initial) = history.previews();
    let checked_value = initial
      .first()
      .ok_or_else(|| io::Error::other("missing saved preview"))?;
    let saved = checked_value.id;
    history.capture = Capture::Paused;
    let Ok(()) = history.remember(unrecorded);
    let Ok(hidden) = history.previews();
    let Ok(not_restored) = history.restore(saved);
    assert!(hidden.is_empty());
    assert!(not_restored.is_none());

    history.capture = Capture::Recording;
    let Ok(visible) = history.previews();
    let Ok(restored) = history.restore(saved);
    let contents = restored.ok_or_else(|| io::Error::other("missing saved text"))?;
    assert_eq!(visible.len(), 1);
    assert_eq!(contents.bytes.as_ref(), b"saved");
    let Ok(()) = history.clear();
    let Ok(()) = history.remember(next);
    let Ok(cleared) = history.restore(saved);
    assert!(cleared.is_none());

    Ok(())
  }

  #[test]
  fn an_image_offer_keeps_its_wire_spelling_and_has_a_typed_format() {
    let offered = [String::from("Image/JPEG")];

    assert_eq!(
      format(&offered),
      Ok(Some((Format::Image(&MimeType::JPEG), "Image/JPEG")))
    );
    assert_eq!(
      format(&[String::from("UTF8_STRING")]),
      Ok(Some((Format::Text, "UTF8_STRING")))
    );
  }

  #[test]
  fn password_and_own_offers_are_ignored_before_receiving_any_data() {
    let mut offered = vec!["text/plain".to_string()];
    let Ok(ordinary) = format(&offered);
    assert_eq!(ordinary, Some((Format::Text, "text/plain")));

    for mime in [
      "x-kde-passwordManagerHint",
      "application/x-kde-passwordManagerHint",
      OWN_OFFER,
    ] {
      offered.push(mime.to_string());
      let Ok(ignored) = format(&offered);
      assert_eq!(ignored, None);
      offered.pop();
    }
  }
}
