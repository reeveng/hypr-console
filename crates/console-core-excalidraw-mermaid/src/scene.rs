use crate::Error;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_bytes::base64;
use console_core_geometry::Point;
use console_core_number_conversion::fitted;
use serde_json::{Value, json};

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
  Rectangle,
  Diamond,
  Ellipse,
  Line,
  Arrow,
  Image,
  Text,
}

pub(super) struct Caption<'a> {
  pub owner: &'a str,
  pub text: &'a str,
}

#[derive(Default)]
pub(super) struct Scene {
  elements: Vec<Value>,
}

impl Scene {
  pub(super) fn add(
    &mut self,
    kind: Kind,
    id: &str,
    [x, y, width, height]: [f64; 4],
    extra: Value,
  ) -> Result<(), Error> {
    let Ok(number) = fitted::<_, u32>(self.elements.len());

    match number {
      0..=9999 => {}
      _ => return Err(Error::TooLong),
    }

    let mut item = json!({"id":id,"type":kind,"x":x,"y":y,"width":width,"height":height,
 "version":1,"versionNonce":number,"updated":0,"seed":number,"angle":0,"locked":false,
 "index":format!("d{number:04}"),"groupIds":[],"frameId":null,"link":null,
 "isDeleted":false,"opacity":100,"roughness":0,"strokeColor":"#1e1e1e",
 "backgroundColor":"transparent","strokeWidth":2,"fillStyle":"solid",
 "strokeStyle":"solid","roundness":null,"boundElements":null});
    let fields = item.as_object_mut().ok_or(Error::Incomplete)?;

    let properties = extra.as_object().ok_or(Error::Incomplete)?;
    fields.extend(properties.clone());
    self.elements.push(item);
    Ok(())
  }

  pub(super) fn label(
    &mut self,
    Caption { owner, text }: Caption<'_>,
    Point { x, y }: Point<f64>,
    size: u32,
  ) -> Result<(), Error> {
    let mut longest = 0;
    let mut rows = 0_u32;

    for line in text.lines() {
      let Ok(chars) = fitted::<_, u32>(line.chars().count());
      longest = longest.max(chars);
      rows = rows.within_limits_add(1);
    }

    let w = (f64::from(longest) * 0.6 * f64::from(size)).max(1.0);
    let h = f64::from(rows.max(1)) * f64::from(size) * 1.25;
    self.add(
      Kind::Text,
      &format!("label-{owner}"),
      [x - w * 0.5, y - h * 0.5, w, h],
      json!({
      "text":text,"originalText":text,"fontFamily":2,"fontSize":size,"lineHeight":1.25,
      "textAlign":"center","verticalAlign":"middle","containerId":owner,"autoResize":true
      }),
    )
  }

  pub(super) fn finish(self, source: &str, files: Value) -> Result<Value, Error> {
    match self.elements.as_slice() {
      [] => Err(Error::Absent),
      [_, ..] => Ok(
        json!({"type":"excalidraw","version":2,"source":"legion-go","mermaid":source,
 "elements":self.elements,"appState":{"viewBackgroundColor":"#ffffff"},"files":files}),
      ),
    }
  }
}

fn view_box(svg: &str) -> Result<&str, Error> {
  let (_, rest) = svg.split_once("viewBox=\"").ok_or(Error::Absent)?;
  let (numbers, _) = rest.split_once('"').ok_or(Error::Absent)?;

  Ok(numbers)
}

fn parse_length(text: &str) -> Result<f64, Error> {
  text
    .parse::<console_core_finite_numbers::FiniteF64>()
    .map(f64::from)
    .map_err(|_invalid| Error::Incomplete)
}

#[test]
fn view_box_dimensions_reject_nonfinite_lengths() {
  for view in ["0 0 NaN 16", "0 0 42 inf", "0 0 1e999 10"] {
    let svg = format!(r#"<svg viewBox="{view}"/>"#);
    assert!(matches!(dimensions(&svg), Err(Error::Incomplete)));
  }
}

fn dimensions(svg: &str) -> Result<[f64; 2], Error> {
  let numbers = view_box(svg)?;
  let mut values = numbers.split_whitespace().skip(2);
  let width = values.next().ok_or(Error::Absent)?;
  let height = values.next().ok_or(Error::Absent)?;
  let w = parse_length(width)?;
  let h = parse_length(height)?;
  let scale = 1.0_f64.min(1600.0 / w.max(h));
  Ok([(w * scale).max(1.0), (h * scale).max(1.0)])
}

pub(super) fn picture(source: &str, rendered: &merman::SvgOutput) -> Result<Value, Error> {
  let svg = rendered.svg();
  let Ok(length) = fitted::<_, u32>(svg.len());

  match length {
    0..=10_000_000 => {}
    _ => return Err(Error::TooLong),
  }

  let [width, height] = dimensions(svg)?;
  let Ok(encoded) = base64::display(svg.as_bytes());
  let url = format!("data:image/svg+xml;base64,{encoded}");
  let mut scene = Scene::default();
  let file = "mermaid-image";
  scene.add(
    Kind::Image,
    "diagram",
    [0.0, 0.0, width, height],
    json!({
 "status":"saved","fileId":file,"scale":[1,1],"crop":null,"strokeColor":"transparent",
 "customData":{"mermaid":source}}),
  )?;
  scene.finish(
    source,
    json!({(file):{"id":file,"dataURL":url,"mimeType":"image/svg+xml","created":0}}),
  )
}
