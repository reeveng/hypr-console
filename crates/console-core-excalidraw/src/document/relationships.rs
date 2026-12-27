//! A move or erase is a single transaction over the related records. Keep
//! the original fields of each record until every replacement is ready.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use super::{
  Document, Drawing, Error, Fields, RawValue, Record, object, optional, required, to_raw_value,
};
use crate::Path;
use crate::resize::Resize;
use console_core_geometry::Point;
use console_core_number_conversion::{fitted, index};
use console_core_state_machine::Never;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
pub(super) struct Links {
  id: Option<String>,
  pub(super) groups: Vec<String>,
  container: Option<String>,
  frame: Option<String>,
  start: Option<String>,
  end: Option<String>,
  bound: Vec<String>,
}

fn endpoint(fields: &Fields, key: &str) -> Result<Option<String>, Error> {
  let attachment = optional::<Option<Fields>>(fields, key)?;

  match attachment {
    None => Ok(None),
    Some(value) => optional(&value, "elementId"),
  }
}

impl Links {
  pub(super) fn read(fields: &Fields) -> Result<Self, Error> {
    let id = optional(fields, "id")?;
    let members = optional::<Option<Vec<String>>>(fields, "groupIds")?;
    let groups = members.into_iter().flatten().collect();
    let container = optional(fields, "containerId")?;
    let frame = optional(fields, "frameId")?;
    let start = endpoint(fields, "startBinding")?;
    let end = endpoint(fields, "endBinding")?;
    let related = optional::<Option<Vec<Fields>>>(fields, "boundElements")?;
    let mut bound = Vec::new();

    for reference in related.into_iter().flatten() {
      let name = required(&reference, "id")?;
      bound.push(name);
    }

    Ok(Self {
      id,
      groups,
      container,
      frame,
      start,
      end,
      bound,
    })
  }

  fn touches(&self, names: &BTreeSet<&str>) -> Result<Option<()>, Never> {
    let found = [&self.container, &self.frame, &self.start, &self.end]
      .into_iter()
      .flat_map(|id| id.as_deref())
      .chain(self.bound.iter().map(String::as_str))
      .any(|id| names.contains(id));
    Ok(found.then_some(()))
  }
}

#[derive(Clone, Copy)]
pub(crate) enum Operation {
  Move([Point<i32>; 2]),
  Resize(Resize),
  Erase,
}

impl Document {
  fn anchor(&self, at: Point<i32>) -> Result<Option<(u32, String, Fields)>, Error> {
    for (position, record) in self.elements.iter().enumerate().rev() {
      let (id, path) = match (&record.links.id, &record.drawing) {
        (Some(id), Drawing::Editable(path)) => (id, path),
        _ => continue,
      };
      let Ok(hit) = path.hits(at);

      match hit {
        console_core_geometry::Containment::Outside => continue,
        console_core_geometry::Containment::Inside => {}
      }

      let fields = object(record.raw.get())?;
      let kind = required::<super::Kind>(&fields, "type")?;

      match kind {
        super::Kind::Rectangle
        | super::Kind::Diamond
        | super::Kind::Ellipse
        | super::Kind::Image => {
          let Ok(slot) = fitted(position);
          return Ok(Some((slot, id.clone(), fields)));
        }
        super::Kind::Arrow
        | super::Kind::Line
        | super::Kind::Frame
        | super::Kind::Freedraw
        | super::Kind::Text => {}
      }
    }

    Ok(None)
  }

  pub(super) fn attach(
    &self,
    arrow: &mut Fields,
    [a, b]: [Point<i32>; 2],
  ) -> Result<Vec<(u32, Record)>, Error> {
    let id = required::<String>(arrow, "id")?;
    let start = self.anchor(a)?;
    let end = self.anchor(b)?;
    let mut edits = Vec::new();

    match (&start, &end) {
      (Some((first, ..)), Some((last, ..))) => match first.cmp(last) {
        std::cmp::Ordering::Equal => return Ok(edits),
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
      },
      _ => {}
    }

    for (key, anchor) in [("startBinding", start), ("endBinding", end)] {
      let (slot, target, mut fields) = match anchor {
        Some(attachment) => attachment,
        None => continue,
      };
      let binding = serde_json::json!({"elementId":target,"focus":0,"gap":1});
      set(arrow, key, &binding)?;
      let prior = optional::<Option<Vec<Box<RawValue>>>>(&fields, "boundElements")?;
      let mut refs = match prior {
        Some(items) => items,
        None => Vec::new(),
      };
      let link = to_raw_value(&serde_json::json!({"type":"arrow","id":id}))?;
      refs.push(link);
      set(&mut fields, "boundElements", &refs)?;
      let updated = Record::revised(fields)?;
      edits.push((slot, updated));
    }

    Ok(edits)
  }

