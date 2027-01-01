//! Place leading and trailing headline content.

use super::labels::{measured_in, text_shape};
use super::pictures::{looked_at, place_picture, said_over};
use super::{
  BETWEEN_ROWS, Band, CARD_EDGE, Card, INSIDE_A_ROW, Inks, Moving, Panelled, ROW_ROUND, font,
  inside_left, inside_right, middle, width,
};
use crate::page::Row;
use crate::strip;
use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::palette::Wearing;
use console_core_fonts::{EM, TextStyle};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Font, Round, Shape, Weight};

pub(super) const BIG: u32 = (EM * 4).unsigned_abs();
const BIG_GLYPH: u32 = (EM * 2).unsigned_abs();

pub(super) fn headline_shapes(
  headline: &crate::page::Headline,
  row: &Row,
  band: Band,
  card: &Card,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let Ok(looked) = looked_at(&row.picture);
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(wide) = width(right.within_limits_subtract(left));
  let Ok(tall) = width(band.height.within_limits_subtract(BETWEEN_ROWS));
  let within = console_core_shapes::Panel {
    at: Point {
      x: left,
      y: band
        .top
        .within_limits_add(BETWEEN_ROWS.within_limits_divide(2)),
    },
    size: Size {
      width: wide,
      height: tall,
    },
    round: Round(ROW_ROUND),
    fill: wearing.ground,
    edge: Edge::None,
  };
  let mut shapes = vec![Shape::Panel(within)];
  let Ok(box_wide) = fitted::<u32, i32>(within.size.width);
  let Ok(box_tall) = fitted::<u32, i32>(within.size.height);
  let Ok(bounds) = within.bounds();
  let left_2 = bounds.x0.within_limits_add(INSIDE_A_ROW);
  let top = bounds.y0.within_limits_add(INSIDE_A_ROW);
  let bottom = bounds.y1.within_limits_subtract(INSIDE_A_ROW);

  let Ok(()) = headline_titles(headline, Point { x: left_2, y: top }, wearing, &mut shapes);
  let Ok(()) = headline_summary(
    headline,
    Point {
      x: left_2,
      y: bottom,
    },
    wearing,
    &mut shapes,
  );

  let moving = match looked {
    Some(path) => {
      let Ok(inset) = fitted::<u32, i32>(CARD_EDGE.within_limits_multiply(4));
      let wide_2 = box_wide.within_limits_multiply(9).within_limits_divide(20);
      let Ok(room_wide) = width(wide_2.within_limits_subtract(inset));
      let Ok(room_tall) = width(box_tall.within_limits_subtract(inset.within_limits_multiply(2)));
      let moving = Moving {
        of: path.to_path_buf(),
        inks: Inks {
          ground: wearing.night,
          words: wearing.text,
        },
        at: Point {
          x: bounds.x1.within_limits_subtract(wide_2),
          y: bounds.y0.within_limits_add(inset),
        },
        room: Size {
          width: room_wide,
          height: room_tall,
        },
      };
      let Ok(now) = crate::frames::snapshot(path, moving.room);

      match now {
        Some((pixels, caption)) => {
          let Ok(picture) = place_picture(&moving, pixels);
          let Ok(said) = said_over(&moving, &picture, &caption);

          shapes.push(Shape::Picture(picture));
          shapes.extend(said);
        }
        None => {}
      }

      Some(moving)
    }
    None => None,
  };

  Ok(Panelled {
    shapes,
    touching: Vec::new(),
    moving,
    scrollbar: None,
  })
}

fn headline_titles(
  headline: &crate::page::Headline,
  origin: Point<i32>,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Point { x: left_2, y: top } = origin;
  let Ok(title_face) = font(TextStyle::Title);
  let Ok((title, title_said)) = text_shape(
    &headline.title,
    Point { x: left_2, y: top },
    Weight::Bold,
    title_face,
    wearing.text,
  );
  let Ok(title_tall) = fitted::<u32, i32>(title_said.height);
  let Ok(subtitle_face) = font(TextStyle::Footnote);
  let Ok((subtitle, _)) = text_shape(
    &headline.subtitle,
    Point {
      x: left_2,
      y: top.within_limits_add(title_tall),
    },
    Weight::Plain,
    subtitle_face,
    wearing.soft,
  );

  shapes.push(title);
  shapes.push(subtitle);

  Ok(())
}

fn headline_summary(
  headline: &crate::page::Headline,
  base: Point<i32>,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Point {
    x: left_2,
    y: bottom,
  } = base;
  let big_face = Font {
    family: console_core_fonts::LETTERS.to_string(),
    height: BIG,
  };
  let Ok(big_said) = measured_in(&headline.big, Weight::Plain, &big_face);
  let Ok(big_tall) = fitted::<u32, i32>(big_said.height);
  let Ok(big_wide) = fitted::<u32, i32>(big_said.width);
  let big_top = bottom.within_limits_subtract(big_tall);
  let Ok((big, _)) = text_shape(
    &headline.big,
    Point {
      x: left_2,
      y: big_top,
    },
    Weight::Plain,
    big_face,
    wearing.text,
  );

  shapes.push(big);

  let beside = left_2
    .within_limits_add(big_wide)
    .within_limits_add(INSIDE_A_ROW.within_limits_multiply(2));
  headline_details(
    headline,
    beside,
    Band {
      top: big_top,
      height: big_tall,
    },
    wearing,
    shapes,
  )
}

