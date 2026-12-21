//! Render the operating-system overview and its source-derived Mermaid maps.

use std::collections::{BTreeMap, BTreeSet};

use cargo_metadata::{DependencyKind, Metadata, Package};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_kernel::interprocess_communication::{Call, Event, Packet, RequestIdentifier, Slot};

pub const PATH: &str = "docs/architecture/operating-system-transitions.md";

const TEMPLATE: &str = include_str!("operating_system.md");
const SHARED: &[&str] = &[
  "console-core-state-machine",
  "console-kernel",
  "console-kernel-handles",
  "console-kernel-paravirtual-devices",
  "console-kernel-site-isolation",
  "console-program-contract",
  "console-program-lifetime",
  "console-program-runtime",
  "console-operating-system-battery",
  "console-operating-system-calendar",
  "console-operating-system-compute",
  "console-operating-system-file-watching",
  "console-operating-system-processor-budget",
  "console-operating-system-resource-usage",
  "console-operating-system-wall-clock",
  "console-application-calculator-configuration",
  "console-palette",
];
const TARGET_ROUTERS: &[&str] = &[
  "console-operating-system-battery-local",
  "console-operating-system-calendar-local",
  "console-operating-system-file-watching-local",
  "console-operating-system-palette",
  "console-operating-system-process-supervision-local",
  "console-operating-system-processor-budget-local",
  "console-operating-system-wall-clock-local",
];
const PLATFORM_PREFIX: &str = "console-operating-system-";

#[derive(Debug)]
pub struct MissingCrate(&'static str);

impl std::fmt::Display for MissingCrate {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      out,
      "operating-system map crate {} is absent from the workspace",
      self.0
    )
  }
}

impl std::error::Error for MissingCrate {}

pub fn render(workspace: &Metadata) -> Result<String, MissingCrate> {
  let declared = dependencies(workspace)?;
  let Ok(transitions) = ipc_transitions();
  Ok(
    TEMPLATE
      .replace("<!-- crate-dependencies -->", &declared)
      .replace("<!-- ipc-transitions -->", &transitions),
  )
}

fn dependencies(workspace: &Metadata) -> Result<String, MissingCrate> {
  let packages: BTreeMap<_, _> = workspace
    .workspace_packages()
    .into_iter()
    .map(|package| (package.name.as_str(), package))
    .collect();
  let shared: Vec<_> = SHARED
    .iter()
    .map(|&name| {
      let &package = packages.get(name).ok_or(MissingCrate(name))?;
      Ok((name, package))
    })
    .collect::<Result<_, MissingCrate>>()?;
  let Ok(platforms) = platform_packages(&packages);
  let platform_nodes: Vec<_> = platforms
    .iter()
    .filter(|(name, _)| !TARGET_ROUTERS.contains(name))
    .map(|(&name, &package)| (name, package))
    .collect();
  let routers: Vec<_> = platforms
    .iter()
    .filter(|(name, _)| TARGET_ROUTERS.contains(name))
    .map(|(&name, &package)| (name, package))
    .collect();
  let mut graph = String::from("```mermaid\nflowchart LR\n");

  for (group, label, crates) in [
    ("shared", "Shared crates", shared.as_slice()),
    ("routers", "Target selection", routers.as_slice()),
    (
      "platforms",
      "Platform implementations",
      platform_nodes.as_slice(),
    ),
  ] {
    graph.push_str(&format!("    subgraph {group}[\"{label}\"]\n"));

    for &(package, _) in crates {
      let node_label = match package {
        "console-operating-system-unified-extensible-firmware-interface" => "UEFI platform crate",
        name => name,
      };
      let id = package.replace('-', "_");
      graph.push_str(&format!("        {id}[\"{node_label}\"]\n"));
    }

    graph.push_str("    end\n");
  }

  for &(source, package) in shared.iter().chain(&routers).chain(&platform_nodes) {
    let Ok(package_dependencies) = normal_dependencies(package);
    let targets: BTreeSet<_> = package_dependencies
      .filter(|name| SHARED.contains(name) || platforms.contains_key(name))
      .collect();

    for target in targets {
      let from = source.replace('-', "_");
      let to = target.replace('-', "_");
      graph.push_str(&format!("    {from} --> {to}\n"));
    }
  }

  graph.push_str("```");
  Ok(graph)
}