  pub(crate) fn selection(
    &self,
    slot: u32,
    operation: Operation,
  ) -> Result<BTreeMap<u32, Path>, Never> {
    self.expand(BTreeSet::from([slot]), operation)
  }

  pub(super) fn expand(
    &self,
    slots: BTreeSet<u32>,
    operation: Operation,
  ) -> Result<BTreeMap<u32, Path>, Never> {
    let mut groups = BTreeMap::<&str, Vec<u32>>::new();
    let mut children = BTreeMap::<&str, Vec<u32>>::new();
    let mut by_id = BTreeMap::new();

    for (position, record) in self.elements.iter().enumerate() {
      let Ok(key) = fitted::<_, u32>(position);
      let links = &record.links;

      for group in links.groups.iter().rev().take(1) {
        groups.entry(group).or_default().push(key);
      }

      for parent in links.container.iter() {
        children.entry(parent).or_default().push(key);
      }

      match (operation, links.frame.as_deref()) {
        (Operation::Move(_) | Operation::Resize(_), Some(parent)) => {
          children.entry(parent).or_default().push(key)
        }
        _ => {}
      }

      match links.id.as_deref() {
        Some(id) => {
          let _ = by_id.insert(id, key);
        }
        None => {}
      }
    }

    let mut queue = slots.iter().copied().collect::<VecDeque<_>>();
    let mut selection = BTreeMap::new();
    let mut seen = slots;

    for _ in &self.elements {
      let key = match queue.pop_front() {
        Some(next) => next,
        None => break,
      };
      let Ok(position) = index(key);
      let record = match self.elements.get(position) {
        Some(record) => record,
        None => continue,
      };
      let path = match &record.drawing {
        Drawing::Editable(path) => path,
        Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => continue,
      };
      let _ = selection.insert(key, path.clone());
      let links = &record.links;
      let group = match links.groups.last().map(String::as_str) {
        Some(id) => groups.remove(id),
        None => None,
      };
      let dependents = match links.id.as_deref() {
        Some(id) => children.remove(id),
        None => None,
      };
      let parent = links
        .container
        .as_deref()
        .and_then(|id| by_id.get(id))
        .copied();

      for adjacent in group
        .into_iter()
        .flatten()
        .chain(dependents.into_iter().flatten())
        .chain(parent)
      {
        match seen.insert(adjacent).then_some(adjacent) {
          Some(new) => queue.push_back(new),
          None => {}
        }
      }
    }

    Ok(selection)
  }

  pub(super) fn related(
    &self,
    slots: BTreeSet<u32>,
    operation: Operation,
  ) -> Result<Vec<(u32, Record)>, Error> {
    let mut names = BTreeSet::new();

    for slot in &slots {
      let Ok(position) = index(*slot);

      match self
        .elements
        .get(position)
        .and_then(|record| record.links.id.as_deref())
      {
        Some(name) => {
          let _ = names.insert(name);
        }
        None => {}
      }
    }

    let mut edits = Vec::new();

    for (position, record) in self.elements.iter().enumerate() {
      let Ok(slot) = fitted::<_, u32>(position);
      let Ok(touches) = record.links.touches(&names);
      let selected = slots.contains(&slot);
      let mut fields = match (&record.drawing, selected, touches) {
        (Drawing::Editable(_) | Drawing::Fixed(_), true, _)
        | (Drawing::Editable(_) | Drawing::Fixed(_), false, Some(())) => {
          object(record.raw.get())?
        }
        _ => continue,
      };

      match (operation, selected) {
        (Operation::Erase, true) => set(&mut fields, "isDeleted", &true)?,
        (Operation::Erase, false) => detach(&mut fields, &record.links, &names)?,
        (Operation::Move(ends), true) => translate(&mut fields, ends)?,
        (Operation::Resize(scale), true) => resize(&mut fields, scale)?,
        (Operation::Move(_) | Operation::Resize(_), false) => {
          let changed = stretch(&mut fields, &record.links, &names, operation)?;

          match changed {
            Attachment::Unchanged => continue,
            Attachment::Moved => {}
          }
        }
      }

      let revised = Record::revised(fields)?;
      edits.push((slot, revised));
    }

    Ok(edits)
  }
}

pub(super) fn set<T: serde::Serialize>(
  fields: &mut Fields,
  key: &str,
  value: &T,
) -> Result<(), Error> {
  let raw = to_raw_value(value)?;
  let _ = fields.insert(key.to_owned(), raw);
  Ok(())
}

