//! Find the part of an output affected by changes to its paint order or pictures.

use super::{Border, PictureRevision, SceneRevision};
use console_compositor_core::output::OutputGeometry;
use console_core_computer_concepts::Equality;
use console_core_geometry::{Bounds, Point, Rectangle, Size};
use console_core_never::Never;

pub(crate) enum SceneDamage {
  Full,
  Partial {
    pictures: Option<Bounds<u32>>,
    cursor: Equality,
  },
}

impl SceneRevision {
  pub(crate) fn changes(&self, before: &Self, pixels: Size<u32>) -> Result<SceneDamage, Never> {
    let Ok(output) = self.same_output(before);

    match output {
      Equality::Unequal => return Ok(SceneDamage::Full),
      Equality::Equal => {}
    }

    let geometry = OutputGeometry {
      pixels,
      logical: self.geometry.logical,
    };
    let Ok((old, new)) = changed_pictures(&before.pictures, &self.pictures);
    let pictures = old
      .iter()
      .chain(new)
      .filter_map(|picture| {
        let Ok(area) = picture.bounds_on(self.origin, geometry);

        area
      })
      .reduce(|earlier, next| {
        let Ok(combined) = earlier.union(next);

        combined
      });

    Ok(SceneDamage::Partial {
      pictures,
      cursor: Equality::from(self.cursor == before.cursor),
    })
  }
}

fn changed_pictures<'pictures>(
  old: &'pictures [PictureRevision],
  new: &'pictures [PictureRevision],
) -> Result<(&'pictures [PictureRevision], &'pictures [PictureRevision]), Never> {
  let mut previous = old.iter();
  let mut current = new.iter();
  let prefix = previous
    .clone()
    .zip(current.clone())
    .take_while(|(before, after)| before == after);

  for _ in prefix {
    let _ = previous.next();
    let _ = current.next();
  }

  let suffix = previous
    .clone()
    .rev()
    .zip(current.clone().rev())
    .take_while(|(before, after)| before == after);

  for _ in suffix {
    let _ = previous.next_back();
    let _ = current.next_back();
  }

  Ok((previous.as_slice(), current.as_slice()))
}

impl PictureRevision {
  fn bounds_on(
    &self,
    offset: Point<i32>,
    geometry: OutputGeometry,
  ) -> Result<Option<Bounds<u32>>, Never> {
    let local = |area: Rectangle<i32>| Rectangle {
      origin: Point {
        x: area.origin.x.saturating_sub(offset.x),
        y: area.origin.y.saturating_sub(offset.y),
      },
      ..area
    };
    let Ok(area) = local(self.area).bounds();
    let Ok(bounds) = match self.border {
      Some(border) => {
        let Ok(outside) = (Border {
          area: local(border.area),
          ..border
        })
        .bounds();

        area.union(outside)
      }
      None => Ok(area),
    };
    geometry.pixel_bounds(bounds)
  }
}
