#[cfg(test)]
mod tests {
  use super::super::*;
  use console_core_color::Hue;
  use console_core_schema::Codec;
  use console_core_schema::{Effect, laws};
  use console_device_preferences::{Setting, Store, Unread};
  use std::path::{Path, PathBuf};

  struct Snapshot(Option<String>);

  impl Store for Snapshot {
    fn path(&mut self) -> Result<Option<PathBuf>, Never> {
      Ok(Some(PathBuf::from("defaults")))
    }

    fn read(&mut self, at: &Path) -> Result<String, Unread> {
      self.0.take().ok_or_else(|| Unread {
        at: at.to_owned(),
        fault: "read twice".to_string(),
      })
    }

    fn set(&mut self, _: &Path, _: Setting<'_>) -> Result<(), Never> {
      self.0 = Some(String::from("unexpected write"));
      Ok(())
    }
  }

  #[test]
  fn all_fields_come_from_one_snapshot() {
    let mut store = Snapshot(Some("books-typeface=fantasque\nbooks-background=0.1 0.2 0.3\nbooks-text=0.5 0.5 0.5\nbooks-text-size=40".to_owned()));
    let Ok(result) = Appearance::load().run(&mut store);
    assert_eq!(result.typeface, Typeface::Fantasque);
    assert_eq!(result.text_size, TextSize(40));
    assert!(matches!(result.background, Paint::Chosen(_)));
    assert!(matches!(result.text, Paint::Chosen(_)));
    assert_eq!(store.0, None);
  }

  #[test]
  fn invalid_paint_and_size_are_refused_before_writing() {
    let mut store = Snapshot(None);
    let Ok(preference) = ColorRole::Text.preference();
    let invalid = Paint::Chosen(Oklch {
      hue: Hue(f64::NAN),
      ..Oklch::BLACK
    });
    assert_eq!(PaintSchema.encode(&invalid), Err(InvalidPaint::Hue));
    let Ok(()) = preference.choose(invalid).run(&mut store);
    let Ok(()) = SIZE.choose(TextSize(900)).run(&mut store);
    assert_eq!(store.0, None);
    assert_eq!(laws::round_trip(&SIZE.schema, &TextSize::LARGEST), Ok(()));
    assert_eq!(laws::round_trip(&PaintSchema, &Paint::Desktop), Ok(()));
  }
}
