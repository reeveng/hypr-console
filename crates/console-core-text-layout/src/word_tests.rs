//! Compare complete glyph streams before the line breaker changes their order.
use super::{RunShaping, ShapeGlyph, shape_run};
use crate::{Attrs, AttrsList, Family, FontSystem, RunEnd, TextDirection};
use console_operating_system_font_database::Database;
use console_core_never::Never;
use console_core_number_conversion::fitted;

fn fonts() -> Result<FontSystem, Never> {
  let Ok(mut db) = Database::new();
  let Ok(()) = db.load_font_data(include_bytes!("../fonts/NotoSans-Regular.ttf").to_vec());
  let Ok(()) = db.load_font_data(include_bytes!("../fonts/NotoSansArabic.ttf").to_vec());
  FontSystem::new_with_locale_and_db("en-US".to_owned(), db)
}

fn shaped(
  system: &mut FontSystem,
  attrs: &AttrsList,
  (prefix, text): (&str, &str),
  direction: TextDirection,
) -> Result<Vec<ShapeGlyph>, Never> {
  let line = format!("{prefix}{text}");
  let Ok(start) = fitted::<_, u32>(prefix.len());
  let Ok(end) = fitted::<_, u32>(line.len());
  let mut output = Vec::new();
  let Ok(()) = shape_run(
    &mut output,
    system,
    &line,
    attrs,
    RunShaping {
      start_run: start,
      end_run: RunEnd(end),
      span_direction: direction,
    },
  );
  Ok(output)
}

#[test]
fn reuse_preserves_clusters_direction_and_fallback() {
  let Ok(mut system) = fonts();
  let Ok(mut reference) = fonts();
  let Ok(()) = system.reuse_shaped_words();
  let Ok(defaults) = Attrs::new();
  let Ok(named) = defaults.family(Family::Name("Noto Sans"));
  let Ok(attrs) = AttrsList::new(&named);

  for text in ["office", "Å", "á", "سلام", "124", " ", "👀"] {
    for direction in [TextDirection::LeftToRight, TextDirection::RightToLeft] {
      for prefix in ["", "Album 2026 ", "Ж "] {
        let Ok(current) = shaped(&mut system, &attrs, (prefix, text), direction);
        let Ok(exact) = shaped(&mut reference, &attrs, (prefix, text), direction);
        assert_eq!(current, exact, "{text} with {prefix} in {direction:?}");
      }
    }
  }

  let Ok(_db) = system.db_mut();
  assert!(matches!(system.words, None));
}

#[test]
fn changed_attributes_and_spans_cannot_reuse_stale_metadata() {
  let Ok(mut system) = fonts();
  let Ok(()) = system.reuse_shaped_words();
  let Ok(defaults) = Attrs::new();
  let Ok(named) = defaults.family(Family::Name("Noto Sans"));
  let Ok(plain) = AttrsList::new(&named);
  let Ok(custom) = named.metadata(73);
  let Ok(changed) = AttrsList::new(&custom);
  let mut rich = plain.clone();
  let Ok(()) = rich.add_span(0..1, &custom);

  for (attrs, expected) in [(&plain, 0), (&changed, 73), (&rich, 73), (&plain, 0)] {
    let Ok(glyphs) = shaped(&mut system, attrs, ("", "word"), TextDirection::LeftToRight);
    assert_eq!(glyphs.first().map(|glyph| glyph.metadata), Some(expected));
  }
}

#[test]
fn short_words_reuse_complete_runs_and_oversized_words_bypass_storage() {
  use crate::words::{Lookup, Word};
  let Ok(mut system) = fonts();
  let Ok(()) = system.reuse_shaped_words();
  let Ok(defaults) = Attrs::new();
  let Ok(named) = defaults.family(Family::Name("Noto Sans"));
  let Ok(attrs) = AttrsList::new(&named);
  let word = Word {
    text: "office",
    attrs: &attrs,
    direction: TextDirection::LeftToRight,
    start: 0,
  };
  let Ok(expected) = shaped(&mut system, &attrs, ("", word.text), word.direction);
  let mut output = Vec::new();
  let Ok(hit) = word.lookup(&system.words, &named, &mut output);
  assert!(matches!(hit, Lookup::Reused));
  assert_eq!(output, expected);
  let long = Word {
    text: "abcdefghijklmnopqrstuvwxyz0123456789",
    ..word
  };
  let Ok(skipped) = long.lookup(&system.words, &named, &mut output);
  assert!(matches!(skipped, Lookup::Bypass));
  assert_eq!(output, expected);
}
