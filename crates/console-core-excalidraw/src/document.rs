//! Keep the original JSON for every untouched field. New element defaults and
//! local path coordinates adapt excalidraw-document 0.2.0, src/model.rs, under
//! the MIT license in LICENSE-excalidraw-document.

use crate::gesture::{Draft, Pointer};
use crate::outline::{Kind, Path, rounded};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::{Containment, Point};
use console_core_iteration::reject::*;
use console_core_number_conversion::{fitted, index, whole_u32};
use console_core_state_machine::Never;
use serde::{Deserialize, Serialize};
use serde_json::{
  Error, json,
  value::{RawValue, to_raw_value},
};
use std::collections::{BTreeMap, BTreeSet};

mod relationships;
mod selection;
use relationships::Links;
pub(crate) use relationships::Operation;

type Fields = BTreeMap<String, Box<RawValue>>;

#[derive(Deserialize)]
enum Format {
  #[serde(rename = "excalidraw")]
  Excalidraw,
}

const MAX_SCENE_BYTES: u32 = 16 * 1024 * 1024;

struct Object;

impl<'de> serde::de::Visitor<'de> for Object {
  type Value = Fields;

  fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    out.write_str("an object with unique field names")
  }

  fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Fields, M::Error> {
    let mut fields = Fields::new();

    for _ in 0..MAX_SCENE_BYTES {
      let pair = map.next_entry::<String, Box<RawValue>>()?;

      match pair {
        None => return Ok(fields),
        Some((key, value)) => match fields.entry(key) {
          std::collections::btree_map::Entry::Vacant(slot) => {
            let _ = slot.insert(value);
          }
          std::collections::btree_map::Entry::Occupied(slot) => {
            return Err(serde::de::Error::custom(format!(
              "duplicate field {}",
              slot.key()
            )));
          }
        },
      }
    }

    Err(serde::de::Error::custom("too many fields"))
  }
}

fn object(source: &str) -> Result<Fields, Error> {
  let mut decoder = serde_json::Deserializer::from_str(source);
  let fields = serde::Deserializer::deserialize_map(&mut decoder, Object)?;
  decoder.end()?;
  Ok(fields)
}

fn required<T: serde::de::DeserializeOwned>(fields: &Fields, key: &str) -> Result<T, Error> {
  match fields.get(key) {
    Some(raw) => serde_json::from_str(raw.get()),
    None => Err(serde::de::Error::custom(format!("missing field {key}"))),
  }
}

#[derive(Default)]
pub(crate) struct Document {
  fields: Fields,
  elements: Vec<Record>,
  imported: BTreeSet<String>,
  serial: u32,
}

#[derive(Serialize)]
#[serde(transparent)]
pub(crate) struct Record {
  raw: Box<RawValue>,
  #[serde(skip)]
  drawing: Drawing,
  #[serde(skip)]
  links: Links,
}

impl Record {
  fn read(raw: Box<RawValue>, fields: &Fields) -> Result<Self, Error> {
    let links = Links::read(fields)?;
    let drawing = Drawing::read(fields)?;
    Ok(Self {
      raw,
      drawing,
      links,
    })
  }

  fn revised(mut fields: Fields) -> Result<Self, Error> {
    let version = optional::<u64>(&fields, "version")?;
    let next = to_raw_value(&version.within_limits_add(1))?;
    let _ = fields.insert(String::from("version"), next);
    let raw = to_raw_value(&fields)?;
    Self::read(raw, &fields)
  }
}

enum Drawing {
  Editable(Path),
  Fixed(Path),
  Deleted,
  Unsupported,
}

enum Access {
  Locked,
  Editable,
}

impl From<bool> for Access {
  fn from(locked: bool) -> Self {
    match locked {
      true => Self::Locked,
      false => Self::Editable,
    }
  }
}

