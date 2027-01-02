//! Translate positions at editor boundaries. A remote offset inside a
//! grapheme cannot be represented without moving the caret.

use crate::{ClusterKind, UnicodeSegmentation};
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index};

#[doc = "Count UTF-16 code units before a local caret, clamping at the end of the field."]
pub fn offset(text: &str, position: u32) -> Result<usize, Never> {
  let Ok(count) = index(position);
  let Ok(clusters) = text.graphemes(ClusterKind::Extended);
  Ok(clusters.take(count).flat_map(str::encode_utf16).count())
}

#[doc = "Accept only offsets on extended grapheme boundaries within this snapshot."]
pub fn position(text: &str, offset: usize) -> Result<Option<u32>, Never> {
  let Ok(clusters) = text.graphemes(ClusterKind::Extended);
  let Ok(units) = fixed_index(offset);
  Ok(caret(clusters, units))
}

fn caret<'a>(clusters: impl Iterator<Item = &'a str>, mut remaining: u64) -> Option<u32> {
  let mut position = 0_u32;

  for cluster in clusters {
    match remaining {
      0 => return Some(position),
      _ => {}
    }

    let Ok(units) = fixed_index(cluster.encode_utf16().count());
    remaining = remaining.checked_sub(units)?;
    position = position.checked_add(1)?;
  }

  match remaining {
    0 => Some(position),
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn local_carets_clamp_but_remote_offsets_must_exist() {
    assert_eq!(offset("", u32::MAX), Ok(0));
    assert_eq!(position("", 0), Ok(Some(0)));
    assert_eq!(position("", 1), Ok(None));
    assert_eq!(offset("😀", u32::MAX), Ok(2));
    assert_eq!(position("😀", 3), Ok(None));
  }

  #[test]
  fn a_remote_selection_cannot_split_a_cluster_or_newline() {
    let text = "a\u{301}👩‍💻\r\nx";

    for (caret, units) in (0_u32..).zip([0, 2, 7, 9, 10]) {
      let Ok(encoded) = offset(text, caret);
      let Ok(decoded) = position(text, units);
      assert_eq!((encoded, decoded), (units, Some(caret)));
    }

    for units in [1, 3, 4, 5, 6, 8, 11, usize::MAX] {
      let Ok(decoded) = position(text, units);
      assert_eq!(decoded, None);
    }
  }
}
