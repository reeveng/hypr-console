//! A move or erase is a single transaction over the related records. Keep
//! the original fields of each record until every replacement is ready.

use super::{
  Document, Drawing, Error, Fields, RawValue, Record, object, optional, required, to_raw_value,
};
use crate::Path;
use crate::resize::Resize;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_geometry::Point;
use console_core_iteration::reject::*;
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
    let links = Self {
      id,
      groups,
      container,
      frame,
      ..Self::default()
    };

    links.with_bindings(fields)
  }

  fn with_bindings(mut self, fields: &Fields) -> Result<Self, Error> {
    let start = endpoint(fields, "startBinding")?;
    let end = endpoint(fields, "endBinding")?;
    self.start = start;
    self.end = end;
    let related = optional::<Option<Vec<Fields>>>(fields, "boundElements")?;

    for reference in related.into_iter().flatten() {
      let name = required(&reference, "id")?;
      self.bound.push(name);
    }

    Ok(self)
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

#[derive(Clone, Copy)]
enum Role {
  Selected,
  Linked,
}

struct Anchor {
  slot: u32,
  id: String,
  fields: Fields,
}

impl Anchor {
  fn hit(record: &Record, at: Point<i32>) -> Result<Option<&str>, Never> {
    let (id, path) = match (&record.links.id, &record.drawing) {
      (Some(id), Drawing::Editable(path)) => (id, path),
      _ => return Ok(None),
    };
    let Ok(hit) = path.hits(at);

    Ok(match hit {
      console_core_geometry::Containment::Outside => None,
      console_core_geometry::Containment::Inside => Some(id),
    })
  }

  fn from_record(slot: u32, record: &Record, id: &str) -> Result<Option<Self>, Error> {
    let fields = object(record.raw.get())?;
    let kind = required::<super::Kind>(&fields, "type")?;

    match kind {
      super::Kind::Rectangle
      | super::Kind::Diamond
      | super::Kind::Ellipse
      | super::Kind::Image => Ok(Some(Self {
        slot,
        id: id.to_owned(),
        fields,
      })),
      super::Kind::Arrow
      | super::Kind::Line
      | super::Kind::Frame
      | super::Kind::Freedraw
      | super::Kind::Text => Ok(None),
    }
  }

  fn bind(mut self, id: &str) -> Result<(u32, Record), Error> {
    let mut refs = Document::attach_for_anchor(&self.fields)?;
    let link = to_raw_value(&serde_json::json!({"type":"arrow","id":id}))?;
    refs.push(link);
    set(&mut self.fields, "boundElements", &refs)?;
    let updated = Record::revised(self.fields)?;
    Ok((self.slot, updated))
  }
}

#[derive(Default)]
struct SelectionIndex<'a> {
  groups: BTreeMap<&'a str, Vec<u32>>,
  children: BTreeMap<&'a str, Vec<u32>>,
  by_id: BTreeMap<&'a str, u32>,
}

impl<'a> SelectionIndex<'a> {
  fn build(elements: &'a [Record], operation: Operation) -> Result<Self, Never> {
    let mut lookup = Self::default();

    for (position, record) in elements.iter().enumerate() {
      let Ok(key) = fitted::<_, u32>(position);
      let links = &record.links;
      let Ok(()) = lookup.add_membership(key, links, operation);

      for id in links.id.iter() {
        let _ = lookup.by_id.insert(id, key);
      }
    }

    Ok(lookup)
  }

  fn add_membership(
    &mut self,
    key: u32,
    links: &'a Links,
    operation: Operation,
  ) -> Result<(), Never> {
    for group in links.groups.iter().rev().take(1) {
      self.groups.entry(group).or_default().push(key);
    }

    for parent in links.container.iter() {
      self.children.entry(parent).or_default().push(key);
    }

    match (operation, links.frame.as_deref()) {
      (Operation::Move(_) | Operation::Resize(_), Some(parent)) => {
        self.children.entry(parent).or_default().push(key)
      }
      _ => {}
    }

    Ok(())
  }

