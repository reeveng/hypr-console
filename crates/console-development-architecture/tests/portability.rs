use std::collections::BTreeSet;

use cargo_metadata::MetadataCommand;
use console_development_architecture::{ConsoleMetadata, facts};
use console_operating_system_atomic_writes::{LocalFiles, filesystem};

type Failure = Box<dyn std::error::Error>;

#[test]
fn freestanding_libraries_declare_their_build_and_forbid_unsafe_code() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let workspace = MetadataCommand::new().current_dir(root).no_deps().exec()?;
  let mut findings = BTreeSet::new();

  for package in workspace.workspace_packages() {
    let name = package.name.as_str();
    let contract = ConsoleMetadata::read(name, &package.metadata)?;
    let library = match package.targets.iter().find(|target| target.is_lib()) {
      Some(library) => library,
      None => continue,
    };
    let source = LocalFiles::run(filesystem::read_text(library.src_path.as_std_path()))?;
    let freestanding = source.lines().any(|line| {
      line == "#![no_std]" || (line.starts_with("#![cfg_attr(") && line.ends_with(", no_std)]"))
    });
    if freestanding != contract.freestanding.is_some() {
      let _ = findings.insert(format!(
        "{name}: match the no_std attribute and freestanding declaration"
      ));
    }

    match (contract.portable, contract.freestanding, name) {
      (false, None, _) => continue,
      // These two hosted contracts expose standard library locks and paths.
      (
        true,
        None,
        "console-core-synchronization" | "console-operating-system-screen-capture",
      ) => {}
      (true, None, _) => {
        let _ = findings.insert(format!(
          "{name}: portable libraries need a freestanding build"
        ));
      }
      // The kernel owns raw memory and hardware access.
      (false, Some(_), "console-kernel") => continue,
      (_, Some(_), _) => {}
    }

    let required = match name {
      // Only the volatile byte store has a local exception.
      "console-core-secret-erasure" => "#![deny(unsafe_code)]",
      // The optional byte-casting adapter supplies two audited trait implementations.
      "console-core-font-types" => {
        r#"#![cfg_attr(not(feature = "bytemuck"), forbid(unsafe_code))]"#
      }
      _ => "#![forbid(unsafe_code)]",
    };
    if !source.lines().any(|line| line == required) {
      let _ = findings.insert(format!("{name}: missing {required}"));
    }
  }
  assert!(findings.is_empty(), "{findings:#?}");
  Ok(())
}

#[test]
fn portable_packages_are_checked_for_direct_and_linked_host_access() -> Result<(), Failure> {
  let collected = facts::read(concat!(
    "{\"package\":\"decoder\",\"target\":\"lib\",\"kind\":\"host-access\",\"what\":\"clock std::time::Instant::now\"}\n",
    "{\"package\":\"decoder\",\"target\":\"lib\",\"kind\":\"links\",\"what\":\"helper\"}\n",
    "{\"package\":\"decoder\",\"target\":\"lib\",\"kind\":\"links\",\"what\":\"pixels\"}\n",
    "{\"package\":\"decoder\",\"target\":\"lib\",\"kind\":\"links\",\"what\":\"console_operating_system_wall_clock\"}\n",
    "{\"package\":\"decoder\",\"target\":\"lib\",\"kind\":\"links\",\"what\":\"console_operating_system_linux\"}\n",
    "{\"package\":\"console-operating-system-wall-clock\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"console_operating_system_wall_clock\"}\n",
    "{\"package\":\"console-operating-system-linux\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"console_operating_system_linux\"}\n",
    "{\"package\":\"helper\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"helper\"}\n",
    "{\"package\":\"helper\",\"target\":\"lib\",\"kind\":\"host-access\",\"what\":\"filesystem std::fs::read\"}\n",
    "{\"package\":\"pixels\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"pixels\"}\n",
  ))?;
  let portable = BTreeSet::from([
    String::from("console-operating-system-wall-clock"),
    String::from("decoder"),
    String::from("pixels"),
  ]);
  let Ok(found) = facts::portable_violations(&collected, &portable);

  assert_eq!(
    found,
    BTreeSet::from([
      String::from("decoder (lib) reaches clock std::time::Instant::now"),
      String::from("decoder (lib) links to helper, which supplies or uses host services"),
      String::from(
        "decoder (lib) links to console-operating-system-linux, which supplies or uses host services"
      ),
    ]),
  );

  Ok(())
}

