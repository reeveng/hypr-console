use super::*;
use crate::session::configuration::Backend;
use console_core_schema::laws;
use console_device_preferences::Profile;
use serde_json::json;

fn sample() -> io::Result<Configuration> {
  let Ok(settings) = Profile::from_text(
    "clock=12\npassword=private-password\nscreen-dim-idle-delay-on-battery=never\nlock-screen-idle-delay-plugged-in=90\n",
  );
  let mut document = Configuration::from_defaults(Backend::Console, &settings)?;
  let panel = json!({"make":"Maker","model":"Panel","serial":"SN-001","connector":null});
  let other = json!({"make":"Maker","model":"Panel","serial":"SN-002","connector":"card2:DP-1"});
  let screen = json!({
    "display":panel, "active":"private-workspace", "focused":true,
    "geometry":{"mode":[1920,1080],"refresh":60,"position":[0,0],"scale":1.5,"transform":0,"mirror":null}
  });
  let mirror = json!({
    "display":other, "active":null, "focused":false,
    "geometry":{"mode":[1920,1080],"refresh":60,"position":[0,0],"scale":1.5,"transform":0,"mirror":panel}
  });
  document.displays = serde_json::from_value(json!([{
    "screens":[screen,mirror],"workspaces":{"private-workspace":panel}
  }]))?;
  Ok(document)
}

#[test]
fn anonymous_and_recognized_monitors_keep_modes_without_workspace_names() -> io::Result<()> {
  for policy in [MonitorIdentity::Anonymous, MonitorIdentity::Include] {
    let exported = sample()?.export_setup(policy, vec![Package::Pacman("krita".into())])?;
    assert!(!exported.contains("private"));
    assert_eq!(
      exported.contains("SN-001"),
      policy == MonitorIdentity::Include
    );
    assert_eq!(
      exported.contains("Maker"),
      policy == MonitorIdentity::Include
    );
    assert_eq!(
      exported.contains("card2:DP-1"),
      policy == MonitorIdentity::Include
    );
    let restored = Transfer(policy).decode(&exported)?;
    assert_eq!(Transfer(policy).encode(&restored)?, exported);
    let assignments = restored.assignments()?;
    assert_eq!(
      assignments
        .get("screen-dim-idle-delay-on-battery")
        .map(String::as_str),
      Some("never")
    );
    assert_eq!(
      assignments
        .get("lock-screen-idle-delay-plugged-in")
        .map(String::as_str),
      Some("90")
    );
    let plan = restored
      .installation
      .ok_or_else(|| invalid("missing plan"))?;
    let [layout] = plan.layouts.as_slice() else {
      return Err(invalid("expected one layout"));
    };
    let [source, mirror] = layout.outputs.as_slice() else {
      return Err(invalid("expected two displays"));
    };
    assert_eq!(source.mode, (1920, 1080));
    assert_eq!(source.scale, 1.5);
    assert_eq!(mirror.mirror, Some(0));
    if policy == MonitorIdentity::Include {
      assert!(
        Transfer(MonitorIdentity::Anonymous)
          .decode(&exported)
          .is_err()
      );
      let named = exported.replace(r#""active":null"#, r#""active":"private""#);
      assert!(Transfer(policy).decode(&named).is_err());
    }
  }
  Ok(())
}

#[test]
fn secondary_card_names_do_not_relax_other_monitor_identifier_checks() -> io::Result<()> {
  let policy = MonitorIdentity::Include;
  let exported = sample()?.export_setup(policy, Vec::new())?;

  for (from, to) in [
    ("card2:DP-1", "custom:DP-1"),
    ("card2:DP-1", "card2:../DP-1"),
    ("card2:DP-1", "card2:DP-1:extra"),
    ("Maker", "card2:DP-1"),
  ] {
    let changed = exported.replace(from, to);
    assert!(matches!(Transfer(policy).decode(&changed), Err(_)), "{to}");
  }

  Ok(())
}

#[test]
fn declarative_preferences_and_software_survive_a_round_trip() -> io::Result<()> {
  let mut document = sample()?;
  document.installation = Some(serde_json::from_str(
    r#"{
    "filters":{"ads":"on","trackers":"on","color":"grayscale","invert":"off"},
    "accessibility":{"reduced_motion":"on","text_percent":125},
    "updates":"notify","power":{"on_battery":"power-saver","plugged_in":"balanced"},
    "audio":{"output":"headphones","volume_percent":45,"mute":"off"}
  }"#,
  )?);
  let packages = vec![
    Package::Pacman("libreoffice-fresh".into()),
    Package::Aur("example-git".into()),
    Package::Nixpkgs("kdePackages.kate".into()),
    Package::Mise("rust".into()),
    Package::Flatpak {
      id: "org.example.App".into(),
      scope: Scope::User,
      branch: "stable".into(),
    },
  ];
  let text = document.export_setup(MonitorIdentity::Anonymous, packages.clone())?;
  let transfer = Transfer(MonitorIdentity::Anonymous);
  let decoded = transfer.decode(&text)?;
  assert!(laws::round_trip(&transfer, &decoded).is_ok());
  let mut plan = decoded
    .installation
    .ok_or_else(|| invalid("missing plan"))?;
  assert_eq!(plan.packages, packages);
  assert_eq!(
    plan.filters.as_ref().and_then(|filters| filters.invert),
    Some(Switch::Off)
  );
  assert_eq!(plan.updates, Some(Updates::Notify));
  plan.packages.push(Package::Mise("rust".into()));
  assert!(PLAN.encode(&plan).is_err());
  Ok(())
}

