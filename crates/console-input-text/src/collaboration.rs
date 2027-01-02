//! Presence belongs to the current document. Positions on the wire count
//! graphemes. Internally keep byte anchors through edits, including IME
//! commits and history replay. Snap to whole clusters when displaying them.

use crate::{Row, TextArea, boundaries};
use alloc::{string::String, vec::Vec};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use core::cmp::Ordering;
use core::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Collaborator<'a> {
  pub label: &'a str,
  pub hue: u16,
  pub anchor: u32,
  pub head: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidPresence {
  Capacity,
  Label,
  Position,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Mark {
  label: String,
  hue: u16,
  anchor: u32,
  head: u32,
}

impl TextArea {
  #[doc = "Replace the complete snapshot atomically. An empty snapshot clears it."]
  pub fn set_collaborators(&mut self, peers: &[Collaborator<'_>]) -> Result<(), InvalidPresence> {
    match peers.len() {
      0..=32 => {}
      _ => return Err(InvalidPresence::Capacity),
    }

    let Ok(text) = self.text();
    let Ok(count) = boundaries::grapheme_count(text);
    let mut marks = Vec::with_capacity(peers.len());

    for peer in peers {
      peer.validate(count)?;
      let Ok(anchor) = boundaries::byte(text, peer.anchor);
      let Ok(head) = boundaries::byte(text, peer.head);
      marks.push(Mark {
        label: String::from(peer.label),
        hue: peer.hue.rem_euclid(360),
        anchor,
        head,
      });
    }

    self.field.marks = marks;
    Ok(())
  }

  pub fn collaborators(&self) -> Result<impl Iterator<Item = Collaborator<'_>>, Never> {
    let Ok(text) = self.text();
    Ok(self.field.marks.iter().map(move |mark| {
      let Ok(head) = boundaries::at_or_after(text, mark.head);
      let Ok(anchor) = boundaries::at_or_after(text, mark.anchor);
      Collaborator {
        label: &mark.label,
        hue: mark.hue,
        anchor,
        head,
      }
    }))
  }
}

impl Collaborator<'_> {
  fn validate(&self, count: u32) -> Result<(), InvalidPresence> {
    match (
      self.label.len(),
      self.label.trim(),
      self.label.find(char::is_control),
    ) {
      (_, "", _) | (_, _, Some(_)) | (97.., _, _) => return Err(InvalidPresence::Label),
      _ => {}
    }

    match self.anchor.max(self.head).checked_sub(count) {
      Some(1..) => Err(InvalidPresence::Position),
      Some(0) | None => Ok(()),
    }
  }

  pub fn selection(&self, row: Row) -> Result<Option<Range<u32>>, Never> {
    let start = self.anchor.min(self.head).max(row.start);
    let end = self.anchor.max(self.head).min(row.end);

    Ok(match end.checked_sub(start) {
      Some(1..) => Some(start..end),
      Some(0) | None => None,
    })
  }

  #[doc = "The following row owns a shared wrap boundary. A hard newline"]
  #[doc = "has its own grapheme, so its caret stays on the preceding row."]
  pub fn caret_row(&self, rows: &[Row]) -> Result<Option<Row>, Never> {
    let Ok(at) = crate::area::row_at(rows, self.head);
    Ok(at.and_then(|(_, row)| row.end.checked_sub(self.head).map(|_| row)))
  }
}

#[doc = "One paint pass. Place each name in the nearest free space on the caret row."]
#[doc = "If the row fills up, keep the caret visible and omit only its tag."]
#[derive(Default)]
pub struct LabelSlots {
  occupied: Vec<(u32, Range<u64>)>,
}

#[derive(Clone, Copy)]
pub struct LabelSpace {
  pub caret: u64,
  pub width: u64,
  pub available: u64,
}

impl LabelSpace {
  fn nearest_in(self, gap: Range<u64>) -> Result<Option<u64>, Never> {
    let end = gap.end.min(self.available);
    let room = end
      .checked_sub(gap.start)
      .and_then(|length| length.checked_sub(self.width));

    Ok(room.map(|extra| {
      self
        .caret
        .clamp(gap.start, gap.start.within_limits_add(extra))
    }))
  }
}

impl LabelSlots {
  pub fn place(&mut self, row: Row, space: LabelSpace) -> Result<Option<u64>, Never> {
    match (space.width, self.occupied.len()) {
      (0, _) | (_, 32..) => return Ok(None),
      _ => {}
    }

    let Ok(nearest) = self.nearest(row.start, space);

    match nearest {
      Some(x) => {
        let span = x..x.within_limits_add(space.width);
        self.occupied.push((row.start, span));
        self
          .occupied
          .sort_unstable_by_key(|(start, taken)| (*start, taken.start));
      }
      None => {}
    }

    Ok(nearest)
  }

  fn nearest(&self, row: u32, space: LabelSpace) -> Result<Option<u64>, Never> {
    let mut left = 0;
    let mut nearest: Option<u64> = None;

    for (start, taken) in &self.occupied {
      match start.cmp(&row) {
        Ordering::Less => continue,
        Ordering::Greater => break,
        Ordering::Equal => {}
      }

      let Ok(candidate) = space.nearest_in(left..taken.start);
      nearest = nearest
        .into_iter()
        .chain(candidate)
        .min_by_key(|x| x.abs_diff(space.caret));
      left = taken.end;
    }

    let Ok(last) = space.nearest_in(left..space.available);
    Ok(
      nearest
        .into_iter()
        .chain(last)
        .min_by_key(|x| x.abs_diff(space.caret)),
    )
  }
}

