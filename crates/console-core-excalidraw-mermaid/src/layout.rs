use crate::{
  Error,
  scene::{Caption, Kind, Scene},
};
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_state_machine::Never;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod snapshot {
  use super::*;

  #[derive(Deserialize)]
  #[serde(transparent)]
  pub(super) struct Pixels(pub(super) f64);

  #[derive(Deserialize)]
  pub(super) struct Graph {
    pub(super) nodes: Vec<Node>,
    pub(super) edges: Vec<Edge>,
    pub(super) clusters: Vec<Value>,
  }

  #[derive(Deserialize)]
  pub(super) struct Node {
    pub(super) id: String,
    #[serde(flatten)]
    pub(super) center: Point<f64>,
    pub(super) width: Pixels,
    pub(super) height: Pixels,
  }

  #[derive(Deserialize)]
  pub(super) struct Edge {
    pub(super) id: String,
    pub(super) from: String,
    pub(super) to: String,
    pub(super) points: Vec<Point<f64>>,
    pub(super) label: Option<Point<f64>>,
  }

  #[derive(Deserialize)]
  pub(super) struct Flow {
    pub(super) nodes: Vec<Shape>,
    pub(super) edges: Vec<Link>,
  }

  #[derive(Deserialize)]
  pub(super) struct Shape {
    pub(super) id: String,
    pub(super) label: Option<String>,
    pub(super) shape: Option<String>,
    pub(super) img: Option<String>,
    pub(super) icon: Option<String>,
    #[serde(default)]
    pub(super) styles: Vec<String>,
  }

  #[derive(Deserialize)]
  pub(super) struct Link {
    pub(super) id: String,
    pub(super) label: Option<String>,
    pub(super) stroke: Option<String>,
    #[serde(rename = "type")]
    pub(super) marker: String,
  }

  #[derive(Deserialize)]
  pub(super) struct Sequence {
    pub(super) actors: BTreeMap<String, Actor>,
    pub(super) messages: Vec<Message>,
    pub(super) notes: Vec<Value>,
    pub(super) boxes: Vec<Value>,
  }

  #[derive(Deserialize)]
  pub(super) struct Actor {
    pub(super) description: String,
    #[serde(rename = "type")]
    pub(super) kind: String,
  }

  #[derive(Deserialize)]
  pub(super) struct Message {
    pub(super) id: String,
    pub(super) message: String,
    #[serde(rename = "type")]
    pub(super) kind: u32,
  }
}

use snapshot::{Actor, Edge, Flow, Graph, Link, Message, Node, Sequence, Shape};

fn scene_parts(data: &Value) -> Result<(&Value, &Value), Error> {
  let semantic = match data.get("semantic") {
    Some(semantic) => semantic,
    None => return Err(Error::Incomplete),
  };
  let layout = match data.get("layout") {
    Some(layout) => layout,
    None => return Err(Error::Incomplete),
  };

  Ok((semantic, layout))
}

enum Layout {
  Editable,
  Unsupported,
}

fn kept(outcome: Result<(), Error>) -> Result<Layout, Error> {
  match outcome {
    Ok(()) => Ok(Layout::Editable),
    Err(Error::Incomplete | Error::Invalid(_)) => Ok(Layout::Unsupported),
    Err(fault) => Err(fault),
  }
}

fn build_scene(scene: &mut Scene, semantic: &Value, layout: &Value) -> Result<Layout, Error> {
  let outcome = match (layout.get("FlowchartV2"), layout.get("SequenceDiagram")) {
    (Some(graph), _) => flowchart(scene, semantic, graph),
    (None, Some(graph)) => sequence(scene, semantic, graph),
    (None, None) => return Ok(Layout::Unsupported),
  };

  kept(outcome)
}

pub(super) fn editable(data: &Value, source: &str) -> Result<Option<Value>, Error> {
  let (semantic, layout) = scene_parts(data)?;
  let mut scene = Scene::default();
  let built = build_scene(&mut scene, semantic, layout)?;

  match built {
    Layout::Editable => {
      let result = scene.finish(source, json!({}))?;

      Ok(Some(result))
    }
    Layout::Unsupported => Ok(None),
  }
}

fn caption(id: &str) -> Result<Value, Error> {
  Ok(json!({"type":"text","id":format!("label-{id}")}))
}

fn refuse_clusters(clusters: &[Value]) -> Result<(), Error> {
  match clusters {
    [] => Ok(()),
    [_, ..] => Err(Error::Incomplete),
  }
}

