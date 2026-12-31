//! Reuse complete advanced shaping runs across labels on a drawing thread.
//! The shaper already splits the line into independently shaped words. Store
//! cluster boundaries relative to the run, before bidi reordering or wrapping.
//! A collision replaces one entry. No partial word or rich span is cached.
use crate::{Attrs, AttrsList, Family, FontSystem, ShapeGlyph, TextDirection};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_schema::{Equivalence, Identity, Schema};
use std::hash::{DefaultHasher, Hash, Hasher};

const SLOTS: u16 = 128;

pub(crate) struct Words {
  slots: Vec<Option<Entry>>,
}

struct Entry {
  text: String,
  attrs: AttrsList,
  direction: TextDirection,
  glyphs: Vec<ShapeGlyph>,
}

impl FontSystem {
  #[doc = "Enable bounded reuse of short, single-style words for this font catalogue."]
  pub fn reuse_shaped_words(&mut self) -> Result<(), Never> {
    self.words = Some(Words {
      slots: (0..SLOTS).map(|_| None).collect(),
    });
    Ok(())
  }
}

pub(crate) struct Word<'a> {
  pub(crate) text: &'a str,
  pub(crate) attrs: &'a AttrsList,
  pub(crate) direction: TextDirection,
  pub(crate) start: u32,
}

pub(crate) enum Lookup {
  Reused,
  Store(u16),
  Bypass,
}

impl Word<'_> {
  fn slot(&self, attrs: &Attrs<'_>) -> Result<Option<u16>, Never> {
    let family = match (
      self.text.len(),
      self.attrs.spans.as_slice(),
      attrs.font_features.features.as_slice(),
      attrs.family,
    ) {
      (1..=32, [], [], Family::Name(name)) => name,
      _ => return Ok(None),
    };

    match family.len() {
      0..=128 => {}
      129.. => return Ok(None),
    }

    let mut hash = DefaultHasher::new();
    self.text.hash(&mut hash);
    family.hash(&mut hash);
    attrs.weight.hash(&mut hash);
    let Ok(slot) = fitted(hash.finish() & u64::from(SLOTS.within_limits_subtract(1)));
    Ok(Some(slot))
  }

  pub(crate) fn lookup(
    &self,
    words: &Option<Words>,
    attrs: &Attrs<'_>,
    output: &mut Vec<ShapeGlyph>,
  ) -> Result<Lookup, Never> {
    let (cache, key) = match words {
      Some(cache) => {
        let Ok(slot) = self.slot(attrs);

        match slot {
          Some(key) => (cache, key),
          None => return Ok(Lookup::Bypass),
        }
      }
      None => return Ok(Lookup::Bypass),
    };
    cache.append(key, self, output)
  }

  pub(crate) fn store(
    self,
    words: &mut Option<Words>,
    key: u16,
    shaped: &[ShapeGlyph],
  ) -> Result<(), Never> {
    match shaped.len() {
      1..=32 => {}
      _ => return Ok(()),
    }

    let Ok(position) = index(key);
    let slot = match words
      .as_mut()
      .and_then(|cache| cache.slots.get_mut(position))
    {
      Some(slot) => slot,
      None => return Ok(()),
    };
    let glyphs = shaped
      .iter()
      .cloned()
      .map(|mut glyph| {
        glyph.start = glyph.start.within_limits_subtract(self.start);
        glyph.end = glyph.end.within_limits_subtract(self.start);
        glyph
      })
      .collect();
    *slot = Some(Entry {
      text: self.text.to_owned(),
      attrs: self.attrs.clone(),
      direction: self.direction,
      glyphs,
    });
    Ok(())
  }
}

impl Words {
  fn append(
    &self,
    key: u16,
    word: &Word<'_>,
    output: &mut Vec<ShapeGlyph>,
  ) -> Result<Lookup, Never> {
    let Ok(position) = index(key);
    let found = self.slots.get(position).and_then(Option::as_ref);
    let entry = match found {
      Some(entry) => entry,
      None => return Ok(Lookup::Store(key)),
    };
    let Ok(relation) = Identity::<_>::SCHEMA.equivalent(
      &(entry.text.as_str(), &entry.attrs, entry.direction),
      &(word.text, word.attrs, word.direction),
    );

    match relation {
      Equivalence::Different => return Ok(Lookup::Store(key)),
      Equivalence::Equal => {}
    }

    output.extend(entry.glyphs.iter().cloned().map(|mut glyph| {
      glyph.start = glyph.start.within_limits_add(word.start);
      glyph.end = glyph.end.within_limits_add(word.start);
      glyph
    }));
    Ok(Lookup::Reused)
  }
}