fn platform_packages<'workspace>(
  packages: &BTreeMap<&'workspace str, &'workspace Package>,
) -> Result<BTreeMap<&'workspace str, &'workspace Package>, Never> {
  let providers: Vec<_> = packages
    .iter()
    .filter(|(name, package)| {
      let Ok(mut dependencies) = normal_dependencies(package);
      name.starts_with(PLATFORM_PREFIX)
        && !SHARED.contains(name)
        && (TARGET_ROUTERS.contains(name)
          || dependencies.any(|dependency| SHARED.contains(&dependency)))
    })
    .map(|(&name, &package)| (name, package))
    .collect();

  Ok(
    providers
      .iter()
      .copied()
      .chain(
        providers
          .iter()
          .flat_map(|(_, package)| {
            let Ok(dependencies) = normal_dependencies(package);
            dependencies
          })
          .filter(|name| name.starts_with(PLATFORM_PREFIX) && !SHARED.contains(name))
          .filter_map(|name| packages.get(name).map(|&package| (name, package))),
      )
      .collect(),
  )
}

fn normal_dependencies(package: &Package) -> Result<impl Iterator<Item = &str>, Never> {
  Ok(
    package
      .dependencies
      .iter()
      .filter(|dependency| dependency.kind == DependencyKind::Normal)
      .map(|dependency| dependency.name.as_str()),
  )
}

fn ipc_transitions() -> Result<String, Never> {
  let identifier = RequestIdentifier(1);
  let packet = Packet {
    identifier,
    operation: None,
    value: 42,
  };
  let submission = Event::Submit(packet);
  let receipt = Event::Receive(packet);
  let reply = Event::Reply {
    identifier,
    value: packet.value,
  };
  let Ok(initial) = Call::initialize(&(), None);
  let Ok(queued) = Call::handle(initial.state, submission);
  let Ok(received) = Call::handle(queued.state, receipt);
  let Ok(settled) = Call::handle(received.state, reply);
  let requests = [
    submission,
    receipt,
    reply,
    Event::Cancel(identifier),
    Event::ServerExit,
    Event::ClientExit,
    Event::Take(identifier),
  ];
  let mut edges = BTreeMap::<_, Vec<_>>::new();

  for state in [initial.state, queued.state, received.state, settled.state] {
    let Ok(slot) = state.slot();
    let Ok(from) = slot_name(slot);

    for request in requests {
      let Ok(next) = Call::handle(state, request);
      let Ok(destination) = next.state.slot();
      let Ok(to) = slot_name(destination);

      match Equality::from(from == to) {
        Equality::Equal => {}
        Equality::Unequal => {
          let Ok(label) = event_name(request);
          edges.entry((from, to)).or_default().push(label);
        }
      }
    }
  }

  let Ok(slot) = initial.state.slot();
  let Ok(start) = slot_name(slot);
  let mut graph = format!("```mermaid\nstateDiagram-v2\n    [*] --> {start}\n");

  for ((from, to), events) in edges {
    graph.push_str(&format!("    {from} --> {to}: {}\n", events.join(" or ")));
  }

  graph.push_str("```");
  Ok(graph)
}

fn slot_name(slot: Slot) -> Result<&'static str, Never> {
  Ok(match slot {
    Slot::Free => "Free",
    Slot::Queued(_) => "Queued",
    Slot::Received(_) => "Received",
    Slot::Ready(_) => "Settled",
  })
}

fn event_name(event: Event) -> Result<&'static str, Never> {
  Ok(match event {
    Event::Submit(_) => "submit",
    Event::Receive(_) => "receive",
    Event::Reply { .. } => "reply",
    Event::Cancel(_) => "cancel",
    Event::ServerExit => "server exits",
    Event::ClientExit => "client exits",
    Event::Take(_) => "take receipt",
  })
}