impl Drawing {
  fn read(fields: &Fields) -> Result<Self, Error> {
    let deleted = optional::<bool>(fields, "isDeleted")?;
    let angle = optional::<f64>(fields, "angle")?;

    match deleted.then_some(Self::Deleted) {
      Some(hidden) => return Ok(hidden),
      None => {}
    }

    let kind = required::<Kind>(fields, "type")?;
    let x = required::<f64>(fields, "x")?;
    let y = required::<f64>(fields, "y")?;
    let width = required::<f64>(fields, "width")?;
    let height = required::<f64>(fields, "height")?;
    let Ok(a) = rounded(Point { x, y });
    let Ok(b) = rounded(Point {
      x: x + width,
      y: y + height,
    });
    let Ok(mut path) = Path::new(kind, [a, b]);

    match kind {
      Kind::Freedraw | Kind::Line | Kind::Arrow => {
        let points = required::<Vec<[f64; 2]>>(fields, "points")?;
        path.points.clear();

        for [dx, dy] in points {
          let Ok(point) = rounded(Point {
            x: x + dx,
            y: y + dy,
          });
          path.points.push(point);
        }

        match (kind, path.points.len()) {
          (_, 0..=1) => return Ok(Self::Unsupported),
          (Kind::Arrow | Kind::Line, _) => {
            let start = optional::<Option<crate::Arrowhead>>(fields, "startArrowhead")?;
            let end = match (kind, fields.get("endArrowhead")) {
              (Kind::Arrow, None) => Some(crate::Arrowhead::Arrow),
              _ => optional::<Option<crate::Arrowhead>>(fields, "endArrowhead")?,
            };
            path.arrowheads = (kind == Kind::Arrow).then_some([start, end]);
            path.points.reverse();
            let Ok(first) = crate::stroke::decorate(&mut path.points, start);
            path.points.reverse();
            let Ok(last) = crate::stroke::decorate(&mut path.points, end);
            path.decorations = [first, last];
          }
          (
            Kind::Freedraw
            | Kind::Rectangle
            | Kind::Ellipse
            | Kind::Diamond
            | Kind::Frame
            | Kind::Image
            | Kind::Text,
            _,
          ) => {}
        }
      }
      Kind::Text => {
        let text = required::<String>(fields, "text")?;
        let size = required::<f64>(fields, "fontSize")?;
        let Ok(pixels) = whole_u32(size);
        path.font_size = pixels.clamp(1, 1024);
        path.text = Some(text);
      }
      Kind::Image => {
        let id = required::<String>(fields, "fileId")?;
        path.file_id = Some(id);
      }
      Kind::Rectangle | Kind::Ellipse | Kind::Diamond | Kind::Frame => {
        let fill = optional::<Option<String>>(fields, "backgroundColor")?;
        path.fill = fill.reject(|color| color == "transparent");
      }
    }

    match (kind, angle.abs() > f64::EPSILON) {
      (Kind::Text | Kind::Image, true) => return Ok(Self::Unsupported),
      (_, false) => {}
      (_, true) => {
        let (sin, cos) = angle.sin_cos();
        let center = Point {
          x: x + width * 0.5,
          y: y + height * 0.5,
        };
        let Ok(rotation) = console_core_geometry::AffineTransform::from_coefficients([
          cos,
          sin,
          -sin,
          cos,
          center.x * (1.0 - cos) + center.y * sin,
          center.y * (1.0 - cos) - center.x * sin,
        ]);

        for point in &mut path.points {
          let Ok(start) = point.map(f64::from);
          let Ok(end) = rotation.apply(start);
          let Ok(result) = rounded(end);
          *point = result;
        }
      }
    }

    let pattern = optional(fields, "strokeStyle")?;
    path.pattern = pattern;
    let color = optional::<Option<String>>(fields, "strokeColor")?;
    let stroke = optional::<Option<f64>>(fields, "strokeWidth")?;

    match color {
      Some(ink) => path.color = ink,
      None => {}
    }

    match stroke {
      Some(size) => {
        let Ok(pixels) = whole_u32(size);
        path.width = pixels.clamp(1, 32);
      }
      None => {}
    }

    let locked = optional::<bool>(fields, "locked")?;
    Ok(match Access::from(locked) {
      Access::Locked => Self::Fixed(path),
      Access::Editable => Self::Editable(path),
    })
  }
}

pub(crate) enum Change {
  Append(Vec<Record>, Vec<(u32, Record)>),
  Remove(u32, Vec<(u32, Record)>),
  Replace(Vec<(u32, Record)>),
}

