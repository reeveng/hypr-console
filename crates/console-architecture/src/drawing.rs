//! The map, written as Graphviz and as a page a browser opens.
//!
//! One node per unit, per crate that does something the map draws, per program
//! run, per pool event group, and one each for the compositor and a unix
//! socket; one edge per thing done. What a crate links is not drawn: every
//! crate links most of the core, and the edges would be the whole picture. The
//! live check reads links, because a process is everything it linked.
//!
//! Sorted everywhere, so the file changes when the desktop does and at no
//! other time.
//!
//! The picture `dot` lays out is the whole desktop at once, and at a couple of
//! hundred nodes it is a picture nobody can follow one line of. The page is
//! the same nodes and edges handed to Cytoscape, where a node tapped is its
//! neighbours lit and everything else faded -- which is the question somebody
//! opening a map of this desktop actually has. It was a bare JSON file first,
//! and a file of elements is something nothing on a machine opens; it was also
//! read back out of the Graphviz attribute strings, so a label with a comma in
//! it split, and a unit ordered against one outside the tree was an edge to a
//! node nobody declared, which `dot` draws on its own and Cytoscape refuses
//! the whole map over. So a node is what it is rather than a string of
//! attributes, both drawings are read off the one [`Drawing`], and every end
//! of every edge is declared.
//!
//! The page holds no colour. It imports the palette the browser's own
//! stylesheets import and asks it for the names, so `theme/palette.toml` is
//! still the one place a colour is decided.

use console_core_computer_concepts::Equality;
use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};

use console_core_never::Never;
use console_core_words::Words;
use serde::Serialize;

use crate::Architecture;
use crate::facts::{self, ANY_EVENT_GROUP, Fact, Kind};
use crate::units::{Started, Unit};

