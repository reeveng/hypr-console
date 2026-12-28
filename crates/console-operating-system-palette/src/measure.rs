//! What was asked of each pairing, and what it actually reached.

use console_core_color::Short;
use console_core_color::{Ansi, Ground};
use console_core_never::Never;

use console_operating_system_palette::configuration::{
  Configuration, LightnessContrast, Pair, Ratio,
};
use console_operating_system_palette::palette::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contrast {
  Wanted,
  NotAsked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  Text,
  Edge,
  Seen,
  Muted,
}

impl Kind {
  pub fn parse(name: &str) -> Result<Self, Never> {
    Ok(match name {
      "edge" => Kind::Edge,
      "seen" => Kind::Seen,
      "quiet" => Kind::Muted,
      _ => Kind::Text,
    })
  }

  pub fn wants_lightness_contrast(self) -> Result<Contrast, Never> {
    Ok(match self {
      Kind::Text | Kind::Edge | Kind::Muted => Contrast::Wanted,
      Kind::Seen => Contrast::NotAsked,
    })
  }

  pub fn grade(self, ratio: Ratio) -> Result<&'static str, Never> {
    match self {
      Kind::Edge => grade_at(
        ratio,
        &[(Ratio(3.0), "clears the 3:1 a border needs")],
        "under",
      ),
      Kind::Seen => grade_at(ratio, &[(Ratio(1.05), "a visible step")], "flat"),
      Kind::Muted => grade_at(ratio, &[(Ratio(4.5), "AA, on purpose")], "under"),
      Kind::Text => grade_at(ratio, &[(Ratio(7.0), "AAA"), (Ratio(4.5), "AA")], "under"),
    }
  }

  pub fn grade_lightness_contrast(
    self,
    LightnessContrast(lightness_contrast): LightnessContrast,
  ) -> Result<&'static str, Never> {
    let lightness_contrast_2 = LightnessContrast(lightness_contrast.abs());

    match self {
      Kind::Seen => Ok("not a contrast claim"),
      Kind::Edge => grade_at(
        lightness_contrast_2,
        &[(
          LightnessContrast(30.0),
          "clears the Contrast 30 a border needs",
        )],
        "under",
      ),
      Kind::Muted => grade_at(
        lightness_contrast_2,
        &[(LightnessContrast(45.0), "Contrast 45, on purpose")],
        "under",
      ),
      Kind::Text => grade_at(
        lightness_contrast_2,
        &[
          (
            LightnessContrast(90.0),
            "Contrast 90, preferred for body text",
          ),
          (LightnessContrast(75.0), "Contrast 75, body text"),
          (LightnessContrast(60.0), "Contrast 60, larger text only"),
        ],
        "under",
      ),
    }
  }
}

fn grade_at<Score: Copy + PartialOrd>(
  value: Score,
  grades: &[(Score, &'static str)],
  under: &'static str,
) -> Result<&'static str, Never> {
  let achieved = grades
    .iter()
    .find_map(|&(minimum, grade)| (value >= minimum).then_some(grade));
  Ok(match achieved {
    Some(grade) => grade,
    None => under,
  })
}

#[derive(Debug, Clone)]
pub struct Row {
  pub front: String,
  pub back: String,
  pub asked: Ratio,
  pub got: Ratio,
  pub asked_lightness_contrast: LightnessContrast,
  pub got_lightness_contrast: LightnessContrast,
  pub kind: Kind,
  pub where_: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clears {
  Short,
  Enough,
}

impl From<bool> for Clears {
  fn from(short: bool) -> Self {
    match short {
      true => Self::Short,
      false => Self::Enough,
    }
  }
}

impl Row {
  pub fn room(&self) -> Result<f64, Never> {
    Ok(self.got.0 - self.asked.0)
  }

  pub fn room_lightness_contrast(&self) -> Result<f64, Never> {
    Ok(self.got_lightness_contrast.0.abs() - self.asked_lightness_contrast.0)
  }

  pub fn short(&self) -> Result<Clears, Never> {
    Ok(match Clears::from(self.got < self.asked) {
      Clears::Short => Clears::Short,
      Clears::Enough => {
        Clears::from(self.got_lightness_contrast.0.abs() < self.asked_lightness_contrast.0)
      }
    })
  }

  pub fn grade(&self) -> Result<&'static str, Never> {
    self.kind.grade(self.got)
  }

  pub fn grade_lightness_contrast(&self) -> Result<&'static str, Never> {
    self
      .kind
      .grade_lightness_contrast(self.got_lightness_contrast)
  }
}

