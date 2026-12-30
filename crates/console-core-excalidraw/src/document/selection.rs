//! Selection belongs to the session. A mutation prepares one reversible change,
//! including the dependent labels and both sides of each connection.

use super::relationships::{set, translate};
use super::{
  Change, Document, Drawing, Error, Fields, Operation, Record, object, optional, required,
};
use crate::gesture::{Draft, Pointer};
use crate::{Grouping, Marker, Mutation, Path, Scope, Selection, SelectionCommand, Style};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_geometry::Point;
use console_core_number_conversion::{fitted, index};
use console_core_state_machine::Never;
use std::collections::{BTreeMap, BTreeSet};

const ORIGIN: Point<i32> = Point { x: 0, y: 0 };

fn corners([a, b]: [Point<i32>; 2]) -> Result<[Point<i32>; 2], Never> {
  Ok([
    Point {
      x: a.x.min(b.x),
      y: a.y.min(b.y),
    },
    Point {
      x: a.x.max(b.x),
      y: a.y.max(b.y),
    },
  ])
}

#[derive(Default)]
struct CopyIds {
  elements: BTreeMap<String, String>,
  groups: BTreeMap<String, String>,
}

impl Document {
  fn selected<'a>(
    &'a self,
    slots: &'a BTreeSet<u32>,
  ) -> Result<impl Iterator<Item = (u32, &'a Record)> + 'a, Never> {
    Ok(slots.iter().flat_map(|slot| {
      let Ok(position) = index(*slot);
      self.elements.get(position).map(|record| (*slot, record))
    }))
  }

  pub(crate) fn picked(
    &self,
    slot: u32,
    slots: &BTreeSet<u32>,
    ends: [Point<i32>; 2],
  ) -> Result<BTreeMap<u32, Path>, Never> {
    match slots.get(&slot) {
      Some(_member) => self.expand(slots.clone(), Operation::Move(ends)),
      None => self.selection(slot, Operation::Move(ends)),
    }
  }

  pub(crate) fn enclosed(&self, ends: [Point<i32>; 2]) -> Result<BTreeSet<u32>, Never> {
    let Ok([a, b]) = corners(ends);

    match a.cmp(&b) {
      std::cmp::Ordering::Equal => return Ok(BTreeSet::new()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
    }

    let Ok(slots) = self.enclosed_slots(a, b);

    let Ok(expanded) = self.expand(slots, Operation::Move(ends));
    Ok(expanded.into_keys().collect())
  }

  fn enclosed_slots(&self, a: Point<i32>, b: Point<i32>) -> Result<BTreeSet<u32>, Never> {
    let mut slots = BTreeSet::new();

    for (position, record) in self.elements.iter().enumerate() {
      let path = match &record.drawing {
        Drawing::Editable(path) => path,
        Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => continue,
      };
      let inside = path.points.iter().all(|p| {
        [(p.x, a.x..=b.x), (p.y, a.y..=b.y)]
          .into_iter()
          .all(|(coordinate, limits)| limits.contains(&coordinate))
      });

      match inside.then_some(position) {
        Some(found) => {
          let Ok(slot) = fitted(found);
          let _ = slots.insert(slot);
        }
        None => {}
      }
    }

    Ok(slots)
  }

  pub(crate) fn bounds(
    &self,
    pointer: &Pointer,
    slots: &BTreeSet<u32>,
  ) -> Result<Option<[Point<i32>; 2]>, Never> {
    let Ok(records) = self.selected(slots);
    let paths = records.flat_map(|(_, record)| match &record.drawing {
      Drawing::Editable(path) => Some(path),
      Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => None,
    });

    match pointer {
      Pointer::Marquee(ends) => {
        let Ok(pair) = corners(*ends);
        Ok(Some(pair))
      }
      Pointer::Dragging(_, Draft::Move { selection, .. } | Draft::Resize { selection, .. }) => {
        extent(selection.values())
      }
      Pointer::Ready(_)
      | Pointer::Typing { .. }
      | Pointer::Dragging(_, Draft::Draw { .. } | Draft::Label { .. } | Draft::Erase(_)) => {
        extent(paths)
      }
    }
  }

  pub(crate) fn arrowheads(
    &self,
    slots: &BTreeSet<u32>,
  ) -> Result<Option<[Option<crate::Arrowhead>; 2]>, Never> {
    let Ok(mut records) = self.selected(slots);
    Ok(records.find_map(|(_, record)| match &record.drawing {
      Drawing::Editable(path) => path.arrowheads,
      Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => None,
    }))
  }

  fn marker(
    &self,
    slots: &BTreeSet<u32>,
    key: &str,
    head: Option<crate::Arrowhead>,
  ) -> Result<Option<Change>, Error> {
    let Ok(records) = self.selected(slots);
    let mut edits = Vec::new();

    for (slot, record) in records {
      match &record.drawing {
        Drawing::Editable(Path {
          arrowheads: Some(_),
          ..
        }) => {}
        Drawing::Editable(_) | Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => {
          continue;
        }
      }

      let revised = Self::marker_for_record(key, head, record)?;
      edits.push((slot, revised));
    }

    Ok((!edits.is_empty()).then_some(Change::Replace(edits)))
  }

  fn marker_for_record(
    key: &str,
    head: Option<crate::Arrowhead>,
    record: &Record,
  ) -> Result<Record, Error> {
    let mut fields = object(record.raw.get())?;
    set(&mut fields, key, &head)?;
    Record::revised(fields)
  }

  pub(crate) fn edit(
    &mut self,
    slots: &mut BTreeSet<u32>,
    selection: Selection,
  ) -> Result<Option<Change>, Error> {
    match (SelectionCommand::from(selection), slots.len()) {
      (SelectionCommand::Scope(scope), _) => self.set_scope(slots, scope),
      (_, 0) => Ok(None),
      (SelectionCommand::Grouping(command), _) => self.grouping(slots, command),
      (SelectionCommand::Mutation(command), _) => self.mutate(slots, command),
      (SelectionCommand::Marker(command), _) => self.mark(slots, command),
    }
  }

  fn set_scope(&self, slots: &mut BTreeSet<u32>, scope: Scope) -> Result<Option<Change>, Error> {
    match scope {
      Scope::All => {
        let Ok(all) = self.enclosed([
          Point {
            x: i32::MIN,
            y: i32::MIN,
          },
          Point {
            x: i32::MAX,
            y: i32::MAX,
          },
        ]);
        *slots = all;
        Ok(None)
      }
      Scope::Clear => {
        slots.clear();
        Ok(None)
      }
    }
  }

  fn mutate(
    &mut self,
    slots: &mut BTreeSet<u32>,
    command: Mutation,
  ) -> Result<Option<Change>, Error> {
    match command {
      Mutation::Nudge(ORIGIN) => Ok(None),
      Mutation::Nudge(delta) => self
        .replace(slots.clone(), Operation::Move([ORIGIN, delta]))
        .map(Some),
      Mutation::Delete => {
        let change = self.replace(slots.clone(), Operation::Erase)?;
        slots.clear();
        Ok(Some(change))
      }
      Mutation::Duplicate => self.duplicate(slots),
    }
  }

  fn grouping(
    &mut self,
    slots: &BTreeSet<u32>,
    command: Grouping,
  ) -> Result<Option<Change>, Error> {
    match (command, slots.len()) {
      (Grouping::Group, 1) => Ok(None),
      (Grouping::Group, _) => {
        let serial = self.fresh()?;
        self.regroup(slots, Some(format!("legion-{serial}")))
      }
      (Grouping::Ungroup, _) => self.regroup(slots, None),
    }
  }

  fn mark(&self, slots: &BTreeSet<u32>, command: Marker) -> Result<Option<Change>, Error> {
    match command {
      Marker::StartArrowhead(head) => self.marker(slots, "startArrowhead", head),
      Marker::EndArrowhead(head) => self.marker(slots, "endArrowhead", head),
    }
  }

  fn regroup(&self, slots: &BTreeSet<u32>, new: Option<String>) -> Result<Option<Change>, Error> {
    let Ok(records) = self.selected(slots);
    let mut edits = Vec::new();

    for (slot, record) in records {
      let group = Self::change_group(record, new.as_ref())?;
      edits.extend(group.map(|revised| (slot, revised)));
    }

    Ok((!edits.is_empty()).then_some(Change::Replace(edits)))
  }

  fn change_group(record: &Record, new: Option<&String>) -> Result<Option<Record>, Error> {
    let mut fields = object(record.raw.get())?;
    let mut groups = record.links.groups.clone();

    match (new, groups.len()) {
      (Some(id), _) => groups.push(id.clone()),
      (None, 0) => return Ok(None),
      (None, _) => {
        let _ = groups.pop();
      }
    }

    set(&mut fields, "groupIds", &groups)?;
    Record::revised(fields).map(Some)
  }

  pub(crate) fn restyle(
    &self,
    slots: &BTreeSet<u32>,
    previous: Style,
    style: Style,
  ) -> Result<Option<Change>, Error> {
    let Ok(records) = self.selected(slots);
    let mut edits = Vec::new();

    for (slot, record) in records {
      let styled = Self::restyled(record, previous, style)?;
      edits.extend(styled.map(|revised| (slot, revised)));
    }

    Ok((!edits.is_empty()).then_some(Change::Replace(edits)))
  }

  fn restyled(record: &Record, previous: Style, style: Style) -> Result<Option<Record>, Error> {
    let mut fields = object(record.raw.get())?;
    let mut changes = Self::restyle_for_record(previous, style)?;
    changes.retain(|key, value| fields.get(key).map(|prior| prior.get()) != Some(value.get()));

    match changes.len() {
      0 => Ok(None),
      _ => {
        fields.append(&mut changes);
        Record::revised(fields).map(Some)
      }
    }
  }

  fn restyle_for_record(
    previous: Style,
    style: Style,
  ) -> Result<BTreeMap<String, std::boxed::Box<serde_json::value::RawValue>>, Error> {
    let mut changes = Self::stroke_color_changes(previous, style)?;

    Self::change_stroke_pattern(previous, style, &mut changes)?;

    Self::change_stroke_width(previous, style, &mut changes)?;

    Self::change_fill_color(previous, style, &mut changes)?;
    Ok(changes)
  }

  fn stroke_color_changes(previous: Style, style: Style) -> Result<Fields, Error> {
    let mut changes = Fields::new();

    match previous.stroke.cmp(&style.stroke) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => set(
        &mut changes,
        "strokeColor",
        &format!("#{:06x}", style.stroke.min(0xffffff)),
      )?,
    }

    Ok(changes)
  }

  fn change_stroke_pattern(
    previous: Style,
    style: Style,
    changes: &mut Fields,
  ) -> Result<(), Error> {
    match (previous.pattern, style.pattern) {
      (crate::Stroke::Solid, crate::Stroke::Solid)
      | (crate::Stroke::Dotted, crate::Stroke::Dotted)
      | (crate::Stroke::Dashed, crate::Stroke::Dashed) => {}
      _ => set(changes, "strokeStyle", &style.pattern)?,
    }

    Ok(())
  }

  fn change_stroke_width(
    previous: Style,
    style: Style,
    changes: &mut Fields,
  ) -> Result<(), Error> {
    match previous.width.cmp(&style.width) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        set(changes, "strokeWidth", &style.width.clamp(1, 32))?
      }
    }

    Ok(())
  }

  fn change_fill_color(previous: Style, style: Style, changes: &mut Fields) -> Result<(), Error> {
    match previous.fill.cmp(&style.fill) {
      std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
        let fill = match style.fill {
          Some(rgb) => format!("#{:06x}", rgb.min(0xffffff)),
          None => String::from("transparent"),
        };
        set(changes, "backgroundColor", &fill)?;
      }
    }

    Ok(())
  }

  fn duplicate(&mut self, slots: &mut BTreeSet<u32>) -> Result<Option<Change>, Error> {
    let mut ids = CopyIds::default();
    let mut batch = Vec::new();

    for slot in slots.iter() {
      let Ok(position) = index(*slot);
      let mut fields = match self.elements.get(position) {
        Some(record) => object(record.raw.get())?,
        None => continue,
      };

      self.prepare_copy(&mut fields, &mut ids)?;
      batch.push(fields);
    }

    self.duplicated_records(slots, &ids.elements, batch)
  }

  fn prepare_copy(&mut self, fields: &mut Fields, ids: &mut CopyIds) -> Result<(), Error> {
    self.assign_copy_id(&mut ids.elements, fields)?;
    let copied = self.copy_groups(&mut ids.groups, fields)?;
    set(fields, "groupIds", &copied)?;
    set(fields, "index", &())?;

    translate(fields, [ORIGIN, Point { x: 20, y: 20 }])
  }

  fn assign_copy_id(
    &mut self,
    ids: &mut BTreeMap<String, String>,
    fields: &mut Fields,
  ) -> Result<(), Error> {
    let serial = self.fresh()?;
    let id = format!("legion-{serial}");
    let old = optional::<Option<String>>(fields, "id")?;

    match old {
      Some(key) => {
        let _ = ids.insert(key, id.clone());
      }
      None => {}
    }

    set(fields, "id", &id)
  }

  fn copy_groups(
    &mut self,
    groups: &mut BTreeMap<String, String>,
    fields: &Fields,
  ) -> Result<Vec<String>, Error> {
    let original = optional::<Option<Vec<String>>>(fields, "groupIds")?;
    let mut copied = Vec::new();

    for name in original.into_iter().flatten() {
      let next = match groups.entry(name) {
        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::btree_map::Entry::Vacant(entry) => {
          let group = self.fresh()?;
          entry.insert(format!("legion-{group}"))
        }
      };
      copied.push(next.clone());
    }

    Ok(copied)
  }

  fn duplicated_records(
    &self,
    slots: &mut BTreeSet<u32>,
    ids: &BTreeMap<String, String>,
    batch: Vec<Fields>,
  ) -> Result<Option<Change>, Error> {
    let mut copies = Vec::new();
    let mut picked = BTreeSet::new();
    let Ok(first) = fitted::<_, u32>(self.elements.len());

    for mut fields in batch {
      remap(&mut fields, ids)?;
      let record = Record::revised(fields)?;
      let Ok(offset) = fitted::<_, u32>(copies.len());
      let _ = picked.insert(first.within_limits_add(offset));
      copies.push(record);
    }

    *slots = picked;
    Ok(Some(Change::Append(copies, Vec::new())))
  }
}