const HEAD: &str = "\
digraph desktop {
  graph [rankdir=LR, fontname=\"sans-serif\", label=\"How the running desktop is connected. Written by `just map`; edit nothing here.\"];
  node [fontname=\"sans-serif\", fontsize=10];
  edge [fontname=\"sans-serif\", fontsize=9];
";

const COMPOSITOR: &str = "compositor";

const COMPOSITOR_EVENTS: &str = "compositor events";

const UNIX_SOCKET: &str = "a unix socket";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
  from: String,
  to: String,
  label: String,
  style: Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Line {
  Solid,
  Dashed,
}

impl Line {
  fn written(self) -> Result<&'static str, Never> {
    Ok(match self {
      Line::Solid => "solid",
      Line::Dashed => "dashed",
    })
  }

  fn kind(self) -> Result<&'static str, Never> {
    Ok(match self {
      Line::Solid => "dependency",
      Line::Dashed => "ordering",
    })
  }
}

#[derive(Debug, Clone, Copy)]
struct Ends<'a> {
  from: &'a str,
  to: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Of {
  #[words(shape = "box", kind = "unit")]
  Unit,
  #[words(shape = "box", kind = "unit")]
  EnabledUnit,
  #[words(shape = "box3d", kind = "binary")]
  Binary,
  #[words(shape = "component", kind = "program")]
  Program,
  #[words(shape = "box", kind = "internal")]
  Internal,
  #[words(shape = "note", kind = "event-group")]
  EventGroup,
  #[words(shape = "cylinder", kind = "compositor")]
  Compositor,
  #[words(shape = "circle", kind = "socket")]
  Socket,
  #[words(shape = "ellipse", kind = "crate")]
  Crate,
}

impl Of {
  fn style(self) -> Result<Option<&'static str>, Never> {
    Ok(match self {
      Of::EnabledUnit => Some("bold"),
      Of::Unit => Some("solid"),
      Of::Internal => Some("rounded"),
      Of::Binary | Of::Program | Of::EventGroup | Of::Compositor | Of::Socket | Of::Crate => None,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Look {
  label: String,
  of: Of,
}

#[derive(Debug, Clone)]
struct Node {
  id: String,
  look: Look,
}

#[derive(Debug, Default)]
struct Drawing {
  nodes: BTreeMap<String, Look>,
  edges: BTreeSet<Edge>,
}

#[derive(Serialize)]
struct Element<T> {
  data: T,
}

#[derive(Serialize)]
struct NodeData<'a> {
  id: &'a str,
  label: &'a str,
  #[serde(rename = "type")]
  kind: &'static str,
}

#[derive(Serialize)]
struct EdgeData<'a> {
  id: String,
  source: &'a str,
  target: &'a str,
  label: &'a str,
  #[serde(rename = "type")]
  kind: &'static str,
}

#[derive(Serialize)]
struct Elements<'a> {
  nodes: Vec<Element<NodeData<'a>>>,
  edges: Vec<Element<EdgeData<'a>>>,
}

impl Drawing {
  fn node(&mut self, node: Node) -> Result<(), Never> {
    let _ = self.nodes.insert(node.id, node.look);

    Ok(())
  }

  fn named_only(&mut self, node: Node) -> Result<(), Never> {
    let _ = self.nodes.entry(node.id).or_insert(node.look);

    Ok(())
  }

  fn edge(&mut self, ends: Ends<'_>, label: &str) -> Result<(), Never> {
    self.line(ends, label, Line::Solid)
  }

  fn add_ordering(&mut self, ends: Ends<'_>, label: &str) -> Result<(), Never> {
    self.line(ends, label, Line::Dashed)
  }

  fn line(&mut self, ends: Ends<'_>, label: &str, style: Line) -> Result<(), Never> {
    let _ = self.edges.insert(Edge {
      from: String::from(ends.from),
      to: String::from(ends.to),
      label: String::from(label),
      style,
    });

    Ok(())
  }

  fn to_dot(&self) -> Result<String, Never> {
    let mut out = String::from(HEAD);

    for (id, look) in &self.nodes {
      let Ok(shape) = look.of.shape();
      let Ok(node_style) = look.of.style();
      let styled = match node_style {
        Some(style) => format!(", style={style}"),
        None => String::new(),
      };

      out.push_str(&format!(
        "  {id:?} [label={:?}, shape={shape}{styled}];\n",
        look.label
      ));
    }

    for edge in &self.edges {
      let Ok(style) = edge.style.written();

      out.push_str(&format!(
        "  {:?} -> {:?} [label={:?}, style={style}];\n",
        edge.from, edge.to, edge.label
      ));
    }

    out.push_str("}\n");

    Ok(out)
  }

  fn to_elements(&self) -> Result<String, serde_json::Error> {
    let nodes = self
      .nodes
      .iter()
      .map(|(id, look)| {
        let Ok(kind) = look.of.kind();

        Element {
          data: NodeData {
            id,
            label: &look.label,
            kind,
          },
        }
      })
      .collect();
    let edges = (0_u32..)
      .zip(&self.edges)
      .map(|(numbered, edge)| {
        let Ok(kind) = edge.style.kind();

        Element {
          data: EdgeData {
            id: format!("e{numbered}"),
            source: &edge.from,
            target: &edge.to,
            label: &edge.label,
            kind,
          },
        }
      })
      .collect();

    serde_json::to_string_pretty(&Elements { nodes, edges })
  }
}

fn unit_id(name: &str) -> Result<String, Never> {
  Ok(format!("unit:{name}"))
}

fn crate_id(package: &str) -> Result<String, Never> {
  Ok(format!("crate:{package}"))
}

fn packages_of_binaries(facts: &[Fact]) -> Result<BTreeMap<String, String>, Never> {
  Ok(
    facts
      .iter()
      .reject(|fact| fact.kind != Kind::Builds)
      .reject(|fact| fact.target == facts::LIBRARY)
      .map(|fact| (fact.target.clone(), fact.package.clone()))
      .collect(),
  )
}

fn unit(drawing: &mut Drawing, unit: &Unit, architecture: &Architecture) -> Result<(), Never> {
  let Ok(id) = unit_id(&unit.name);
  let Ok(binaries) = packages_of_binaries(&architecture.facts);
  let of = architecture
    .enabled
    .iter()
    .find(|name| **name == unit.name)
    .map_or(Of::Unit, |_| Of::EnabledUnit);
  let Ok(()) = drawing.node(Node {
    id: id.clone(),
    look: Look {
      label: unit.name.clone(),
      of,
    },
  });
  let Ok(started) = unit.exec_start();
  let Ok(()) = draw_started(drawing, &id, started, &binaries);
  let Ok(ordered) = unit.orderings();
  let Ok(()) = draw_orderings(drawing, &id, ordered);
  let Ok(triggers) = unit.triggers();

  draw_triggers(drawing, &id, triggers)
}

fn draw_started(
  drawing: &mut Drawing,
  id: &str,
  started: Option<Started>,
  binaries: &BTreeMap<String, String>,
) -> Result<(), Never> {
  match started {
    Some(Started::InternalProgram(binary)) => {
      draw_internal(drawing, NodeId(id), &binary, binaries)
    }
    Some(Started::ExternalProgram(program)) => draw_external(drawing, NodeId(id), &program),
    None => Ok(()),
  }
}

struct NodeId<'a>(&'a str);

