//! Render the operating-system overview and its source-derived Mermaid maps.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};

use cargo_metadata::{Metadata, Package};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_kernel::interprocess_communication::{Call, Event, Packet, RequestIdentifier, Slot};

pub const PATH: &str = "docs/architecture/operating-system-transitions.md";

const TEMPLATE: &str = include_str!("operating_system.md");
const SHARED: &[&str] = &[
  "console-core-state-machine",
  "console-core-networking",
  "console-network-service",
  "console-kernel",
  "console-kernel-handles",
  "console-kernel-paravirtual-devices",
  "console-network-real-time-communication",
  "console-program-contract",
  "console-program-lifetime",
  "console-program-runtime",
  "console-operating-system-atomic-write-contracts",
  "console-operating-system-battery",
  "console-operating-system-calendar",
  "console-operating-system-compute",
  "console-operating-system-file-watching",
  "console-operating-system-files",
  "console-operating-system-keyboard",
  "console-operating-system-processor-budget",
  "console-operating-system-resource-usage",
  "console-operating-system-wall-clock",
  "console-application-calculator-configuration",
  "console-device-palette",
];
const TARGET_ROUTERS: &[&str] = &[
  "console-operating-system-atomic-writes",
  "console-operating-system-calendar-local",
  "console-operating-system-descriptors",
  "console-operating-system-error-numbers",
  "console-operating-system-files-local",
  "console-operating-system-palette",
  "console-operating-system-process-supervision-local",
  "console-operating-system-processes",
  "console-operating-system-processor-budget-local",
  "console-operating-system-randomness",
  "console-operating-system-signals",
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
  let shared = shared_packages(&packages)?;
  let Ok(platforms) = platform_packages(&packages);
  let platform_nodes: Vec<_> = platforms
    .iter()
    .reject(|(name, _)| TARGET_ROUTERS.contains(name))
    .map(|(&name, &package)| (name, package))
    .collect();
  let routers: Vec<_> = platforms
    .iter()
    .reject(|(name, _)| !TARGET_ROUTERS.contains(name))
    .map(|(&name, &package)| (name, package))
    .collect();
  let mut graph = String::from("```mermaid\nflowchart LR\n");
  let Ok(()) = draw_groups(&mut graph, &shared, &routers, &platform_nodes);
  let drawn = Drawn {
    shared: &shared,
    routers: &routers,
    platform_nodes: &platform_nodes,
    platforms: &platforms,
  };
  let Ok(()) = draw_edges(&mut graph, &drawn);

  graph.push_str("```");
  Ok(graph)
}

fn shared_packages<'workspace>(
  packages: &BTreeMap<&'workspace str, &'workspace Package>,
) -> Result<Vec<(&'workspace str, &'workspace Package)>, MissingCrate> {
  SHARED
    .iter()
    .map(|&name| {
      let &package = packages.get(name).ok_or(MissingCrate(name))?;
      Ok((name, package))
    })
    .collect()
}

fn draw_groups(
  graph: &mut String,
  shared: &[(&str, &Package)],
  routers: &[(&str, &Package)],
  platform_nodes: &[(&str, &Package)],
) -> Result<(), Never> {
  for (group, label, crates) in [
    ("shared", "Shared crates", shared),
    ("routers", "Target selection", routers),
    ("platforms", "Platform implementations", platform_nodes),
  ] {
    let Ok(()) = draw_group(graph, (group, label), crates);
  }

  Ok(())
}

fn draw_group(
  graph: &mut String,
  (group, label): (&str, &str),
  crates: &[(&str, &Package)],
) -> Result<(), Never> {
  graph.push_str(&format!("    subgraph {group}[\"{label}\"]\n"));

  for &(package, _) in crates {
    let Ok(()) = draw_crate(graph, package);
  }

  graph.push_str("    end\n");

  Ok(())
}

fn draw_crate(graph: &mut String, package: &str) -> Result<(), Never> {
  let node_label = match package {
    "console-operating-system-unified-extensible-firmware-interface" => "UEFI platform crate",
    name => name,
  };
  let id = package.replace('-', "_");
  graph.push_str(&format!("        {id}[\"{node_label}\"]\n"));

  Ok(())
}

struct Drawn<'a> {
  shared: &'a [(&'a str, &'a Package)],
  routers: &'a [(&'a str, &'a Package)],
  platform_nodes: &'a [(&'a str, &'a Package)],
  platforms: &'a BTreeMap<&'a str, &'a Package>,
}

fn draw_edges(graph: &mut String, drawn: &Drawn<'_>) -> Result<(), Never> {
  for &(source, package) in drawn
    .shared
    .iter()
    .chain(drawn.routers)
    .chain(drawn.platform_nodes)
  {
    let Ok(()) = draw_package_edges(graph, drawn.platforms, source, package);
  }

  Ok(())
}

fn draw_package_edges(
  graph: &mut String,
  platforms: &BTreeMap<&str, &Package>,
  source: &str,
  package: &Package,
) -> Result<(), Never> {
  let Ok(package_dependencies) = normal_dependencies(package);
  let targets: BTreeSet<_> = package_dependencies
    .reject(|name| (SHARED.contains(name), platforms.contains_key(*name)) == (false, false))
    .collect();

  for target in targets {
    let from = source.replace('-', "_");
    let to = target.replace('-', "_");
    graph.push_str(&format!("    {from} --> {to}\n"));
  }

  Ok(())
}

fn platform_packages<'workspace>(
  packages: &BTreeMap<&'workspace str, &'workspace Package>,
) -> Result<BTreeMap<&'workspace str, &'workspace Package>, Never> {
  let providers: Vec<_> = packages
    .iter()
    .reject(|(name, package)| {
      let Ok(mut dependencies) = normal_dependencies(package);

      match (
        name.starts_with(PLATFORM_PREFIX),
        SHARED.contains(name),
        TARGET_ROUTERS.contains(name),
      ) {
        (true, false, true) => false,
        (true, false, false) => !dependencies.any(|dependency| SHARED.contains(&dependency)),
        _ => true,
      }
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
          .reject(|name| {
            (name.starts_with(PLATFORM_PREFIX), SHARED.contains(name)) != (true, false)
          })
          .flat_map(|name| packages.get(name).map(|&package| (name, package))),
      )
      .collect(),
  )
}

fn normal_dependencies(package: &Package) -> Result<impl Iterator<Item = &str>, Never> {
  let Ok(dependencies) = crate::facts::normal_dependencies(package);
  Ok(dependencies.map(|dependency| dependency.name.as_str()))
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
    (submission, "submit"),
    (receipt, "receive"),
    (reply, "reply"),
    (Event::Cancel(identifier), "cancel"),
    (Event::ServerExit, "server exits"),
    (Event::ClientExit, "client exits"),
    (Event::Take(identifier), "take receipt"),
  ];
  let mut edges = BTreeMap::<_, Vec<_>>::new();

  for state in [initial.state, queued.state, received.state, settled.state] {
    let Ok(slot) = state.slot();
    let Ok(from) = slot_name(slot);

    for (request, label) in requests {
      let Ok(next) = Call::handle(state, request);
      let Ok(destination) = next.state.slot();
      let Ok(to) = slot_name(destination);

      match Equality::from(from == to) {
        Equality::Equal => {}
        Equality::Unequal => {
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