pub fn measure(configuration: &Configuration, palette: &Palette) -> Result<Vec<Row>, Short> {
  configuration
    .pairs
    .iter()
    .flat_map(|pair| {
      let Ok(each) = pair.front.each();

      each.iter().flat_map(move |front| {
        pair
          .back
          .iter()
          .map(move |back| measured_row(palette, pair, (front, back)))
      })
    })
    .collect()
}

fn asked_contrast(
  wants: Contrast,
  pair: &Pair,
  (front, back): (&str, &str),
) -> Result<LightnessContrast, Short> {
  match (wants, pair.lightness_contrast) {
    (Contrast::Wanted, None) => Err(Short(format!(
      "{front} on {back} says what it must clear as a ratio \
                             and not as a lightness contrast"
    ))),
    (Contrast::Wanted, Some(lightness_contrast)) => Ok(lightness_contrast),
    (Contrast::NotAsked, _) => Ok(LightnessContrast(0.0)),
  }
}

fn measured_row(
  palette: &Palette,
  pair: &Pair,
  (front, back): (&str, &str),
) -> Result<Row, Short> {
  let Ok(kind) = Kind::parse(&pair.kind);
  let Ok(wants) = kind.wants_lightness_contrast();
  let asked_lightness_contrast = asked_contrast(wants, pair, (front, back))?;
  let ink = palette.must(front)?;
  let ground = palette.must(back)?;
  let Ok(got) = console_core_color::contrast(Ansi(ink), Ground(ground));
  let Ok(got_lightness_contrast) =
    console_core_color::lightness_contrast(Ansi(ink), Ground(ground));

  Ok(Row {
    front: front.to_owned(),
    back: back.to_owned(),
    asked: pair.ratio,
    got: Ratio(got),
    asked_lightness_contrast,
    got_lightness_contrast: LightnessContrast(got_lightness_contrast),
    kind,
    where_: pair.where_.to_string(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn text_is_graded_against_wcag() {
    assert_eq!(Kind::Text.grade(Ratio(7.0)), Ok("AAA"));
    assert_eq!(Kind::Text.grade(Ratio(6.99)), Ok("AA"));
    assert_eq!(Kind::Text.grade(Ratio(4.5)), Ok("AA"));
    assert_eq!(Kind::Text.grade(Ratio(4.49)), Ok("under"));
  }

  #[test]
  fn an_edge_is_asked_for_three_and_nothing_more() {
    assert_eq!(
      Kind::Edge.grade(Ratio(3.0)),
      Ok("clears the 3:1 a border needs")
    );
    assert_eq!(
      Kind::Edge.grade(Ratio(4.0)),
      Ok("clears the 3:1 a border needs")
    );
    assert_eq!(Kind::Edge.grade(Ratio(2.99)), Ok("under"));
  }

  #[test]
  fn a_thing_only_seen_is_not_read() {
    assert_eq!(Kind::Seen.grade(Ratio(1.05)), Ok("a visible step"));
    assert_eq!(Kind::Seen.grade(Ratio(1.04)), Ok("flat"));
  }

  #[test]
  fn quiet_says_it_is_aa_on_purpose() {
    assert_eq!(Kind::Muted.grade(Ratio(4.5)), Ok("AA, on purpose"));
    assert_eq!(Kind::Muted.grade(Ratio(4.49)), Ok("under"));
  }

  #[test]
  fn anything_unnamed_is_text() {
    assert_eq!(Kind::parse("text"), Ok(Kind::Text));
    assert_eq!(Kind::parse(""), Ok(Kind::Text));
    assert_eq!(Kind::parse("edge"), Ok(Kind::Edge));
  }

  #[test]
  fn the_closest_call_is_the_least_room_and_not_the_lowest_ratio() {
    let row = |asked, got| Row {
      front: String::from("a"),
      back: String::from("b"),
      asked: Ratio(asked),
      got: Ratio(got),
      asked_lightness_contrast: LightnessContrast(0.0),
      got_lightness_contrast: LightnessContrast(0.0),
      kind: Kind::Text,
      where_: String::new(),
    };
    let bar = row(1.05, 1.30);
    let ink = row(7.0, 7.05);
    let Ok(closest) = ink.room();
    let Ok(widest) = bar.room();

    assert!(closest < widest);
  }

  #[test]
  fn a_pairing_short_in_either_measure_is_short() {
    let row = |got, got_lightness_contrast| Row {
      front: String::from("a"),
      back: String::from("b"),
      asked: Ratio(7.0),
      got: Ratio(got),
      asked_lightness_contrast: LightnessContrast(75.0),
      got_lightness_contrast: LightnessContrast(got_lightness_contrast),
      kind: Kind::Text,
      where_: String::new(),
    };
    assert_eq!(row(8.18, -70.2).short(), Ok(Clears::Short));
    assert_eq!(row(6.90, -80.0).short(), Ok(Clears::Short));
    assert_eq!(row(8.18, -80.0).short(), Ok(Clears::Enough));
  }

  #[test]
  fn a_pairing_only_seen_is_asked_for_no_lightness_contrast_at_all() {
    assert_eq!(
      Kind::Seen.wants_lightness_contrast(),
      Ok(Contrast::NotAsked)
    );

    for kind in [Kind::Text, Kind::Edge, Kind::Muted] {
      assert_eq!(
        kind.wants_lightness_contrast(),
        Ok(Contrast::Wanted),
        "{kind:?} should have to declare one"
      );
    }
  }

  #[test]
  fn text_is_graded_against_apca_on_a_run_rather_than_in_bands() {
    assert_eq!(
      Kind::Text.grade_lightness_contrast(LightnessContrast(-90.0)),
      Ok("Contrast 90, preferred for body text")
    );
    assert_eq!(
      Kind::Text.grade_lightness_contrast(LightnessContrast(-75.0)),
      Ok("Contrast 75, body text")
    );
    assert_eq!(
      Kind::Text.grade_lightness_contrast(LightnessContrast(-60.0)),
      Ok("Contrast 60, larger text only")
    );
    assert_eq!(
      Kind::Text.grade_lightness_contrast(LightnessContrast(-59.9)),
      Ok("under")
    );
    assert_eq!(
      Kind::Text.grade_lightness_contrast(LightnessContrast(90.0)),
      Ok("Contrast 90, preferred for body text")
    );
  }

  #[test]
  fn an_edge_and_a_quiet_ink_keep_their_own_lightness_contrast_floors() {
    assert_eq!(
      Kind::Edge.grade_lightness_contrast(LightnessContrast(-30.0)),
      Ok("clears the Contrast 30 a border needs")
    );
    assert_eq!(
      Kind::Edge.grade_lightness_contrast(LightnessContrast(-29.9)),
      Ok("under")
    );
    assert_eq!(
      Kind::Muted.grade_lightness_contrast(LightnessContrast(-45.0)),
      Ok("Contrast 45, on purpose")
    );
    assert_eq!(
      Kind::Muted.grade_lightness_contrast(LightnessContrast(-44.9)),
      Ok("under")
    );
    assert_eq!(
      Kind::Seen.grade_lightness_contrast(LightnessContrast(-8.5)),
      Ok("not a contrast claim")
    );
  }
}