impl Document {
  pub(crate) fn open(scene: &str) -> Result<Self, Error> {
    let Ok(length) = fitted::<_, u32>(scene.len());

    let mut fields = Self::open_fields(scene, length)?;
    let input = Self::open_from_str(&mut fields)?;
    let mut elements = Vec::new();
    let mut imported = BTreeSet::new();

    for raw in input {
      let data = object(raw.get())?;
      let (drawing, links) = Self::open_drawing(&mut imported, &data)?;
      imported.extend(links.groups.iter().cloned());
      elements.push(Record {
        raw,
        drawing,
        links,
      });
    }

    Ok(Self {
      fields,
      elements,
      imported,
      serial: 0,
    })
  }

  fn open_fields(scene: &str, length: u32) -> Result<BTreeMap<String, Box<RawValue>>, Error> {
    match length {
      0..=MAX_SCENE_BYTES => {}
      _ => return Err(serde::de::Error::custom("scene exceeds 16 MiB")),
    }

    let fields = object(scene)?;
    let Format::Excalidraw = required(&fields, "type")?;
    Ok(fields)
  }

  fn open_from_str(
    fields: &mut BTreeMap<String, Box<RawValue>>,
  ) -> Result<Vec<Box<RawValue>>, Error> {
    let list = fields
      .remove("elements")
      .ok_or_else(|| <Error as serde::de::Error>::missing_field("elements"))?;
    let input: Vec<Box<RawValue>> = serde_json::from_str(list.get())?;
    Ok(input)
  }

  fn open_drawing(
    imported: &mut BTreeSet<String>,
    data: &BTreeMap<String, Box<RawValue>>,
  ) -> Result<(Drawing, Links), Error> {
    let id = optional::<Option<String>>(data, "id")?;

    match id {
      Some(name) => {
        let _ = imported.insert(name);
      }
      None => {}
    }

    Ok(match (Drawing::read(data), Links::read(data)) {
      (Ok(drawing), Ok(links)) => (drawing, links),
      _ => (Drawing::Unsupported, Links::default()),
    })
  }

  pub(crate) fn pictures(&self) -> Result<BTreeMap<String, String>, Error> {
    let files = optional::<Option<Fields>>(&self.fields, "files")?;
    let mut pictures = BTreeMap::new();

    for (id, raw) in files.into_iter().flatten() {
      match object(raw.get()).and_then(|fields| required::<String>(&fields, "dataURL")) {
        Ok(url) => {
          let _ = pictures.insert(id, url);
        }
        Err(_unrecognized) => continue,
      }
    }

    Ok(pictures)
  }

  pub(crate) fn scene(&self) -> Result<String, Error> {
    #[derive(Serialize)]
    struct Scene<'a> {
      #[serde(flatten)]
      fields: &'a Fields,
      elements: &'a [Record],
    }