  fn take_related(
    index: &mut BTreeMap<&str, Vec<u32>>,
    id: Option<&String>,
  ) -> Result<Option<Vec<u32>>, Never> {
    Ok(match id {
      Some(key) => index.remove(key.as_str()),
      None => None,
    })
  }

  fn enqueue(
    &mut self,
    links: &Links,
    queue: &mut VecDeque<u32>,
    seen: &mut BTreeSet<u32>,
  ) -> Result<(), Never> {
    let Ok(group) = Self::take_related(&mut self.groups, links.groups.last());
    let Ok(dependents) = Self::take_related(&mut self.children, links.id.as_ref());
    let parent = links
      .container
      .as_deref()
      .and_then(|id| self.by_id.get(id))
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

    Ok(())
  }
}

impl Document {
  fn anchor(&self, at: Point<i32>) -> Result<Option<Anchor>, Error> {
    for (position, record) in self.elements.iter().enumerate().rev() {
      let Ok(hit) = Anchor::hit(record, at);

      for id in hit.into_iter() {
        let Ok(slot) = fitted(position);
        let anchor = Anchor::from_record(slot, record, id)?;

        match anchor {
          Some(found) => return Ok(Some(found)),
          None => {}
        }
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
    let endpoints = start
      .as_ref()
      .zip(end.as_ref())
      .map(|(first, last)| first.slot.cmp(&last.slot));

    match endpoints {
      Some(std::cmp::Ordering::Equal) => Ok(Vec::new()),
      Some(std::cmp::Ordering::Less | std::cmp::Ordering::Greater) | None => {
        Self::bind_endpoints(arrow, &id, start, end)
      }
    }
  }

  fn bind_endpoints(
    arrow: &mut Fields,
    id: &str,
    start: Option<Anchor>,
    end: Option<Anchor>,
  ) -> Result<Vec<(u32, Record)>, Error> {
    let mut edits = Vec::new();

    for (key, anchor) in [("startBinding", start), ("endBinding", end)] {
      let target = match anchor {
        Some(attachment) => attachment,
        None => continue,
      };
      let binding = serde_json::json!({"elementId":target.id,"focus":0,"gap":1});
      set(arrow, key, &binding)?;
      let updated = target.bind(id)?;
      edits.push(updated);
    }

    Ok(edits)
  }

  fn attach_for_anchor(fields: &Fields) -> Result<Vec<Box<RawValue>>, Error> {
    let prior = optional::<Option<Vec<Box<RawValue>>>>(fields, "boundElements")?;
    Ok(match prior {
      Some(items) => items,
      None => Vec::new(),
    })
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
    let Ok(mut lookup) = SelectionIndex::build(&self.elements, operation);
    let mut queue = slots.iter().copied().collect::<VecDeque<_>>();
    let mut selection = BTreeMap::new();
    let mut seen = slots;

    for _ in &self.elements {
      let key = match queue.pop_front() {
        Some(next) => next,
        None => break,
      };
      let Ok(editable) = self.editable(key);
      let (path, links) = match editable {
        Some(found) => found,
        None => continue,
      };
      let _ = selection.insert(key, path.clone());
      let Ok(()) = lookup.enqueue(links, &mut queue, &mut seen);
    }

    Ok(selection)
  }

  fn editable(&self, key: u32) -> Result<Option<(&Path, &Links)>, Never> {
    let Ok(position) = index(key);

    Ok(
      self
        .elements
        .get(position)
        .and_then(|record| match &record.drawing {
          Drawing::Editable(path) => Some((path, &record.links)),
          Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => None,
        }),
    )
  }

  pub(super) fn related(
    &self,
    slots: BTreeSet<u32>,
    operation: Operation,
  ) -> Result<Vec<(u32, Record)>, Error> {
    let Ok(names) = self.related_names(&slots);

    let mut edits = Vec::new();

    for (position, record) in self.elements.iter().enumerate() {
      let Ok(slot) = fitted::<_, u32>(position);
      let update = Self::related_edit(record, slots.get(&slot), &names, operation)?;
      edits.extend(update.map(|revised| (slot, revised)));
    }

    Ok(edits)
  }

  fn related_edit(
    record: &Record,
    selected: Option<&u32>,
    names: &BTreeSet<&str>,
    operation: Operation,
  ) -> Result<Option<Record>, Error> {
    let Ok(touches) = record.links.touches(names);
    let role = match (&record.drawing, selected, touches) {
      (Drawing::Editable(_) | Drawing::Fixed(_), Some(_), _) => Role::Selected,
      (Drawing::Editable(_) | Drawing::Fixed(_), None, Some(())) => Role::Linked,
      _ => return Ok(None),
    };
    let mut fields = object(record.raw.get())?;
    let changed = Self::update_linked(&mut fields, &record.links, names, operation, role)?;
    Self::revision(fields, changed)
  }

  fn update_linked(
    fields: &mut Fields,
    links: &Links,
    names: &BTreeSet<&str>,
    operation: Operation,
    role: Role,
  ) -> Result<Attachment, Error> {
    let update = match (operation, role) {
      (Operation::Erase, Role::Selected) => set(fields, "isDeleted", &true),
      (Operation::Erase, Role::Linked) => detach(fields, links, names),
      (Operation::Move(ends), Role::Selected) => translate(fields, ends),
      (Operation::Resize(scale), Role::Selected) => resize(fields, scale),
      (Operation::Move(_) | Operation::Resize(_), Role::Linked) => {
        return stretch(fields, links, names, operation);
      }
    };
    update.map(|()| Attachment::Moved)
  }

  fn revision(fields: Fields, changed: Attachment) -> Result<Option<Record>, Error> {
    match changed {
      Attachment::Unchanged => Ok(None),
      Attachment::Moved => Record::revised(fields).map(Some),
    }
  }

  fn related_names(&self, slots: &BTreeSet<u32>) -> Result<BTreeSet<&str>, Never> {
    let mut names = BTreeSet::new();

    for slot in slots {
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

    Ok(names)
  }
}

pub(super) fn set<T: serde::Serialize + ?Sized>(
  fields: &mut Fields,
  key: &str,
  value: &T,
) -> Result<(), Error> {
  let raw = to_raw_value(value)?;
  let _ = fields.insert(key.to_owned(), raw);
  Ok(())
}

fn detach(fields: &mut Fields, links: &Links, names: &BTreeSet<&str>) -> Result<(), Error> {
  let references = detach_references(fields, links, names)?;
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

fn detach_references(
  fields: &mut Fields,
  links: &Links,
  names: &BTreeSet<&str>,
) -> Result<Option<Vec<Box<RawValue>>>, Error> {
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

  optional::<Option<Vec<Box<RawValue>>>>(fields, "boundElements")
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
  resize_fields(fields, scale)?;
  resize_lengths(fields, scale)?;
  resize_points(fields, scale)
}

fn resize_lengths(fields: &mut Fields, scale: Resize) -> Result<(), Error> {
  let ratio = f64::from(scale.percent) / 100.0;

  for key in ["width", "height", "fontSize"] {
    let length = optional::<Option<f64>>(fields, key)?;

    match length {
      Some(size) => set(fields, key, &(size * ratio))?,
      None => {}
    }
  }

  Ok(())
}

fn resize_points(fields: &mut Fields, scale: Resize) -> Result<(), Error> {
  let ratio = f64::from(scale.percent) / 100.0;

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

fn resize_fields(fields: &mut Fields, scale: Resize) -> Result<(), Error> {
  let x = required(fields, "x")?;
  let y = required(fields, "y")?;
  let Ok(at) = scale.place(Point { x, y });
  set(fields, "x", &at.x)?;
  set(fields, "y", &at.y)?;
  Ok(())
}

enum Attachment {
  Unchanged,
  Moved,
}

#[derive(Clone, Copy)]
enum AttachedEnd {
  Start,
  End,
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
    (false, false, _) | (_, _, Operation::Erase) => Ok(Attachment::Unchanged),
    (true, true, Operation::Move(ends)) => translate(fields, ends).map(|()| Attachment::Moved),
    (true, true, Operation::Resize(scale)) => resize(fields, scale).map(|()| Attachment::Moved),
    (true, false, _) => move_endpoint(fields, AttachedEnd::Start, operation),
    (false, true, _) => move_endpoint(fields, AttachedEnd::End, operation),
  }
}

fn move_endpoint(
  fields: &mut Fields,
  end: AttachedEnd,
  operation: Operation,
) -> Result<Attachment, Error> {
  let (mut points, origin) = connector_points(fields)?;
  let endpoint = match (end, points.as_slice()) {
    (AttachedEnd::Start, [first, ..]) | (AttachedEnd::End, [.., first]) => *first,
    (_, []) => return Ok(Attachment::Unchanged),
  };
  let Ok(shift) = endpoint_shift(operation, origin, endpoint);

  match shift {
    Some(delta) => shift_endpoint(fields, end, origin, &mut points, delta),
    None => Ok(Attachment::Unchanged),
  }
}

fn endpoint_shift(
  operation: Operation,
  origin: Point<f64>,
  [px, py]: [f64; 2],
) -> Result<Option<[f64; 2]>, Never> {
  Ok(match operation {
    Operation::Move([a, b]) => Some([
      f64::from(b.x.within_limits_subtract(a.x)),
      f64::from(b.y.within_limits_subtract(a.y)),
    ]),
    Operation::Resize(scale) => {
      let at = Point {
        x: origin.x + px,
        y: origin.y + py,
      };
      let Ok(next) = scale.place(at);

      Some([next.x - at.x, next.y - at.y])
    }
    Operation::Erase => None,
  })
}

fn shift_endpoint(
  fields: &mut Fields,
  end: AttachedEnd,
  origin: Point<f64>,
  points: &mut [[f64; 2]],
  delta: [f64; 2],
) -> Result<Attachment, Error> {
  match (end, &mut *points) {
    (AttachedEnd::Start, [_, rest @ ..]) => shift_origin(fields, origin, rest, delta)?,
    (AttachedEnd::End, [.., [x, y]]) => {
      let [dx, dy] = delta;
      *x += dx;
      *y += dy;
    }
    (_, []) => return Ok(Attachment::Unchanged),
  }

  update_connector_bounds(fields, points)
}

fn shift_origin(
  fields: &mut Fields,
  origin: Point<f64>,
  rest: &mut [[f64; 2]],
  [dx, dy]: [f64; 2],
) -> Result<(), Error> {
  set(fields, "x", &(origin.x + dx))?;
  set(fields, "y", &(origin.y + dy))?;

  for [x, y] in rest {
    *x -= dx;
    *y -= dy;
  }

  Ok(())
}

fn connector_points(fields: &Fields) -> Result<(Vec<[f64; 2]>, Point<f64>), Error> {
  let points = required::<Vec<[f64; 2]>>(fields, "points")?;
  let left = required::<f64>(fields, "x")?;
  let top = required::<f64>(fields, "y")?;
  let origin = Point { x: left, y: top };
  Ok((points, origin))
}

fn update_connector_bounds(
  fields: &mut Fields,
  points: &[[f64; 2]],
) -> Result<Attachment, Error> {
  let mut low = Point {
    x: 0.0_f64,
    y: 0.0_f64,
  };
  let mut high = low;

  for [x, y] in points {
    low.x = low.x.min(*x);
    low.y = low.y.min(*y);
    high.x = high.x.max(*x);
    high.y = high.y.max(*y);
  }

  set(fields, "points", points)?;
  set(fields, "width", &(high.x - low.x))?;
  set(fields, "height", &(high.y - low.y))?;
  Ok(Attachment::Moved)
}