fn edge_refs(edges: &[Edge]) -> Result<BTreeMap<&str, Vec<Value>>, Never> {
  let mut refs = BTreeMap::<&str, Vec<Value>>::new();

  for edge in edges {
    for id in [&edge.from, &edge.to] {
      refs
        .entry(id.as_str())
        .or_default()
        .push(json!({"type":"arrow","id":format!("edge-{}",edge.id)}));
    }
  }

  Ok(refs)
}

fn place_nodes(
  scene: &mut Scene,
  nodes: Vec<Node>,
  shapes: &mut BTreeMap<String, Shape>,
  refs: &mut BTreeMap<&str, Vec<Value>>,
) -> Result<(), Error> {
  for node in nodes {
    let item = shapes.remove(&node.id).ok_or(Error::Incomplete)?;
    let arrows = refs.remove(node.id.as_str());
    place_shape(scene, node, item, arrows)?;
  }

  Ok(())
}

fn other_marker(marker: &str) -> Result<(Option<&'static str>, Option<&'static str>), Error> {
  match marker {
    "arrow_cross" => Ok((None, Some("bar"))),
    _ => Err(Error::Incomplete),
  }
}

fn arrowheads(marker: &str) -> Result<(Option<&'static str>, Option<&'static str>), Error> {
  match marker {
    "arrow_point" => Ok((None, Some("arrow"))),
    "arrow_open" => Ok((None, None)),
    "double_arrow_point" => Ok((Some("arrow"), Some("arrow"))),
    "arrow_circle" => Ok((None, Some("circle"))),
    "arrow_cross" | _ => other_marker(marker),
  }
}

fn stroke_of(stroke: Option<&str>) -> Result<(&'static str, i32), Error> {
  match stroke {
    Some("dotted") => Ok(("dotted", 2)),
    Some("thick") => Ok(("solid", 4)),
    Some("normal") | None => Ok(("solid", 2)),
    Some(_) => Err(Error::Incomplete),
  }
}

fn draw_link(scene: &mut Scene, edge: &Edge, link: Link) -> Result<(), Error> {
  let (start, end) = arrowheads(&link.marker)?;
  let (style, width) = stroke_of(link.stroke.as_deref())?;
  let binding = |id: &str| json!({"elementId":format!("node-{id}"),"gap":1,"focus":0});

  edge.draw(
    scene,
    link.label.as_deref(),
    json!({
    "strokeStyle":style,"strokeWidth":width,"startArrowhead":start,"endArrowhead":end,
    "startBinding":binding(&edge.from),"endBinding":binding(&edge.to)
    }),
  )
}

fn draw_edges(
  scene: &mut Scene,
  edges: &[Edge],
  links: &mut BTreeMap<String, Link>,
) -> Result<(), Error> {
  for edge in edges {
    let link = links.remove(&edge.id).ok_or(Error::Incomplete)?;
    draw_link(scene, edge, link)?;
  }

  Ok(())
}

fn flowchart(scene: &mut Scene, data: &Value, layout: &Value) -> Result<(), Error> {
  let model = Flow::deserialize(data).map_err(Error::Invalid)?;
  let graph = Graph::deserialize(layout).map_err(Error::Invalid)?;
  refuse_clusters(&graph.clusters)?;
  let Ok(mut refs) = edge_refs(&graph.edges);
  let mut shapes: BTreeMap<_, _> = model
    .nodes
    .into_iter()
    .map(|shape| (shape.id.clone(), shape))
    .collect();
  place_nodes(scene, graph.nodes, &mut shapes, &mut refs)?;
  let mut links: BTreeMap<_, _> = model
    .edges
    .into_iter()
    .map(|link| (link.id.clone(), link))
    .collect();
  draw_edges(scene, &graph.edges, &mut links)?;

  flowchart_with_links(&refs, &shapes, &links)
}

fn flowchart_with_links(
  refs: &BTreeMap<&str, Vec<Value>>,
  shapes: &BTreeMap<String, Shape>,
  links: &BTreeMap<String, Link>,
) -> Result<(), Error> {
  match (shapes.len(), links.len(), refs.len()) {
    (0, 0, 0) => Ok(()),
    _ => Err(Error::Incomplete),
  }
}

fn plain_shape(item: &Shape) -> Result<(), Error> {
  match (&item.img, &item.icon, item.styles.as_slice()) {
    (None, None, []) => Ok(()),
    _ => Err(Error::Incomplete),
  }
}

fn shape_name(label: Option<String>, fallback: &str) -> Result<String, Never> {
  Ok(match label {
    Some(label_2) => label_2,
    None => fallback.to_owned(),
  })
}