    let defaults;
    let fields = match self.fields.len() {
      0 => {
        let header = object(
          r#"{"type":"excalidraw","version":2,"source":"legion-go","appState":{},"files":{}}"#,
        )?;
        defaults = header;
        &defaults
      }
      _ => &self.fields,
    };
    serde_json::to_string(&Scene {
      fields,
      elements: &self.elements,
    })
  }

  pub(crate) fn paths<'editor>(
    &'editor self,
    pointer: &'editor Pointer,
  ) -> Result<impl Iterator<Item = &'editor Path>, Never> {
    let Ok(preview) = pointer.appended();
    Ok(
      self
        .elements
        .iter()
        .enumerate()
        .flat_map(move |(position, element)| {
          let Ok(slot) = fitted::<_, u32>(position);

          let path = match &element.drawing {
            Drawing::Editable(path) | Drawing::Fixed(path) => path,
            Drawing::Deleted | Drawing::Unsupported => return None,
          };
          let Ok(visible) = pointer.overlay(slot, path);
          visible
        })
        .chain(preview),
    )
  }

  pub(crate) fn omitted(&self) -> Result<u32, Never> {
    fitted(
      self
        .elements
        .iter()
        .reject(|item| !matches!(item.drawing, Drawing::Unsupported))
        .count(),
    )
  }

  pub(crate) fn hit(&self, at: Point<i32>) -> Result<Option<(u32, &Path)>, Never> {
    for (position, element) in self.elements.iter().enumerate().rev() {
      let path = match &element.drawing {
        Drawing::Editable(path) => path,
        Drawing::Fixed(_) | Drawing::Deleted | Drawing::Unsupported => continue,
      };
      let Ok(hit) = path.hits(at);

      match hit {
        Containment::Inside => {
          let Ok(slot) = fitted(position);
          return Ok(Some((slot, path)));
        }
        Containment::Outside => {}
      }
    }

    Ok(None)
  }

  pub(crate) fn prepare(&mut self, draft: Draft) -> Result<Change, Error> {
    let change = match draft {
      Draft::Label {
        index: Some(slot),
        path,
        ..
      } => self.label(slot, path)?,
      Draft::Label {
        index: None,
        at,
        path,
      } => self.append(Kind::Text, [at, at], path)?,
      Draft::Draw { kind, ends, path } => self.append(kind, ends, path)?,
      Draft::Move { selection, ends } => {
        let changes = self.related(selection.into_keys().collect(), Operation::Move(ends))?;
        Change::Replace(changes)
      }
      Draft::Resize {
        selection, resize, ..
      } => {
        let changes = self.related(selection.into_keys().collect(), Operation::Resize(resize))?;
        Change::Replace(changes)
      }
      Draft::Erase(slots) => {
        let changes = self.related(slots, Operation::Erase)?;
        Change::Replace(changes)
      }
    };
    Ok(change)
  }

  fn fresh(&mut self) -> Result<u32, Error> {
    let serial = (self.serial..u32::MAX)
      .map(|previous| previous.within_limits_add(1))
      .find(|candidate| !self.imported.contains(&format!("legion-{candidate}")))
      .ok_or_else(|| <Error as serde::ser::Error>::custom("element identifier exhausted"))?;
    self.serial = serial;
    Ok(serial)
  }

  fn append(&mut self, kind: Kind, ends: [Point<i32>; 2], path: Path) -> Result<Change, Error> {
    let serial = self.fresh()?;
    let raw = authored(serial, kind, ends, &path)?;
    let mut fields = object(raw.get())?;
    self.append_fields(kind, ends, &mut fields)
  }

  fn append_fields(
    &mut self,
    kind: Kind,
    ends: [Point<i32>; 2],
    fields: &mut BTreeMap<String, Box<RawValue>>,
  ) -> Result<Change, Error> {
    let edits = match kind {
      Kind::Arrow => self.attach(fields, ends)?,
      Kind::Line
      | Kind::Rectangle
      | Kind::Text
      | Kind::Image
      | Kind::Frame
      | Kind::Diamond
      | Kind::Ellipse
      | Kind::Freedraw => Vec::new(),
    };
    let encoded = to_raw_value(fields)?;
    let record = Record::read(encoded, fields)?;
    Ok(Change::Append(vec![record], edits))
  }

  fn label(&self, slot: u32, path: Path) -> Result<Change, Error> {
    let mut fields = self.label_fields(slot)?;
    let text = path
      .text
      .as_deref()
      .ok_or_else(|| <Error as serde::ser::Error>::custom("text missing"))?;
    let Ok((width, height)) = dimensions(&path);

    for (key, value) in [
      ("text", json!(text)),
      ("originalText", json!(text)),
      ("width", json!(width)),
      ("height", json!(height)),
    ] {
      let raw = to_raw_value(&value)?;
      let _ = fields.insert(key.to_owned(), raw);
    }

    let revised = Record::revised(fields)?;
    Ok(Change::Replace(vec![(slot, revised)]))
  }

  fn label_fields(&self, slot: u32) -> Result<BTreeMap<String, Box<RawValue>>, Error> {
    let Ok(position) = index(slot);
    let record = self
      .elements
      .get(position)
      .ok_or_else(|| <Error as serde::ser::Error>::custom("element missing"))?;
    object(record.raw.get())
  }

  pub(crate) fn apply(&mut self, change: Change) -> Result<Change, Never> {
    Ok(match change {
      Change::Append(records, edits) => {
        let Ok(reverse) = self.swap(edits);
        let Ok(count) = fitted(records.len());
        self.elements.extend(records);
        Change::Remove(count, reverse)
      }
      Change::Remove(count, edits) => {
        let Ok(amount) = index(count);
        let records = self
          .elements
          .split_off(self.elements.len().within_limits_subtract(amount));
        let Ok(reverse) = self.swap(edits);
        Change::Append(records, reverse)
      }
      Change::Replace(edits) => {
        let Ok(reverse) = self.swap(edits);
        Change::Replace(reverse)
      }
    })
  }

  fn swap(&mut self, mut edits: Vec<(u32, Record)>) -> Result<Vec<(u32, Record)>, Never> {
    for (slot, record) in &mut edits {
      let Ok(position) = index(*slot);

      match self.elements.get_mut(position) {
        Some(old) => std::mem::swap(old, record),
        None => {}
      }
    }

    Ok(edits)
  }
}