fn extent<'a>(paths: impl Iterator<Item = &'a Path>) -> Result<Option<[Point<i32>; 2]>, Never> {
  let mut points = paths.flat_map(|path| &path.points);
  let mut low = match points.next() {
    Some(first) => *first,
    None => return Ok(None),
  };
  let mut high = low;

  for point in points {
    low.x = low.x.min(point.x);
    low.y = low.y.min(point.y);
    high.x = high.x.max(point.x);
    high.y = high.y.max(point.y);
  }

  Ok(Some([low, high]))
}

fn remap(fields: &mut Fields, ids: &BTreeMap<String, String>) -> Result<(), Error> {
  remap_parents(fields, ids)?;

  for key in ["startBinding", "endBinding"] {
    let binding = optional::<Option<Fields>>(fields, key)?;

    for link in binding.into_iter() {
      remap_binding(fields, key, link, ids)?;
    }
  }

  remap_bound_elements(fields, ids)
}

fn remap_parents(fields: &mut Fields, ids: &BTreeMap<String, String>) -> Result<(), Error> {
  for key in ["containerId", "frameId"] {
    let old = optional::<Option<String>>(fields, key)?;

    match old {
      Some(id) => set(fields, key, &ids.get(&id))?,
      None => {}
    }
  }

  Ok(())
}

fn remap_binding(
  fields: &mut Fields,
  key: &str,
  mut link: Fields,
  ids: &BTreeMap<String, String>,
) -> Result<(), Error> {
  let id = required::<String>(&link, "elementId")?;

  match ids.get(&id) {
    Some(target) => {
      set(&mut link, "elementId", target)?;
      set(fields, key, &link)
    }
    None => set(fields, key, &()),
  }
}

fn remap_bound_elements(
  fields: &mut Fields,
  ids: &BTreeMap<String, String>,
) -> Result<(), Error> {
  let references = optional::<Option<Vec<Fields>>>(fields, "boundElements")?;
  let mut copied = Vec::new();

  for link in references.into_iter().flatten() {
    let reference = remap_reference(link, ids)?;
    copied.extend(reference);
  }

  set(fields, "boundElements", &copied)
}

fn remap_reference(
  mut link: Fields,
  ids: &BTreeMap<String, String>,
) -> Result<Option<Fields>, Error> {
  let id = required::<String>(&link, "id")?;

  match ids.get(&id) {
    Some(target) => {
      set(&mut link, "id", target)?;
      Ok(Some(link))
    }
    None => Ok(None),
  }
}