fn headline_details(
  headline: &crate::page::Headline,
  beside: i32,
  band: Band,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Band {
    top: big_top,
    height: big_tall,
  } = band;
  let glyph_face = Font {
    family: console_core_fonts::ICONS.to_string(),
    height: BIG_GLYPH,
  };
  let glyph = match headline.icon {
    Some(icon) => icon.glyph()?,
    None => "",
  };
  let Ok(glyph_said) = measured_in(glyph, Weight::Plain, &glyph_face);
  let Ok(says_face) = font(TextStyle::Headline);
  let Ok(says_said) = measured_in(&headline.says, Weight::Bold, &says_face);
  let Ok(aside_face) = font(TextStyle::Callout);
  let Ok(aside_said) = measured_in(&headline.aside, Weight::Plain, &aside_face);
  let Ok(line_tall) = fitted::<u32, i32>(glyph_said.height.max(says_said.height));
  let Ok(aside_tall) = fitted::<u32, i32>(aside_said.height);
  let block = line_tall.within_limits_add(aside_tall);
  let block_top = big_top.within_limits_add(
    big_tall
      .within_limits_subtract(block)
      .within_limits_divide(2),
  );
  let Ok(glyph_wide) = fitted::<u32, i32>(BIG_GLYPH);
  let words = beside
    .within_limits_add(glyph_wide)
    .within_limits_add(strip::GAP.within_limits_multiply(3));
  let line = Band {
    top: block_top,
    height: line_tall,
  };
  let Ok(glyph_down) = middle(line, glyph_said);
  let Ok(says_down) = middle(line, says_said);
  let Ok((glyph_2, _)) = text_shape(
    glyph,
    Point {
      x: beside,
      y: glyph_down,
    },
    Weight::Plain,
    glyph_face,
    wearing.pink,
  );
  let Ok((says, _)) = text_shape(
    &headline.says,
    Point {
      x: words,
      y: says_down,
    },
    Weight::Bold,
    says_face,
    wearing.text,
  );
  let Ok((aside, _)) = text_shape(
    &headline.aside,
    Point {
      x: words,
      y: block_top.within_limits_add(line_tall),
    },
    Weight::Plain,
    aside_face,
    wearing.soft,
  );

  shapes.push(glyph_2);
  shapes.push(says);
  shapes.push(aside);

  Ok(())
}

pub(super) fn trailing_headline_shapes(
  headline: &crate::page::Headline,
  band: Band,
  card: &Card,
  wearing: &Wearing,
) -> Result<Panelled, Never> {
  let Ok(left) = inside_left(card);
  let Ok(right) = inside_right(card);
  let Ok(wide) = width(right.within_limits_subtract(left));
  let thin = CARD_EDGE.max(1);
  let rule_at = band
    .top
    .within_limits_add(band.height)
    .within_limits_subtract(INSIDE_A_ROW);
  let rule = console_core_shapes::Panel {
    at: Point {
      x: left,
      y: rule_at,
    },
    size: Size {
      width: wide,
      height: thin,
    },
    round: Round(0),
    fill: wearing.edge,
    edge: Edge::None,
  };
  let end = right.within_limits_subtract(strip::GAP);

  let Ok(title_face) = font(TextStyle::Title);
  let Ok(title_said) = measured_in(&headline.title, Weight::Plain, &title_face);
  let Ok(title_tall) = fitted::<u32, i32>(title_said.height);
  let room = rule_at
    .within_limits_subtract(band.top)
    .within_limits_subtract(INSIDE_A_ROW);
  let Ok(room_2) = width(room);
  let big_face = Font {
    family: console_core_fonts::LETTERS.to_string(),
    height: BIG.within_limits_multiply(3).min(room_2).max(1),
  };
  let Ok(big_said) = measured_in(&headline.big, Weight::Plain, &big_face);
  let Ok(big_tall) = fitted::<u32, i32>(big_said.height);
  let Ok(big_wide) = fitted::<u32, i32>(big_said.width);
  let big_top = rule_at
    .within_limits_subtract(INSIDE_A_ROW)
    .within_limits_subtract(big_tall);
  let Ok((big, _)) = text_shape(
    &headline.big,
    Point {
      x: end.within_limits_subtract(big_wide),
      y: big_top,
    },
    Weight::Plain,
    big_face,
    wearing.text,
  );
  let title_top = big_top
    .within_limits_add(big_tall)
    .within_limits_subtract(title_tall);
  let Ok((title, _)) = text_shape(
    &headline.title,
    Point {
      x: left.within_limits_add(strip::GAP),
      y: title_top,
    },
    Weight::Plain,
    title_face,
    wearing.soft,
  );

  Ok(Panelled {
    shapes: vec![title, big, Shape::Panel(rule)],
    touching: Vec::new(),
    moving: None,
    scrollbar: None,
  })
}