fn optional<T: serde::de::DeserializeOwned + Default>(
  fields: &Fields,
  key: &str,
) -> Result<T, Error> {
  match fields.get(key) {
    Some(raw) => serde_json::from_str(raw.get()),
    None => Ok(T::default()),
  }
}

fn dimensions(path: &Path) -> Result<(u32, u32), Never> {
  Ok(match path.points.as_slice() {
    [first, _, last, ..] => (first.x.abs_diff(last.x), first.y.abs_diff(last.y)),
    _ => (0, 0),
  })
}

fn authored(
  serial: u32,
  kind: Kind,
  [a, b]: [Point<i32>; 2],
  path: &Path,
) -> Result<Box<RawValue>, Error> {
  let mut low = a;
  let mut high = a;

  for point in &path.points {
    low.x = low.x.min(point.x);
    low.y = low.y.min(point.y);
    high.x = high.x.max(point.x);
    high.y = high.y.max(point.y);
  }

  let (origin, extra) = match kind {
    Kind::Rectangle | Kind::Ellipse | Kind::Diamond => (low, json!({})),
    Kind::Image => return Err(serde::ser::Error::custom("an image needs a file")),
    Kind::Frame => (low, json!({"name":null})),
    Kind::Text => (
      low,
      json!({"text":path.text,"originalText":path.text,"fontSize":path.font_size,"fontFamily":1,"textAlign":"left","verticalAlign":"top","lineHeight":1.25,"containerId":null,"autoResize":true}),
    ),
    Kind::Freedraw => {
      let points: Vec<_> = path
        .points
        .iter()
        .map(|p| {
          [
            p.x.within_limits_subtract(a.x),
            p.y.within_limits_subtract(a.y),
          ]
        })
        .collect();
      (
        a,
        json!({"points":points,"pressures":[],"simulatePressure":true,"lastCommittedPoint":null}),
      )
    }
    Kind::Line | Kind::Arrow => {
      low = Point {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
      };
      high = Point {
        x: a.x.max(b.x),
        y: a.y.max(b.y),
      };
      let head = match kind {
        Kind::Arrow => Some("arrow"),
        Kind::Line
        | Kind::Freedraw
        | Kind::Rectangle
        | Kind::Ellipse
        | Kind::Text
        | Kind::Frame
        | Kind::Image
        | Kind::Diamond => None,
      };
      (
        a,
        json!({"points":[[0,0],[b.x.within_limits_subtract(a.x),b.y.within_limits_subtract(a.y)]],"startBinding":null,"endBinding":null,"startArrowhead":null,"endArrowhead":head,"elbowed":false,"lastCommittedPoint":null}),
      )
    }
  };
  let fill = match path.fill.as_deref() {
    Some(color) => color,
    None => "transparent",
  };
  let common = json!({"type":kind,"id":format!("legion-{serial}"),"x":origin.x,"y":origin.y,
    "width":high.x.abs_diff(low.x),"height":high.y.abs_diff(low.y),"angle":0,
    "strokeColor":path.color,"backgroundColor":fill,"fillStyle":"solid","strokeWidth":path.width,"strokeStyle":path.pattern,
    "roundness":null,"roughness":0,"opacity":100,"seed":serial,"version":1,"versionNonce":0,"index":null,
    "isDeleted":false,"groupIds":[],"frameId":null,"boundElements":null,"updated":1,"link":null,"locked":false});
  #[derive(Serialize)]

  struct Authored {
    #[serde(flatten)]
    common: serde_json::Value,
    #[serde(flatten)]
    extra: serde_json::Value,
  }

  to_raw_value(&Authored { common, extra })
}
