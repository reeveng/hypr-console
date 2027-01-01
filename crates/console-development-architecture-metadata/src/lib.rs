//! Cargo's console declarations drive both the architecture map and portable CI.
//! A test harness can extend an explicit base list. Neither list grants portability.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
enum HostService {
  Clock,
  Configuration,
  Console,
  FileSystem,
  Network,
  Process,
  Scheduler,
  System,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Freestanding {
  Core,
  Alloc,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct ConsoleMetadata {
  pub portable: bool,
  pub freestanding: Option<Freestanding>,
  host_services: BTreeSet<HostService>,
  test_host_services: BTreeSet<HostService>,
}

impl ConsoleMetadata {
  pub fn read(package: &str, metadata: &Value) -> serde_json::Result<Self> {
    let declaration = match metadata.get("console") {
      Some(value) => value,
      None => return Ok(Self::default()),
    };

    match (
      declaration.get("host-services"),
      declaration.get("test-host-services"),
    ) {
      (None, Some(_)) => Err(serde::de::Error::custom(format!(
        "{package} needs host-services before test-host-services"
      ))),
      (Some(_), _) | (None, None) => Self::deserialize(declaration),
    }
  }

  pub fn service_limits(&self) -> serde_json::Result<String> {
    serde_json::to_string(&[&self.host_services, &self.test_host_services])
  }

  pub fn production_services(&self) -> serde_json::Result<String> {
    serde_json::to_string(&self.host_services)
  }
}

#[cfg(test)]
mod tests {
  use super::{ConsoleMetadata, Freestanding};
  use serde_json::json;

  #[test]
  fn freestanding_requirements_are_independent_of_host_permissions() -> serde_json::Result<()> {
    for (name, level) in [("core", Freestanding::Core), ("alloc", Freestanding::Alloc)] {
      let metadata = json!({ "console": { "freestanding": name } });
      let contract = ConsoleMetadata::read("example", &metadata)?;
      assert_eq!(contract.freestanding, Some(level));
      assert!(!contract.portable);
    }
    let invalid = json!({ "console": { "freestanding": "std" } });
    assert!(ConsoleMetadata::read("example", &invalid).is_err());
    Ok(())
  }

  #[test]
  fn package_service_names_are_checked_in_both_lists() -> serde_json::Result<()> {
    let contract = ConsoleMetadata::read(
      "example",
      &json!({ "console": {
        "portable": true, "host-services": [], "test-host-services": ["Clock", "Clock"]
      }}),
    )?;
    assert!(contract.portable);
    let production = contract.production_services()?;
    assert_eq!(production, "[]");
    let limits = contract.service_limits()?;
    assert_eq!(limits, r#"[[],["Clock"]]"#);

    for declaration in [
      json!({ "host-services": ["Clok"] }),
      json!({ "host-services": [], "test-host-services": ["Clok"] }),
    ] {
      let result = ConsoleMetadata::read("example", &json!({ "console": declaration }));
      assert!(matches!(result, Err(fault) if fault.to_string().contains("Clok")));
    }

    Ok(())
  }
}