struct OrderingLabel<'a>(&'a str);

fn draw_internal(
  drawing: &mut Drawing,
  NodeId(id): NodeId<'_>,
  binary: &str,
  binaries: &BTreeMap<String, String>,
) -> Result<(), Never> {
  match binaries.get(binary) {
    Some(package) => {
      let Ok(to) = crate_id(package);
      let Ok(()) = drawing.edge(Ends { from: id, to: &to }, binary);
    }
    None => {
      let to = format!("binary:{binary}");
      let Ok(()) = drawing.node(Node {
        id: to.clone(),
        look: Look {
          label: String::from(binary),
          of: Of::Binary,
        },
      });
      let Ok(()) = drawing.edge(Ends { from: id, to: &to }, "starts");
    }
  }

  Ok(())
}

fn draw_external(
  drawing: &mut Drawing,
  NodeId(id): NodeId<'_>,
  program: &str,
) -> Result<(), Never> {
  let to = format!("binary:{program}");
  let Ok(()) = drawing.node(Node {
    id: to.clone(),
    look: Look {
      label: String::from(program),
      of: Of::Program,
    },
  });
  let Ok(()) = drawing.edge(Ends { from: id, to: &to }, "starts");

  Ok(())
}

fn draw_orderings(
  drawing: &mut Drawing,
  id: &str,
  ordered: Vec<(String, &'static str)>,
) -> Result<(), Never> {
  for (other, said) in ordered {
    let Ok(()) = draw_ordering(drawing, NodeId(id), &other, OrderingLabel(&said));
  }

  Ok(())
}

fn draw_ordering(
  drawing: &mut Drawing,
  NodeId(id): NodeId<'_>,
  other: &str,
  OrderingLabel(said): OrderingLabel<'_>,
) -> Result<(), Never> {
  let Ok(to) = unit_id(other);
  let Ok(()) = drawing.named_only(Node {
    id: to.clone(),
    look: Look {
      label: String::from(other),
      of: Of::Unit,
    },
  });

  drawing.add_ordering(Ends { from: id, to: &to }, said)
}

fn draw_triggers(drawing: &mut Drawing, id: &str, triggers: Option<String>) -> Result<(), Never> {
  match triggers {
    Some(service) => {
      let Ok(to) = unit_id(&service);
      let Ok(()) = drawing.named_only(Node {
        id: to.clone(),
        look: Look {
          label: service.clone(),
          of: Of::Unit,
        },
      });
      let Ok(()) = drawing.edge(Ends { from: id, to: &to }, "starts");
    }
    None => {}
  }

  Ok(())
}

fn event_group(drawing: &mut Drawing, named: &str) -> Result<String, Never> {
  let id = format!("event-group:{named}");
  let label = match Equality::from(named == ANY_EVENT_GROUP) {
    Equality::Equal => "any event group its caller names",
    Equality::Unequal => named,
  };
  let Ok(()) = drawing.node(Node {
    id: id.clone(),
    look: Look {
      label: String::from(label),
      of: Of::EventGroup,
    },
  });

  Ok(id)
}

fn elsewhere(drawing: &mut Drawing, id: &str, of: Of) -> Result<String, Never> {
  let Ok(()) = drawing.node(Node {
    id: String::from(id),
    look: Look {
      label: String::from(id),
      of,
    },
  });

  Ok(String::from(id))
}

fn fact(drawing: &mut Drawing, fact: &Fact) -> Result<(), Never> {
  let Ok(from) = crate_id(&fact.package);
  let what = fact.what.as_str();

  match fact.kind {
    Kind::Runs => run_fact(drawing, NodeId(&from), what),
    Kind::Starts => start_fact(drawing, NodeId(&from), what),
    Kind::Sources => source_fact(drawing, NodeId(&from), what),
    Kind::Asks => ask_fact(drawing, &from),
    Kind::Socket
    | Kind::Connects
    | Kind::Binds
    | Kind::Builds
    | Kind::Links
    | Kind::DirectLink
    | Kind::Names
    | Kind::Handles
    | Kind::Subscribes
    | Kind::Timer
    | Kind::HostAccess => rest_fact(drawing, fact, NodeId(&from), what),
  }
}

fn run_fact(drawing: &mut Drawing, NodeId(from): NodeId<'_>, what: &str) -> Result<(), Never> {
  let to = format!("program:{what}");
  let Ok(()) = drawing.node(Node {
    id: to.clone(),
    look: Look {
      label: what.to_lowercase(),
      of: Of::Program,
    },
  });

  drawing.edge(Ends { from, to: &to }, "runs")
}

fn start_fact(drawing: &mut Drawing, NodeId(from): NodeId<'_>, what: &str) -> Result<(), Never> {
  let to = format!("internal:{what}");
  let Ok(()) = drawing.node(Node {
    id: to.clone(),
    look: Look {
      label: String::from(what),
      of: Of::Internal,
    },
  });

  drawing.edge(Ends { from, to: &to }, "starts")
}

fn source_fact(drawing: &mut Drawing, NodeId(from): NodeId<'_>, what: &str) -> Result<(), Never> {
  let Ok(to) = event_group(drawing, what);

  drawing.edge(Ends { from, to: &to }, "sources")
}

fn ask_fact(drawing: &mut Drawing, from: &str) -> Result<(), Never> {
  let Ok(to) = elsewhere(drawing, COMPOSITOR, Of::Compositor);

  drawing.edge(Ends { from, to: &to }, "asks")
}

fn rest_fact(
  drawing: &mut Drawing,
  fact: &Fact,
  NodeId(from): NodeId<'_>,
  what: &str,
) -> Result<(), Never> {
  match fact.kind {
    Kind::Socket => socket_fact(drawing, NodeId(from), what),
    Kind::Connects => connect_fact(drawing, from),
    Kind::Binds => bind_fact(drawing, from),
    Kind::Runs
    | Kind::Starts
    | Kind::Sources
    | Kind::Asks
    | Kind::Builds
    | Kind::Links
    | Kind::DirectLink
    | Kind::Names
    | Kind::Handles
    | Kind::Subscribes
    | Kind::Timer
    | Kind::HostAccess => Ok(()),
  }
}

fn socket_fact(drawing: &mut Drawing, NodeId(from): NodeId<'_>, what: &str) -> Result<(), Never> {
  match Equality::from(what == "Events") {
    Equality::Equal => named_socket(drawing, NodeId(from), COMPOSITOR_EVENTS),
    Equality::Unequal => named_socket(drawing, NodeId(from), COMPOSITOR),
  }
}

fn named_socket(
  drawing: &mut Drawing,
  NodeId(from): NodeId<'_>,
  named: &str,
) -> Result<(), Never> {
  let Ok(to) = elsewhere(drawing, named, Of::Compositor);

  drawing.edge(Ends { from, to: &to }, "names the socket")
}

fn connect_fact(drawing: &mut Drawing, from: &str) -> Result<(), Never> {
  let Ok(to) = elsewhere(drawing, UNIX_SOCKET, Of::Socket);

  drawing.edge(Ends { from, to: &to }, "connects")
}

fn bind_fact(drawing: &mut Drawing, from: &str) -> Result<(), Never> {
  let Ok(to) = elsewhere(drawing, UNIX_SOCKET, Of::Socket);

  drawing.edge(Ends { from, to: &to }, "binds")
}

fn packages(drawing: &mut Drawing, architecture: &Architecture) -> Result<(), Never> {
  let Ok(timers) = facts::packages(&architecture.facts, Kind::Timer);
  let Ok(subscribed) = facts::subscriptions(&architecture.facts);

  for one in &architecture.facts {
    let Ok(()) = fact(drawing, one);
  }

  for (target, event_groups) in &subscribed {
    let Ok(()) = draw_subscriptions(drawing, target, event_groups);
  }

  let drawn: BTreeSet<String> = drawing
    .edges
    .iter()
    .flat_map(|edge| [edge.from.clone(), edge.to.clone()])
    .collect();

  let built: BTreeSet<&str> = architecture
    .facts
    .iter()
    .reject(|fact| fact.kind != Kind::Builds)
    .map(|fact| fact.package.as_str())
    .collect();

  for package in built {
    let Ok(()) = draw_package(drawing, &timers, &drawn, package);
  }

  Ok(())
}

fn draw_subscriptions(
  drawing: &mut Drawing,
  target: &facts::Target,
  event_groups: &BTreeSet<String>,
) -> Result<(), Never> {
  let Ok(from) = crate_id(&target.package);

  for named in event_groups {
    let Ok(()) = draw_subscription(drawing, NodeId(&from), named);
  }

  Ok(())
}

fn draw_subscription(
  drawing: &mut Drawing,
  NodeId(from): NodeId<'_>,
  named: &str,
) -> Result<(), Never> {
  let Ok(to) = event_group(drawing, named);

  drawing.edge(Ends { from, to: &to }, "subscribes")
}

fn draw_package(
  drawing: &mut Drawing,
  timers: &BTreeMap<String, BTreeSet<String>>,
  drawn: &BTreeSet<String>,
  package: &str,
) -> Result<(), Never> {
  let Ok(id) = crate_id(package);
  let Ok(clock) = clock_label(timers, package);

  match drawn.get(&id) {
    Some(_drawn) => {
      let Ok(()) = drawing.node(Node {
        id,
        look: Look {
          label: format!("{package}{clock}"),
          of: Of::Crate,
        },
      });
    }
    None => {}
  }

  Ok(())
}

fn clock_label(
  timers: &BTreeMap<String, BTreeSet<String>>,
  package: &str,
) -> Result<String, Never> {
  Ok(match timers.get(package) {
    Some(how) => format!(
      "\nkeeps a clock: {}",
      how.iter().cloned().collect::<Vec<_>>().join(", ")
    ),
    None => String::new(),
  })
}

fn drawing(architecture: &Architecture) -> Result<Drawing, Never> {
  let mut drawing = Drawing::default();

  for one in &architecture.units {
    let Ok(()) = unit(&mut drawing, one, architecture);
  }

  let Ok(()) = packages(&mut drawing, architecture);

  Ok(drawing)
}

pub fn draw(architecture: &Architecture) -> Result<String, Never> {
  let Ok(drawing) = drawing(architecture);

  drawing.to_dot()
}

pub fn elements(architecture: &Architecture) -> Result<String, serde_json::Error> {
  let Ok(drawing) = drawing(architecture);

  drawing.to_elements()
}

#[path = "../../../generated/console-browser-scripts/architecture.rs"]
mod interactive;

pub fn page(architecture: &Architecture) -> Result<String, serde_json::Error> {
  let elements = elements(architecture)?;
  let held = elements.replace("</", "<\\/");

  Ok(format!(
    "{PAGE_HEAD}{held}</script>\n<script>\n{}</script>\n</html>\n",
    interactive::SCRIPT
  ))
}

const PAGE_HEAD: &str = "\
<!doctype html>
<html lang=\"en\">
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<title>Desktop map</title>
<link rel=\"stylesheet\" href=\"../../files/home/@user@/.librewolf/console/chrome/palette.css\">
<style>
  html, body { margin: 0; height: 100%; background: var(--night); color: var(--text); font: 14px sans-serif; }
  #map { position: absolute; inset: 0; }
  #said { position: absolute; left: 16px; bottom: 16px; right: 16px; margin: 0; color: var(--soft); pointer-events: none; }
</style>
<div id=\"map\"></div>
<p id=\"said\">How the running desktop is connected. Written by `just map`; edit nothing here. Tap a node for what it touches, tap the background for all of it.</p>
<script src=\"https://cdnjs.cloudflare.com/ajax/libs/cytoscape/3.30.2/cytoscape.min.js\"></script>
<script id=\"elements\" type=\"application/json\">";