fn shape_kind(shape: Option<&str>) -> Result<Kind, Error> {
  match shape {
    Some("diamond" | "diam" | "question") => Ok(Kind::Diamond),
    Some("circle" | "doublecircle" | "ellipse" | "stadium") => Ok(Kind::Ellipse),
    Some("square" | "rect" | "round" | "rounded") | None => Ok(Kind::Rectangle),
    Some(_) => Err(Error::Incomplete),
  }
}

fn shape_bounds(arrows: Option<Vec<Value>>) -> Result<Vec<Value>, Never> {
  Ok(match arrows {
    Some(references) => references,
    None => Vec::new(),
  })
}

fn shape_roundness(shape: Option<&str>) -> Result<Option<Value>, Never> {
  Ok(match shape {
    Some("round" | "rounded") => Some(json!({"type":3})),
    Some(_) | None => None,
  })
}

fn place_shape(
  scene: &mut Scene,
  node: Node,
  item: Shape,
  arrows: Option<Vec<Value>>,
) -> Result<(), Error> {
  plain_shape(&item)?;
  let Ok(name) = shape_name(item.label, &node.id);
  let text = name
    .replace("<br/>", "\n")
    .replace("<br>", "\n")
    .replace("<br />", "\n");
  let kind = shape_kind(item.shape.as_deref())?;
  let id = format!("node-{}", node.id);
  let Ok(mut bound) = shape_bounds(arrows);
  let label = caption(&id)?;
  bound.push(label);
  let Ok(roundness) = shape_roundness(item.shape.as_deref());
  scene.add(
    kind,
    &id,
    [
      node.center.x - node.width.0 * 0.5,
      node.center.y - node.height.0 * 0.5,
      node.width.0,
      node.height.0,
    ],
    json!({"boundElements":bound,"roundness":roundness}),
  )?;
  scene.label(
    Caption {
      owner: &id,
      text: &text,
    },
    node.center,
    16,
  )?;

  Ok(())
}

fn arrow_bounds(
  points: &[Point<f64>],
) -> Result<(Point<f64>, Point<f64>, Point<f64>, Vec<[f64; 2]>), Error> {
  let first = match points.first() {
    Some(point) => *point,
    None => return Err(Error::Incomplete),
  };
  let mut low = first;
  let mut high = first;
  let mut shifted = Vec::new();

  for point in points {
    low = Point {
      x: low.x.min(point.x),
      y: low.y.min(point.y),
    };
    high = Point {
      x: high.x.max(point.x),
      y: high.y.max(point.y),
    };
    shifted.push([point.x - first.x, point.y - first.y]);
  }

  Ok((first, low, high, shifted))
}

fn store_points(
  properties: &mut Value,
  id: &str,
  points: &[[f64; 2]],
  label: Option<&str>,
) -> Result<(), Error> {
  let fields = properties.as_object_mut().ok_or(Error::Incomplete)?;
  let _ = fields.insert("points".to_owned(), json!(points));
  let _ = fields.insert("elbowed".to_owned(), json!(false));
  let _ = fields.insert("lastCommittedPoint".to_owned(), Value::Null);

  for _text in label.iter() {
    let reference = caption(id)?;
    let _ = fields.insert("boundElements".to_owned(), json!([reference]));
  }

  Ok(())
}

impl Edge {
  fn caption_edge(&self, scene: &mut Scene, id: &str, label: Option<&str>) -> Result<(), Error> {
    match label {
      Some(text) => {
        let center = self.label.as_ref().ok_or(Error::Incomplete)?;
        scene.label(Caption { owner: id, text }, *center, 16)?;

        Ok(())
      }
      None => Ok(()),
    }
  }

  fn draw(
    &self,
    scene: &mut Scene,
    description: Option<&str>,
    mut properties: Value,
  ) -> Result<(), Error> {
    let (first, low, high, points) = arrow_bounds(&self.points)?;
    let id = format!("edge-{}", self.id);
    let label = description.reject(|text| text.is_empty());
    store_points(&mut properties, &id, &points, label)?;
    scene.add(
      Kind::Arrow,
      &id,
      [first.x, first.y, high.x - low.x, high.y - low.y],
      properties,
    )?;

    self.caption_edge(scene, &id, label)
  }
}

fn plain_sequence(model: &Sequence, graph: &Graph) -> Result<(), Error> {
  match (model.notes.len(), model.boxes.len(), graph.clusters.len()) {
    (0, 0, 0) => Ok(()),
    _ => Err(Error::Incomplete),
  }
}

