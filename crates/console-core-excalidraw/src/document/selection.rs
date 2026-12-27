//! Selection belongs to the session. A mutation prepares one reversible change,
//! including the dependent labels and both sides of each connection.

use console_core_arithmetic::WithinLimitsAdd;
use super::relationships::{set, translate};
use super::{
  Change, Document, Drawing, Error, Fields, Operation, Record, object, optional, required,
};
use crate::gesture::{Draft, Pointer};
use crate::{Path, Selection, Style};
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

    let mut slots = BTreeSet::new();

    for (position, record) in self.elements.iter().enumerate() {
      let path = match &record.drawing {
        Drawing::Editable(path) => path,
        Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => continue,
      };
      let inside = path
        .points
        .iter()
        .all(|p| (a.x..=b.x).contains(&p.x) && (a.y..=b.y).contains(&p.y));

      match inside.then_some(position) {
        Some(found) => {
          let Ok(slot) = fitted(found);
          let _ = slots.insert(slot);
        }
        None => {}
      }
    }

    let Ok(expanded) = self.expand(slots, Operation::Move(ends));
    Ok(expanded.into_keys().collect())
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

      let mut fields = object(record.raw.get())?;
      set(&mut fields, key, &head)?;
      let revised = Record::revised(fields)?;
      edits.push((slot, revised));
    }

    Ok((!edits.is_empty()).then_some(Change::Replace(edits)))
  }

  pub(crate) fn edit(
    &mut self,
    slots: &mut BTreeSet<u32>,
    command: Selection,
  ) -> Result<Option<Change>, Error> {
    match (command, slots.len()) {
      (Selection::All, _) => {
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
      (Selection::Clear, _) => {
        slots.clear();
        Ok(None)
      }
      (_, 0) | (Selection::Group, 1) | (Selection::Nudge(ORIGIN), _) => Ok(None),
      (Selection::Nudge(delta), _) => {
        let edits = self.related(slots.clone(), Operation::Move([ORIGIN, delta]))?;
        Ok(Some(Change::Replace(edits)))
      }
      (Selection::Delete, _) => {
        let edits = self.related(slots.clone(), Operation::Erase)?;
        slots.clear();
        Ok(Some(Change::Replace(edits)))
      }
      (Selection::Group, _) => {
        let serial = self.fresh()?;
        self.regroup(slots, Some(format!("legion-{serial}")))
      }
      (Selection::Ungroup, _) => self.regroup(slots, None),
      (Selection::StartArrowhead(head), _) => self.marker(slots, "startArrowhead", head),
      (Selection::EndArrowhead(head), _) => self.marker(slots, "endArrowhead", head),
      (Selection::Duplicate, _) => self.duplicate(slots),
    }
  }

  fn regroup(&self, slots: &BTreeSet<u32>, new: Option<String>) -> Result<Option<Change>, Error> {
    let Ok(records) = self.selected(slots);
    let mut edits = Vec::new();

    for (slot, record) in records {
      let mut fields = object(record.raw.get())?;
      let mut groups = record.links.groups.clone();

      match &new {
        Some(id) => groups.push(id.clone()),
        None => match groups.pop() {
          Some(_removed) => {}
          None => continue,
        },
      }

      set(&mut fields, "groupIds", &groups)?;
      let revised = Record::revised(fields)?;
      edits.push((slot, revised));
    }

    Ok((!edits.is_empty()).then_some(Change::Replace(edits)))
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
      let mut fields = object(record.raw.get())?;
      let mut changes = Fields::new();

      match previous.stroke.cmp(&style.stroke) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => set(
          &mut changes,
          "strokeColor",
          &format!("#{:06x}", style.stroke.min(0xffffff)),
        )?,
      }

      match (previous.pattern, style.pattern) {
        (crate::Stroke::Solid, crate::Stroke::Solid)
        | (crate::Stroke::Dotted, crate::Stroke::Dotted)
        | (crate::Stroke::Dashed, crate::Stroke::Dashed) => {}
        _ => set(&mut changes, "strokeStyle", &style.pattern)?,
      }

      match previous.width.cmp(&style.width) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          set(&mut changes, "strokeWidth", &style.width.clamp(1, 32))?
        }
      }

      match previous.fill.cmp(&style.fill) {
        std::cmp::Ordering::Equal => {}
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
          let fill = match style.fill {
            Some(rgb) => format!("#{:06x}", rgb.min(0xffffff)),
            None => String::from("transparent"),
          };
          set(&mut changes, "backgroundColor", &fill)?;
        }
      }

      changes.retain(|key, value| fields.get(key).map(|prior| prior.get()) != Some(value.get()));

      match changes.len() {
        0 => continue,
        _ => fields.append(&mut changes),
      }

      let revised = Record::revised(fields)?;
      edits.push((slot, revised));
    }

    Ok((!edits.is_empty()).then_some(Change::Replace(edits)))
  }

  fn duplicate(&mut self, slots: &mut BTreeSet<u32>) -> Result<Option<Change>, Error> {
    let mut ids = BTreeMap::new();
    let mut groups = BTreeMap::<String, String>::new();
    let mut batch = Vec::new();

    for slot in slots.iter() {
      let Ok(position) = index(*slot);
      let mut fields = match self.elements.get(position) {
        Some(record) => object(record.raw.get())?,
        None => continue,
      };
      let serial = self.fresh()?;
      let id = format!("legion-{serial}");
      let old = optional::<Option<String>>(&fields, "id")?;

      match old {
        Some(key) => {
          let _ = ids.insert(key, id.clone());
        }
        None => {}
      }

      set(&mut fields, "id", &id)?;
      let original = optional::<Option<Vec<String>>>(&fields, "groupIds")?;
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

      set(&mut fields, "groupIds", &copied)?;
      set(&mut fields, "index", &())?;
      translate(&mut fields, [ORIGIN, Point { x: 20, y: 20 }])?;
      batch.push(fields);
    }

    let mut copies = Vec::new();
    let mut picked = BTreeSet::new();
    let Ok(first) = fitted::<_, u32>(self.elements.len());

    for mut fields in batch {
      remap(&mut fields, &ids)?;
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
  for key in ["containerId", "frameId"] {
    let old = optional::<Option<String>>(fields, key)?;

    match old {
      Some(id) => set(fields, key, &ids.get(&id))?,
      None => {}
    }
  }

  for key in ["startBinding", "endBinding"] {
    let binding = optional::<Option<Fields>>(fields, key)?;
    let mut link = match binding {
      Some(link) => link,
      None => continue,
    };
    let id = required::<String>(&link, "elementId")?;

    match ids.get(&id) {
      Some(target) => {
        set(&mut link, "elementId", target)?;
        set(fields, key, &link)?;
      }
      None => set(fields, key, &())?,
    }
  }

  let references = optional::<Option<Vec<Fields>>>(fields, "boundElements")?;
  let mut copied = Vec::new();

  for mut link in references.into_iter().flatten() {
    let id = required::<String>(&link, "id")?;

    match ids.get(&id) {
      Some(target) => {
        set(&mut link, "id", target)?;
        copied.push(link);
      }
      None => {}
    }
  }

  set(fields, "boundElements", &copied)
}