fn detach(fields: &mut Fields, links: &Links, names: &BTreeSet<&str>) -> Result<(), Error> {
  for (key, id) in [
    ("containerId", &links.container),
    ("frameId", &links.frame),
    ("startBinding", &links.start),
    ("endBinding", &links.end),
  ] {
    for _name in id.iter().reject(|name| !names.contains(name.as_str())) {
      set(fields, key, &())?;
    }
  }

  let references = optional::<Option<Vec<Box<RawValue>>>>(fields, "boundElements")?;
  let remaining: Vec<_> = references
    .into_iter()
    .flatten()
    .zip(&links.bound)
    .flat_map(|(reference, id)| (!names.contains(id.as_str())).then_some(reference))
    .collect();

  match links.bound.len().cmp(&remaining.len()) {
    std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Greater | std::cmp::Ordering::Less => {
      set(fields, "boundElements", &remaining)?
    }
  }

  Ok(())
}

pub(super) fn translate(fields: &mut Fields, [a, b]: [Point<i32>; 2]) -> Result<(), Error> {
  for (key, delta) in [
    ("x", b.x.within_limits_subtract(a.x)),
    ("y", b.y.within_limits_subtract(a.y)),
  ] {
    let coordinate = required::<f64>(fields, key)?;
    set(fields, key, &(coordinate + f64::from(delta)))?;
  }

  Ok(())
}

fn resize(fields: &mut Fields, scale: Resize) -> Result<(), Error> {
  let x = required(fields, "x")?;
  let y = required(fields, "y")?;
  let Ok(at) = scale.place(Point { x, y });
  set(fields, "x", &at.x)?;
  set(fields, "y", &at.y)?;
  let ratio = f64::from(scale.percent) / 100.0;

  for key in ["width", "height", "fontSize"] {
    let length = optional::<Option<f64>>(fields, key)?;

    match length {
      Some(size) => set(fields, key, &(size * ratio))?,
      None => {}
    }
  }

  let points = optional::<Option<Vec<[f64; 2]>>>(fields, "points")?;

  match points {
    Some(mut local) => {
      for [dx, dy] in &mut local {
        *dx *= ratio;
        *dy *= ratio;
      }

      set(fields, "points", &local)?;
    }
    None => {}
  }

  Ok(())
}

enum Attachment {
  Unchanged,
  Moved,
}

fn stretch(
  fields: &mut Fields,
  links: &Links,
  names: &BTreeSet<&str>,
  operation: Operation,
) -> Result<Attachment, Error> {
  let start = links.start.as_deref().is_some_and(|id| names.contains(id));
  let end = links.end.as_deref().is_some_and(|id| names.contains(id));

  match (start, end, operation) {
    (false, false, _) | (_, _, Operation::Erase) => return Ok(Attachment::Unchanged),
    (true, true, Operation::Move(ends)) => {
      translate(fields, ends)?;
      return Ok(Attachment::Moved);
    }
    (true, true, Operation::Resize(scale)) => {
      resize(fields, scale)?;
      return Ok(Attachment::Moved);
    }
    _ => {}
  }

  let mut points = required::<Vec<[f64; 2]>>(fields, "points")?;
  let left = required::<f64>(fields, "x")?;
  let top = required::<f64>(fields, "y")?;
  let origin = Point { x: left, y: top };
  let endpoint = match (start, points.as_slice()) {
    (true, [first, ..]) | (false, [.., first]) => first,
    (_, []) => return Ok(Attachment::Unchanged),
  };
  let [px, py] = *endpoint;
  let (dx, dy) = match operation {
    Operation::Move([a, b]) => (
      f64::from(b.x.within_limits_subtract(a.x)),
      f64::from(b.y.within_limits_subtract(a.y)),
    ),
    Operation::Resize(scale) => {
      let at = Point {
        x: origin.x + px,
        y: origin.y + py,
      };
      let Ok(next) = scale.place(at);
      (next.x - at.x, next.y - at.y)
    }
    Operation::Erase => return Ok(Attachment::Unchanged),
  };

  match (start, points.as_mut_slice()) {
    (true, [_, rest @ ..]) => {
      set(fields, "x", &(origin.x + dx))?;
      set(fields, "y", &(origin.y + dy))?;

      for [x, y] in rest {
        *x -= dx;
        *y -= dy;
      }
    }
    (false, [.., [x, y]]) => {
      *x += dx;
      *y += dy;
    }
    (_, []) => return Ok(Attachment::Unchanged),
  }

  let mut low = Point {
    x: 0.0_f64,
    y: 0.0_f64,
  };
  let mut high = low;

  for [x, y] in &points {
    low.x = low.x.min(*x);
    low.y = low.y.min(*y);
    high.x = high.x.max(*x);
    high.y = high.y.max(*y);
  }

  set(fields, "points", &points)?;
  set(fields, "width", &(high.x - low.x))?;
  set(fields, "height", &(high.y - low.y))?;
  Ok(Attachment::Moved)
}