#[test]
fn refuse_sensitive_fields_and_malformed_requests_in_both_directions() -> io::Result<()> {
  let transfer = Transfer(MonitorIdentity::Anonymous);
  let text = sample()?.export_setup(transfer.0, Vec::new())?;
  for request in [
    r#""credentials":{"token":"private"}"#,
    r#""wifi":{"ssid":"private"}"#,
    r#""filters":{"url":"private"}"#,
    r#""filters":{"trackers":"sometimes"}"#,
    r#""audio":{"volume_percent":101}"#,
    r#""accessibility":{"text_percent":0}"#,
    r#""updates":"private""#,
    r#""power":{"command":"private"}"#,
    r#""packages":[{"flatpak":{"id":"org.example.App","remote":"private","scope":"user","branch":"stable"}}]"#,
    r#""packages":[{"pacman":"-private"}]"#,
    r#""packages":[{"mise":"tool@private"}]"#,
    r#""packages":[{"nixpkgs":"https://user:private@example.invalid"}]"#,
    r#""packages":[{"aur":"../private"}]"#,
    r#""packages":[{"aur":"x"},{"aur":"x"}]"#,
  ] {
    let changed = text.replace(r#""packages":[]"#, request);
    let error = transfer
      .decode(&changed)
      .expect_err("invalid request accepted");
    assert!(!error.to_string().contains("private"));
  }
  for (from, to) in [
    (r#""mirror":0"#, r#""mirror":1"#),
    (r#""mirror":0"#, r#""mirror":2"#),
    (r#""scale":1.5"#, r#""scale":0"#),
    (r#""version":4"#, r#""version":3"#),
    (
      r#""installation":{"#,
      r#""wallpaper":"/home/private.jpg","installation":{"#,
    ),
    (
      r#""installation":{"#,
      r#""theme":"Ocean\npassword=private\n","installation":{"#,
    ),
  ] {
    assert!(transfer.decode(&text.replace(from, to)).is_err(), "{to}");
  }
  for id in [
    "",
    "-flag",
    "name;command",
    "user:private",
    "x\ny",
    "a..b",
    "package?token=private",
  ] {
    assert!(PACKAGE.encode(&Package::Pacman(id.to_owned())).is_err());
  }
  let too_many = Plan {
    packages: (0..4097)
      .map(|id| Package::Pacman(format!("app-{id}")))
      .collect(),
    ..Plan::default()
  };
  assert!(PLAN.check(&too_many).is_err());
  Ok(())
}

#[test]
fn matching_monitor_import_leaves_destination_workspaces_local()
-> Result<(), Box<dyn std::error::Error>> {
  use console_operating_system_atomic_writes::{LocalFiles, filesystem, whole};
  use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};

  let root = LocalTemporaryDirectories::run(private("monitor-transfer"))?;
  let Ok(at) = filesystem::TemporaryPath::directory(root, |_, fault| {
    console_core_logging::warn!("removing monitor test directory: {fault}")
  });
  let local = sample()?
    .encoded()?
    .replace("private-workspace", "local-only");
  LocalFiles::run(whole(&at.join(super::super::FILE), local.as_bytes()))?;
  let text = sample()?.export_setup(MonitorIdentity::Include, Vec::new())?;
  let changed = text.replace(r#""scale":1.5"#, r#""scale":2.0"#);
  let incoming = Transfer(MonitorIdentity::Include).decode(&changed)?;
  let merged = LocalFiles::run(incoming.with_local_displays(&at))?;
  let active = merged.encoded()?;
  assert!(active.contains(r#""active":"local-only""#));
  assert!(active.contains(r#""workspaces":{"local-only":"#));
  assert!(!active.contains(r#""scale":1.5"#));
  let exported = merged.export_setup(MonitorIdentity::Include, Vec::new())?;
  assert!(!exported.contains("local-only"));
  Ok(())
}