fn actor_name(id: &str) -> Result<&str, Error> {
  match id.strip_prefix("actor-top-") {
    Some(name) => Ok(name),
    None => match id.strip_prefix("actor-bottom-") {
      Some(name) => Ok(name),
      None => Err(Error::Incomplete),
    },
  }
}

fn participant(kind: &str) -> Result<(), Error> {
  match kind {
    "participant" => Ok(()),
    _ => Err(Error::Incomplete),
  }
}

fn add_actor(scene: &mut Scene, node: &Node, actor: &Actor, caption: Value) -> Result<(), Error> {
  let y = node.center.y - node.height.0 * 0.5;
  scene.add(
    Kind::Rectangle,
    &node.id,
    [
      node.center.x - node.width.0 * 0.5,
      y,
      node.width.0,
      node.height.0,
    ],
    json!({"boundElements":[caption]}),
  )?;
  scene.label(
    Caption {
      owner: &node.id,
      text: &actor.description,
    },
    node.center,
    16,
  )?;

  Ok(())
}

fn place_actor(
  scene: &mut Scene,
  actors: &BTreeMap<String, Actor>,
  node: Node,
) -> Result<(), Error> {
  let name = actor_name(&node.id)?;
  let actor = actors.get(name).ok_or(Error::Incomplete)?;
  participant(actor.kind.as_str())?;
  let caption = caption(&node.id)?;

  add_actor(scene, &node, actor, caption)
}

fn place_actors(
  scene: &mut Scene,
  actors: &BTreeMap<String, Actor>,
  nodes: Vec<Node>,
) -> Result<(), Error> {
  for node in nodes {
    place_actor(scene, actors, node)?;
  }

  Ok(())
}

fn lifeline(scene: &mut Scene, name: &str, edge: &Edge) -> Result<(), Error> {
  let (first, last) = match edge.points.as_slice() {
    [a, b] => (a, b),
    _ => return Err(Error::Incomplete),
  };
  let length = last.y - first.y;
  scene.add(
    Kind::Line,
    &format!("lifeline-{name}"),
    [first.x, first.y, 0.0, length],
    json!({"points":[[0,0],[0,length]],"strokeWidth":1,"lastCommittedPoint":null,
    "startArrowhead":null,"endArrowhead":null,"startBinding":null,"endBinding":null}),
  )?;

  Ok(())
}

fn message_style(kind: u32) -> Result<(&'static str, Option<&'static str>), Error> {
  match kind {
    0 => Ok(("solid", Some("triangle"))),
    1 => Ok(("dashed", Some("triangle"))),
    5 => Ok(("solid", None)),
    6 => Ok(("dashed", None)),
    _ => Err(Error::Incomplete),
  }
}

fn message_edge(
  scene: &mut Scene,
  messages: &mut BTreeMap<String, Message>,
  edge: &Edge,
) -> Result<(), Error> {
  let message = messages.remove(&edge.id).ok_or(Error::Incomplete)?;
  let (style, head) = message_style(message.kind)?;

  edge.draw(
    scene,
    Some(&message.message),
    json!({
    "strokeStyle":style,"endArrowhead":head,"startArrowhead":null,"startBinding":null,"endBinding":null
    }),
  )
}

fn place_message(
  scene: &mut Scene,
  messages: &mut BTreeMap<String, Message>,
  edge: Edge,
) -> Result<(), Error> {
  let lifeline_name = edge.id.strip_prefix("lifeline-").map(str::to_owned);

  match lifeline_name {
    Some(name) => lifeline(scene, &name, &edge),
    None => message_edge(scene, messages, &edge),
  }
}

fn place_messages(
  scene: &mut Scene,
  messages: Vec<Message>,
  edges: Vec<Edge>,
) -> Result<(), Error> {
  let mut messages_2: BTreeMap<_, _> = messages
    .into_iter()
    .map(|item| (format!("msg-{}", item.id), item))
    .collect();

  for edge in edges {
    place_message(scene, &mut messages_2, edge)?;
  }

  match messages_2.len() {
    0 => Ok(()),
    _ => Err(Error::Incomplete),
  }
}

fn sequence(scene: &mut Scene, data: &Value, layout: &Value) -> Result<(), Error> {
  let model = Sequence::deserialize(data).map_err(Error::Invalid)?;
  let graph = Graph::deserialize(layout).map_err(Error::Invalid)?;
  plain_sequence(&model, &graph)?;
  place_actors(scene, &model.actors, graph.nodes)?;

  place_messages(scene, model.messages, graph.edges)
}