#[test]
fn portable_packages_report_host_access_through_library_dependencies() -> Result<(), Failure> {
  let collected = facts::read(concat!(
    "{\"package\":\"decoder\",\"target\":\"decode\",\"kind\":\"links\",\"what\":\"helper\"}\n",
    "{\"package\":\"decoder\",\"target\":\"decode\",\"kind\":\"links\",\"what\":\"host\"}\n",
    "{\"package\":\"decoder\",\"target\":\"decode\",\"kind\":\"direct-link\",\"what\":\"helper\"}\n",
    "{\"package\":\"helper\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"helper\"}\n",
    "{\"package\":\"helper\",\"target\":\"lib\",\"kind\":\"links\",\"what\":\"middle\"}\n",
    "{\"package\":\"helper\",\"target\":\"lib\",\"kind\":\"direct-link\",\"what\":\"middle\"}\n",
    "{\"package\":\"middle\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"middle\"}\n",
    "{\"package\":\"middle\",\"target\":\"lib\",\"kind\":\"links\",\"what\":\"host\"}\n",
    "{\"package\":\"middle\",\"target\":\"lib\",\"kind\":\"direct-link\",\"what\":\"host\"}\n",
    "{\"package\":\"host\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"host\"}\n",
    "{\"package\":\"host\",\"target\":\"lib\",\"kind\":\"host-access\",\"what\":\"filesystem std::fs::read\"}\n",
    "{\"package\":\"helper\",\"target\":\"tool\",\"kind\":\"links\",\"what\":\"console_operating_system_linux\"}\n",
    "{\"package\":\"console-operating-system-linux\",\"target\":\"lib\",\"kind\":\"builds\",\"what\":\"console_operating_system_linux\"}\n",
  ))?;
  let portable = BTreeSet::from([String::from("decoder")]);
  let Ok(found) = facts::portable_violations(&collected, &portable);

  assert_eq!(
    found,
    BTreeSet::from([String::from(
      "decoder (decode) links to helper -> middle -> host, which supplies or uses host services"
    )]),
  );

  Ok(())
}

#[test]
fn a_portable_application_library_cannot_reach_around_its_configuration_capability()
-> Result<(), Failure> {
  let collected = facts::read(concat!(
    r#"{"package":"console-application-example","target":"lib","kind":"host-access","what":"filesystem std::fs::write"}"#,
    "\n",
    r#"{"package":"console-application-example","target":"lib","kind":"links","what":"console_program_runtime"}"#,
    "\n",
    r#"{"package":"console-program-runtime","target":"lib","kind":"builds","what":"console_program_runtime"}"#,
    "\n",
    r#"{"package":"console-application-example-linux","target":"lib","kind":"host-access","what":"filesystem std::fs::write"}"#,
    "\n",
  ))?;
  let portable = BTreeSet::from([String::from("console-application-example")]);
  let Ok(found) = facts::portable_violations(&collected, &portable);
  assert_eq!(
    found,
    BTreeSet::from([String::from(
      "console-application-example (lib) reaches filesystem std::fs::write"
    )]),
  );
  Ok(())
}

#[test]
fn portable_contracts_reject_platform_types_exposed_through_facades() -> Result<(), Failure> {
  let collected = facts::read(concat!(
    r#"{"package":"contract","target":"lib","kind":"host-access","what":"platform rustix::io::Errno"}"#,
    "\n",
    r#"{"package":"contract","target":"lib","kind":"host-access","what":"platform wayland_client::Connection"}"#,
    "\n",
  ))?;
  let portable = BTreeSet::from([String::from("contract")]);
  let Ok(found) = facts::portable_violations(&collected, &portable);
  assert_eq!(
    found,
    BTreeSet::from([
      String::from("contract (lib) reaches platform rustix::io::Errno"),
      String::from("contract (lib) reaches platform wayland_client::Connection"),
    ])
  );

  Ok(())
}
