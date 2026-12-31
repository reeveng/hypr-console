//! Keep a lone window and its revision inline. The desktop's surface
//! admission limit also bounds the fallback for layered scenes.

use super::Presence;
use console_core_never::Never;

#[derive(Debug, Default, PartialEq)]
pub(crate) enum Pictures<T> {
  #[default]
  Empty,
  One(T),
  Many(Vec<T>),
}

impl<T> AsRef<[T]> for Pictures<T> {
  fn as_ref(&self) -> &[T] {
    match self {
      Self::Empty => &[],
      Self::One(picture) => core::slice::from_ref(picture),
      Self::Many(pictures) => pictures,
    }
  }
}

impl<T> Pictures<T> {
  pub(super) fn into_vec(self) -> Result<Vec<T>, Never> {
    Ok(match self {
      Self::Empty => Vec::new(),
      Self::One(picture) => vec![picture],
      Self::Many(pictures) => pictures,
    })
  }

  pub(super) fn push(&mut self, picture: T) -> Result<(), Never> {
    *self = match core::mem::take(self) {
      Self::Empty => Self::One(picture),
      Self::One(first) => Self::Many(vec![first, picture]),
      Self::Many(mut pictures) => {
        pictures.push(picture);
        Self::Many(pictures)
      }
    };
    Ok(())
  }

  pub(super) fn retain(&mut self, keep: impl Fn(&T) -> bool) -> Result<(), Never> {
    match self {
      Self::Empty => {}
      Self::One(item) => match Presence::from(keep(item)) {
        Presence::Present => {}
        Presence::Absent => *self = Self::Empty,
      },
      Self::Many(items) => {
        items.retain(keep);

        match items.len() {
          0 => *self = Self::Empty,
          1 => *self = items.pop().map_or(Self::Empty, Self::One),
          2.. => {}
        }
      }
    }

    Ok(())
  }
}

impl<T> core::ops::Deref for Pictures<T> {
  type Target = [T];

  fn deref(&self) -> &Self::Target {
    self.as_ref()
  }
}

impl<T> FromIterator<T> for Pictures<T> {
  fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
    let mut scene = Self::Empty;

    for item in items {
      let Ok(()) = scene.push(item);
    }

    scene
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_single_picture_needs_no_heap_and_spilling_keeps_order() {
    let mut pictures = Pictures::Empty;
    let Ok(()) = pictures.push(4);
    assert!(matches!(pictures, Pictures::One(4)));
    let Ok(()) = pictures.push(2);
    let Ok(()) = pictures.push(3);
    assert_eq!(&*pictures, &[4, 2, 3]);
    let Ok(()) = pictures.retain(|number| *number == 2);
    assert_eq!(pictures, Pictures::One(2));
    let mut private = Pictures::One(7);
    let Ok(()) = private.retain(|_| false);
    assert_eq!(private, Pictures::Empty);
  }
}