impl Mark {
  pub(super) fn replaced(&mut self, bytes: Range<u64>, inserted: u64) -> Result<(), Never> {
    for position in [&mut self.anchor, &mut self.head] {
      let old = u64::from(*position);

      let mapped = match old.cmp(&bytes.start) {
        Ordering::Less => continue,
        Ordering::Equal => old.within_limits_add(inserted),
        Ordering::Greater => bytes
          .start
          .within_limits_add(inserted)
          .within_limits_add(old.within_limits_subtract(bytes.end)),
      };
      let Ok(new) = fitted(mapped);
      *position = new;
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::InputDeletion;
  use console_input_key_symbols::{KeyPress, Keysym};

  #[test]
  fn tags_search_both_sides_of_the_caret_without_overwriting_other_names() {
    let mut tags = LabelSlots::default();
    let row = Row {
      start: 5,
      end: 15,
      paragraph: 0,
    };
    let space = LabelSpace {
      caret: 45,
      width: 20,
      available: 90,
    };
    assert_eq!(tags.place(row, space), Ok(Some(45)));
    assert_eq!(tags.place(row, space), Ok(Some(25)));
    assert_eq!(tags.place(row, space), Ok(Some(65)));
    assert_eq!(tags.place(row, LabelSpace { width: 30, ..space }), Ok(None));
    assert_eq!(
      tags.place(
        Row {
          start: 15,
          end: 20,
          ..row
        },
        LabelSpace { caret: 85, ..space }
      ),
      Ok(Some(70))
    );
  }

  #[test]
  fn tags_respect_current_row_width_and_never_wrap_at_the_coordinate_limit() {
    let mut tags = LabelSlots::default();
    let row = Row {
      start: 5,
      end: 15,
      paragraph: 0,
    };
    let space = LabelSpace {
      caret: u64::MAX,
      width: 10,
      available: u64::MAX,
    };
    assert_eq!(
      tags.place(row, space),
      Ok(Some(u64::MAX.within_limits_subtract(10)))
    );
    assert_eq!(
      tags.place(
        row,
        LabelSpace {
          available: 9,
          ..space
        }
      ),
      Ok(None)
    );
    assert_eq!(
      tags.place(
        row,
        LabelSpace {
          available: 10,
          ..space
        }
      ),
      Ok(Some(0))
    );
    assert_eq!(
      tags.place(
        Row { start: 0, ..row },
        LabelSpace {
          available: 10,
          ..space
        }
      ),
      Ok(Some(0))
    );
  }

  #[test]
  fn wrap_boundaries_preedit_and_undo_preserve_remote_positions() -> Result<(), InvalidPresence> {
    let Ok(mut area) = TextArea::holding("abcd");
    let peer = Collaborator {
      label: "Lee",
      hue: 85,
      anchor: 1,
      head: 2,
    };
    let first = Row {
      start: 0,
      end: 2,
      paragraph: 0,
    };
    let second = Row {
      start: 2,
      end: 4,
      paragraph: 0,
    };
    assert_eq!(peer.caret_row(&[first, second]), Ok(Some(second)));
    assert_eq!(peer.selection(first), Ok(Some(1..2)));
    assert_eq!(peer.selection(second), Ok(None));
    area.set_collaborators(&[peer])?;
    let Ok(_) = area.placed(0);
    let Ok(preview) = area.composing("é");
    let Ok(mut projected) = preview.collaborators();
    assert_eq!(projected.next().map(|mark| mark.head), Some(3));
    assert_eq!(area.text(), Ok("abcd"));
    let Ok(_) = area.paste("👋🏽");
    let Ok(undo) = KeyPress::with_modifiers(Keysym::z, KeyPress::CONTROL);
    let Ok(_) = area.typed_press(undo, &[]);
    let Ok(mut restored) = area.collaborators();
    assert_eq!(restored.next(), Some(peer));
    Ok(())
  }

  #[test]
  fn reversed_selection_tracks_replacement_and_composition() -> Result<(), InvalidPresence> {
    let Ok(mut area) = TextArea::holding("a👋🏽bc");
    let peer = Collaborator {
      label: "Jo",
      hue: 20,
      anchor: 4,
      head: 2,
    };
    area.set_collaborators(&[peer])?;
    let Ok(_) = area.placed(1);
    let Ok(_) = area.extended_to(2);
    let Ok(_) = area.paste("xy");
    let Ok(mut peers) = area.collaborators();
    assert_eq!(
      peers.next(),
      Some(Collaborator {
        anchor: 5,
        head: 3,
        ..peer
      })
    );
    drop(peers);
    let Ok(_) = area.apply_input(
      InputDeletion {
        before: 1,
        after: 0,
      },
      "e\u{301}",
    );
    assert_eq!(
      area.set_collaborators(&[Collaborator { head: 20, ..peer }]),
      Err(InvalidPresence::Position)
    );
    let Ok(mut updated) = area.collaborators();
    assert_eq!(
      updated.next(),
      Some(Collaborator {
        anchor: 5,
        head: 3,
        ..peer
      })
    );
    drop(updated);
    area.set_collaborators(&[])?;
    let Ok(cleared) = area.collaborators();
    assert_eq!(cleared.count(), 0);
    Ok(())
  }
}
