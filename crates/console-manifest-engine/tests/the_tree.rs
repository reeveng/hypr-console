//! What the manifest says, held against the tree it is a manifest of.
//!
//! These need the repository rather than a fixture, so they live out here
//! rather than beside the code. Everything that can be decided from a string
//! alone is tested next to the function that decides it.

mod reading;

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Output;

use console_operating_system_atomic_writes::LocalFiles;
use console_operating_system_atomic_writes::Stored;
use console_operating_system_directory_listing::Descend;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_manifest_records::manifest::{BuildName, LiveFile};
use console_manifest_records::modes;
use reading::{Failure, Section, cargo_manifests, names, read, root, section};

struct Unit<'a>(&'a str);

impl<'a> Unit<'a> {
  fn directives(&self, keys: &[&str]) -> Result<Vec<&'a str>, Never> {
    let wanted: BTreeSet<&str> = keys.iter().copied().collect();

    Ok(
      self
        .0
        .lines()
        .flat_map(|line| {
          let (key, _) = line.split_once('=')?;
          wanted.get(key).map(|_| line)
        })
        .collect(),
    )
  }

  fn members(&self, prefix: &str) -> Result<BTreeSet<String>, Never> {
    Ok(
      self
        .0
        .lines()
        .flat_map(|line| line.strip_prefix(prefix))
        .flat_map(str::split_whitespace)
        .map(str::to_owned)
        .collect(),
    )
  }

  fn commands(&self) -> Result<Vec<String>, Never> {
    Ok(
      self
        .0
        .lines()
        .flat_map(|line| {
          let (key, command) = line.split_once('=')?;
          let _ = key.strip_prefix("Exec")?;
          Some(command)
        })
        .flat_map(str::split_whitespace)
        .map(|word| word.trim_start_matches(['-', '@', ':', '+', '!']))
        .flat_map(|word| word.strip_prefix('/').map(|_| word.to_owned()))
        .collect(),
    )
  }
}

fn console(arguments: &[&str]) -> Result<Output, Failure> {
  let done = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    {
      let Ok(prepared_command) =
        console_device_external_programs::command_for(env!("CARGO_BIN_EXE_console"));
      prepared_command
    }
    .args(arguments),
  )?;

  Ok(done)
}

#[test]
fn service_commands_keep_prefixed_and_repeated_entries_separate() {
  let unit = Unit(
    "ExecStartPre=-/bin/before\nExecStart=+/bin/main --config /etc/config\nExecStart=/bin/again\nDescription=/bin/ignored",
  );
  let Ok(start) = unit.directives(&["ExecStart"]);
  let Ok(commands) = unit.commands();

  assert_eq!(
    start,
    [
      "ExecStart=+/bin/main --config /etc/config",
      "ExecStart=/bin/again"
    ]
  );
  assert_eq!(
    commands,
    ["/bin/before", "/bin/main", "/etc/config", "/bin/again"]
  );
}

#[test]
fn doctor_is_listed_in_help_and_checks_paths_without_a_manifest() -> Result<(), Failure> {
  let commands = console(&["--help"])?;
  let command_help = String::from_utf8(commands.stdout)?;
  assert!(commands.status.success());
  assert!(command_help.contains("doctor"));
  assert!(command_help.contains("update"));
  assert!(command_help.contains("console-update"));
  assert!(command_help.contains("brightness"));

  let help = console(&["doctor", "--help"])?;
  let profile_help = String::from_utf8(help.stdout)?;
  assert!(help.status.success());
  assert!(profile_help.contains("console doctor"));
  assert!(profile_help.contains("development"));
  assert!(profile_help.contains("--report-only"));

  let present = console(&["doctor", "path", "/dev/null"])?;
  let report = String::from_utf8(present.stdout)?;
  assert!(present.status.success());
  assert!(report.contains("present  path /dev/null"));

  let invalid = console(&["doctor", "unknown-profile"])?;
  let usage = String::from_utf8(invalid.stderr)?;
  assert_eq!(invalid.status.code(), Some(2));
  assert!(usage.contains("console doctor"));

  Ok(())
}

fn walked(from: &Path) -> Result<Vec<PathBuf>, Failure> {
  let Ok(listing) = console_operating_system_directory_listing::LocalDirectories::run(
    console_operating_system_directory_listing::recursive(from, |at| {
      match at.file_name().and_then(|part| part.to_str()) {
        Some("__pycache__") => Descend::Past,
        Some(_) | None => Descend::Into,
      }
    }),
  );
  let mut found = Vec::new();

  for entry in listing {
    match entry {
      Ok(path) => {
        let kind = entry_kind(&path)?;

        match (path.ends_with("__pycache__"), kind) {
          (false, EntryKind::File) => found.push(path),
          (true, _) | (false, EntryKind::Directory | EntryKind::Absent) => {}
        }
      }
      Err(unlisted) => match unlisted.fault.kind().cmp(&ErrorKind::NotFound) {
        ::core::cmp::Ordering::Equal => {}
        ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
          return Err(Failure::from(unlisted));
        }
      },
    }
  }

  found.sort();

  Ok(found)
}

enum EntryKind {
  File,
  Directory,
  Absent,
}

fn entry_kind(path: &Path) -> Result<EntryKind, Failure> {
  match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::metadata(path),
  ) {
    Ok(metadata) => Ok(match metadata.is_dir() {
      true => EntryKind::Directory,
      false => EntryKind::File,
    }),
    Err(fault) => match fault.kind().cmp(&ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(EntryKind::Absent),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(Failure::from(fault)),
    },
  }
}

fn every_file() -> Result<Vec<(PathBuf, String)>, Failure> {
  let Ok(root) = root();
  let files = root.join("files");
  let mut carried = Vec::new();

  let walked_files = walked(&files)?;

  for path in walked_files {
    let inside = path.strip_prefix(&files)?;
    let relative = inside.to_str().ok_or("a packaged path in UTF-8")?;
    let live = format!("/{relative}");

    carried.push((path, live));
  }

  Ok(carried)
}

fn every((under, ending): (&str, &str)) -> Result<Vec<PathBuf>, Failure> {
  let carried = every_file()?;

  Ok(
    carried
      .into_iter()
      .flat_map(|(path, live)| {
        let _ = live.find(under)?;
        let _ = live.strip_suffix(ending)?;
        Some(path)
      })
      .collect(),
  )
}

fn mode_of(live: &str, head: &[u8]) -> Result<u32, Never> {
  modes::of(live, head)
}

const SOMEONE: &str = "ada";

fn carried_or_declared(held: &str) -> Result<BTreeSet<String>, Failure> {
  let files = section(held, Section::Files)?;
  let elsewhere = section(held, Section::Elsewhere)?;
  let built = section(held, Section::Build)?;

  Ok(
    files
      .into_iter()
      .chain(elsewhere)
      .chain(
        built
          .into_iter()
          .map(|name| format!("/usr/local/bin/{name}")),
      )
      .collect(),
  )
}

fn manifest() -> Result<String, Failure> {
  let held = read("desktop.conf")?;
  let machines = read("machines.conf")?;
  let Ok(every) = console_manifest_records::machines::of_every(&machines);

  Ok(format!("{held}\n{every}"))
}

fn programs() -> Result<BTreeSet<String>, Failure> {
  let crates = cargo_manifests()?;
  let mut made = BTreeSet::new();

  for (_, cargo) in crates {
    match cargo.bin {
      Some(binaries) => made.extend(binaries.into_iter().map(|binary| binary.name)),
      None => made.extend(cargo.package),
    }
  }

  Ok(made)
}

#[test]
fn the_manifest_this_desktop_wears_is_one_the_engine_can_read() -> Result<(), Failure> {
  let Ok(root) = root();
  let at = root.to_str().ok_or("a root that is a string")?;
  let done = console(&["list", "--root", at])?;
  let said = std::str::from_utf8(&done.stdout)?;

  assert!(
    done.status.success(),
    "console list could not read desktop.conf:\n{said}"
  );

  for section in ["[packages]", "[build]", "[files]", "[services]", "[masked]"] {
    assert!(said.contains(section), "{section} is not in the manifest");
  }

  Ok(())
}

#[test]
fn the_paper_service_sets_a_ground_and_paints_no_picture_of_its_own() -> Result<(), Failure> {
  let held = read("files/etc/systemd/user/console-paper.service")?;
  let Ok(sets) = Unit(&held).directives(&["ExecStart"]);
  let commands = sets.join("\n");

  assert!(
    commands.contains("console-paper serve "),
    "the paper service sets no ground color, so the screen is black until \
         console-wallpaper paints: {sets:?}"
  );
  assert!(
    !commands.contains(".webp"),
    "the paper service paints a picture of its own: {sets:?}"
  );

  Ok(())
}

#[test]
fn the_keyboard_follows_nothing_because_it_takes_the_devices_itself() -> Result<(), Failure> {
  let held = read("files/etc/systemd/user/console-input-keyboard.service")?;
  let Ok(ordered) = Unit(&held).directives(&["After", "Requires"]);

  assert!(
    ordered.is_empty(),
    "the keyboard is ordered against something again: {ordered:?}. It takes the pad and the \
         keyboard InputPlumber publishes when its surface goes up and hands them back when it \
         comes down, so there is nothing left for an ordering to protect."
  );

  Ok(())
}

#[test]
fn everything_meant_to_be_run_will_be_installed_able_to_run() -> Result<(), Failure> {
  let carried = every_file()?;

  for (path, live) in carried {
    let whole = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(&path),
    )?;
    let head: Vec<u8> = whole.into_iter().take(4).collect();

    match head.as_slice() {
      [b'#', b'!', ..] | [0x7f, b'E', b'L', b'F', ..] => {
        assert_eq!(
          mode_of(&live, &head),
          Ok(0o755),
          "{live} is a program and would be installed unrunnable"
        );
      }
      _ => {}
    }
  }

  Ok(())
}

#[test]
fn files_in_the_users_home_are_installed_as_the_user() -> Result<(), Failure> {
  let held = read("desktop.conf")?;
  let files = section(&held, Section::Files)?;

  assert!(!files.is_empty(), "the manifest names no files");

  for path in files {
    let expected = match path.strip_prefix("/home/@user@/") {
      Some(_) => SOMEONE,
      None => "root",
    };

    assert_eq!(
      modes::owner_of(&path, SOMEONE).as_deref(),
      Ok(expected),
      "{path} would be installed as the wrong user"
    );
  }

  Ok(())
}

#[test]
fn every_program_the_device_builds_is_one_this_repository_holds() -> Result<(), Failure> {
  let (held, machines) = prepare_machines()?;
  let Ok(overlays) = console_manifest_records::machines::of_every(&machines);
  let made = programs()?;
  let mut built = section(&held, Section::Build)?;
  let extra_builds = section(&overlays, Section::Build)?;
  built.extend(extra_builds);

  for name in built {
    assert!(
      made.contains(&name),
      "the manifest builds {name} and nothing here makes a program called that; \
             this repository makes {made:?}"
    );
  }

  Ok(())
}

#[cfg(test)]
fn prepare_machines() -> Result<(String, String), Failure> {
  let held = read("desktop.conf")?;
  let machines = read("machines.conf")?;
  Ok((held, machines))
}

#[test]
fn the_font_the_bar_draws_its_icons_in_is_one_the_manifest_installs() -> Result<(), Failure> {
  let asked = console_core_fonts::ICONS;

  assert!(
    asked.contains("Nerd Font Mono"),
    "the bar asks for {asked:?}. Only the Mono cut draws these glyphs centered in \
         their cell; in the others the ink overflows the advance and hangs off the right, \
         which puts every icon a different distance off center"
  );

  let manifest = manifest()?;
  let packages = names(&manifest, Section::Packages)?;

  assert!(
    packages.contains("ttf-fantasque-nerd"),
    "[packages] does not name the font the bar asks for"
  );

  Ok(())
}

#[test]
fn every_file_the_manifest_lists_is_in_the_tree() -> Result<(), Failure> {
  let Ok(root) = root();
  let files = root.join("files");
  let manifest = manifest()?;
  let listed = section(&manifest, Section::Files)?;

  for path in listed {
    let relative = LiveFile::parse(&path)?;
    let Ok(source_path) = relative.source_path();
    let installed = files.join(source_path);
    let metadata = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::metadata(&installed),
    )
    .map_err(|fault| format!("{path} is listed but cannot be read: {fault}"))?;

    assert!(metadata.is_file(), "{path} is listed and is not a file");
  }

  Ok(())
}

#[test]
fn every_file_in_the_tree_is_listed() -> Result<(), Failure> {
  let manifest = manifest()?;
  let files = section(&manifest, Section::Files)?;
  let mut listed = BTreeSet::new();

  for path in files {
    let relative = LiveFile::parse(&path)?;
    let Ok(source_path) = relative.source_path();
    listed.insert(format!("/{}", source_path.as_ref().display()));
  }

  assert_all_listed(&listed)
}

fn assert_all_listed(listed: &BTreeSet<String>) -> Result<(), Failure> {
  let carried = every_file()?;

  for (_, live) in carried {
    let _present = listed
      .get(&live)
      .ok_or_else(|| format!("{live} is in the tree and nothing installs it"))?;
  }

  Ok(())
}

#[test]
fn wifi_privacy_rotates_link_and_lease_identifiers_together() -> Result<(), Failure> {
  use console_manifest_records::manifest::{Manifest, Written};

  let path = "/etc/NetworkManager/conf.d/60-console-wifi-privacy.conf";
  let source = manifest()?;
  let desktop = Manifest::read(&source)?;
  let Ok(policy) = desktop.write_policy(path);
  assert_eq!(policy, Written::Once);

  let config = read(&format!("files{path}"))?;
  let settings = prepare_settings(&config)?;

  let device = "[device-console-wifi-privacy]";
  assert_eq!(settings.get(&(device, "match-device")), Some(&"type:wifi"));
  assert_eq!(
    settings.get(&(device, "wifi.scan-rand-mac-address")),
    Some(&"yes")
  );

  for (key, value) in [
    ("match-device", "type:wifi"),
    ("wifi.cloned-mac-address", "random"),
    ("connection.stable-id", "${RANDOM}"),
    ("ipv4.dhcp-client-id", "stable"),
    ("ipv4.dhcp-send-hostname", "false"),
    ("ipv6.dhcp-duid", "stable-uuid"),
    ("ipv6.dhcp-iaid", "stable"),
    ("ipv6.dhcp-send-hostname", "false"),
    ("ipv6.addr-gen-mode", "stable-privacy"),
    ("ipv6.ip6-privacy", "2"),
  ] {
    assert_eq!(
      settings.get(&("[connection-console-wifi-privacy]", key)),
      Some(&value),
      "{key}"
    );
  }

  Ok(())
}

#[cfg(test)]
fn prepare_settings(config: &str) -> Result<BTreeMap<(&str, &str), &str>, Failure> {
  let mut section = "";
  let mut settings = BTreeMap::new();

  for line in config.lines().map(str::trim) {
    match line.as_bytes().first() {
      None | Some(b'#') => continue,
      Some(b'[') => section = line,
      Some(_) => {
        let (key, value) = line.split_once('=').ok_or("missing Wi-Fi setting value")?;
        settings.insert((section, key), value);
      }
    }
  }

  Ok(settings)
}

#[test]
fn every_service_has_a_unit_the_manifest_carries() -> Result<(), Failure> {
  let held = manifest()?;
  let files = section(&held, Section::Files)?;
  let services = section(&held, Section::Services)?;
  let listed: BTreeSet<String> = files.into_iter().collect();

  for service in services {
    assert!(
      listed.contains(&format!("/etc/systemd/user/{service}")),
      "{service} is enabled and its unit is not carried"
    );
  }

  Ok(())
}

#[test]
fn the_target_pulls_in_exactly_the_services_that_are_enabled() -> Result<(), Failure> {
  let held = manifest()?;
  let services = section(&held, Section::Services)?;
  let enabled: BTreeSet<String> = services.into_iter().collect();
  let wanted = wanted_services(&enabled)?;

  assert_eq!(wanted, enabled);

  Ok(())
}

fn wanted_services(enabled: &BTreeSet<String>) -> Result<BTreeSet<String>, Failure> {
  let mut wanted: BTreeSet<String> = BTreeSet::new();

  for service in enabled {
    let unit = read(&format!("files/etc/systemd/user/{service}"))?;

    let directives: BTreeSet<&str> = unit.lines().map(str::trim).collect();
    wanted.extend(
      directives
        .get("WantedBy=console.target")
        .map(|_| service.clone()),
    );
  }

  Ok(wanted)
}

#[test]
fn desktop_input_and_background_services_compete_in_separate_slices() -> Result<(), Failure> {
  let groups: [(&str, &str, &[&str]); 3] = [
    ("session", "400", &["input-controller", "lock"]),
    (
      "session",
      "200",
      &[
        "input-keyboard",
        "home",
        "bar",
        "panels",
        "overview",
        "control-center",
      ],
    ),
    (
      "background",
      "20",
      &[
        "health",
        "resource-usage",
        "upload-errors",
        "upload-errors-network",
        "wallpaper-live",
      ],
    ),
  ];

  for (slice, weight, services) in groups {
    for name in services {
      let contents = read(&format!("files/etc/systemd/user/console-{name}.service"))?;
      let Ok(properties) = Unit(&contents).directives(&[
        "Slice",
        "CPUWeight",
        "CPUSchedulingPolicy",
        "CPUAffinity",
        "Nice",
      ]);
      assert_eq!(
        properties,
        [
          format!("Slice={slice}.slice"),
          format!("CPUWeight={weight}")
        ],
        "{name}"
      );
    }
  }

  Ok(())
}

#[test]
fn rust_session_starts_and_stops_the_desktop_services() -> Result<(), Failure> {
  let held = manifest()?;
  let services = section(&held, Section::Services)?;
  let mut enabled: BTreeSet<_> = services.into_iter().collect();
  let unit = read("files/etc/systemd/user/console-rust.target")?;
  let target = Unit(&unit);
  let Ok(stopped) = target.members("PropagatesStopTo=");
  let Ok(started) = target.members("Wants=");
  assert_eq!(stopped, enabled);
  assert!(
    enabled.remove("console-idle.service"),
    "idle starts separately for lock recovery"
  );
  assert_eq!(started, enabled);
  Ok(())
}

#[test]
fn every_program_a_unit_starts_is_carried() -> Result<(), Failure> {
  let held = manifest()?;
  let listed = carried_or_declared(&held)?;

  check_listed(&listed)
}

#[cfg(test)]
fn check_listed(listed: &BTreeSet<String>) -> Result<(), Failure> {
  let found = every(("/etc/systemd/user/", ""))?;

  for unit in found {
    let said = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&unit),
    )?;
    let name = unit
      .file_name()
      .and_then(std::ffi::OsStr::to_str)
      .ok_or("a packaged filename in UTF-8")?;
    let Ok(started) = Unit(&said).commands();

    'commands: for command in started {
      match command.strip_prefix("/usr/local/") {
        Some(_) => {}
        None => continue 'commands,
      }

      assert!(
        listed.contains(&command),
        "{name} starts {command}, which is not carried"
      );
    }
  }

  Ok(())
}

#[test]
fn every_program_a_carried_script_reaches_for_is_carried() -> Result<(), Failure> {
  let held = manifest()?;
  let listed = carried_or_declared(&held)?;

  let found = every(("/usr/local/bin/", ""))?;

  check_script_commands(&listed, found)
}

#[cfg(test)]
fn check_script_commands(listed: &BTreeSet<String>, found: Vec<PathBuf>) -> Result<(), Failure> {
  for path in found {
    let said = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    ) {
      Ok(said) => said,
      Err(_not_text_this_can_read) => continue,
    };
    let name = path
      .file_name()
      .and_then(std::ffi::OsStr::to_str)
      .ok_or("a packaged filename in UTF-8")?;
    let Ok(reached) = reaches_for(&said);

    for at in reached {
      assert!(
        listed.contains(&at),
        "{name} runs {at}, which is not carried"
      );
    }
  }

  Ok(())
}

#[derive(Clone, Copy)]
enum Identifier {
  Executable,
  Rust,
}

impl Identifier {
  fn read(self, text: &str) -> Result<String, Never> {
    let mut name = String::new();

    for letter in text.chars() {
      match (self, letter) {
        (Self::Executable, '-') | (Self::Executable | Self::Rust, '_') => name.push(letter),
        (Self::Executable | Self::Rust, other) => match other.is_alphanumeric() {
          true => name.push(letter),
          false => break,
        },
      }
    }

    Ok(name)
  }
}

fn reaches_for(said: &str) -> Result<BTreeSet<String>, Never> {
  Ok(
    said
      .split("/usr/local/bin/")
      .skip(1)
      .flat_map(|rest| {
        let Ok(name) = Identifier::Executable.read(rest);

        match name.as_str() {
          "" => None,
          _ => Some(format!("/usr/local/bin/{name}")),
        }
      })
      .collect(),
  )
}

#[test]
fn every_shell_script_parses() -> Result<(), Failure> {
  let carried = every_file()?;

  for (path, live) in carried {
    let said = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    ) {
      Ok(said) => said,
      Err(_not_text_this_can_read) => continue,
    };
    let first = said.lines().next().map_or("", str::trim);

    let shell = first.strip_prefix("#!").and_then(|header| {
      header
        .split_once("/sh")
        .or_else(|| header.split_once("bash"))
    });

    match shell {
      Some(_) => {}
      None => continue,
    }

    shell_parses(&path, &live)?;
  }

  let Ok(root) = root();
  check_root(root)
}

#[cfg(test)]
fn check_root(root: PathBuf) -> Result<(), Failure> {
  let scripts = written_in(&root.join("crates"), &["sh"])?;

  for path in scripts {
    match path.parent() {
      Some(directory) if directory.ends_with("src/scripts") => {
        shell_parses(&path, &path.display().to_string())?;
      }
      Some(_) | None => {}
    }
  }

  Ok(())
}

#[cfg(test)]
fn shell_parses(path: &Path, name: &str) -> Result<(), Failure> {
  let Ok(mut asking) = Program::Sh.command();
  let done = console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    asking.arg("-n").arg(path),
  )?;
  let diagnostic = std::str::from_utf8(&done.stderr)?;

  assert!(done.status.success(), "{name}: {}", diagnostic.trim());

  Ok(())
}

#[test]
fn every_yaml_file_parses() -> Result<(), Failure> {
  let found = every(("", ".yaml"))?;

  for path in found {
    let said = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    )?;

    serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&said)
      .map_err(|fault| format!("{}: {fault}", path.display()))?;
  }

  Ok(())
}

#[test]
fn every_json_file_parses() -> Result<(), Failure> {
  let found = every(("", ".json"))?;

  for path in found {
    let said = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    )?;

    serde_json::from_str::<serde::de::IgnoredAny>(&said)
      .map_err(|fault| format!("{}: {fault}", path.display()))?;
  }

  Ok(())
}

#[test]
fn something_answers_when_a_password_is_asked_for() -> Result<(), Failure> {
  let held = manifest()?;
  let services = names(&held, Section::Services)?;

  assert!(services.contains("console-polkit.service"));

  let said = read("files/etc/systemd/user/console-polkit.service")?;
  let Ok(starts) = Unit(&said).commands();

  assert!(
    starts.join("\n").contains("polkit"),
    "the polkit service starts {starts:?}"
  );
  let lines: BTreeSet<_> = said.lines().collect();
  assert!(lines.contains("SystemCallFilter=mincore"));

  Ok(())
}

fn process_name(line: &str) -> Result<Option<&str>, Never> {
  match line.strip_prefix('#') {
    Some(_) => return Ok(None),
    None => {}
  }

  match line.find("pkill").or_else(|| line.find("pgrep")) {
    Some(_) => {}
    None => return Ok(None),
  }

  let words: Vec<&str> = line.split_whitespace().collect();

  match words.contains(&"-f") {
    true => Ok(None),
    false => Ok(words.windows(2).find_map(|pair| match pair {
      ["-x", name] => Some(*name),
      _ => None,
    })),
  }
}

#[test]
fn the_kernel_name_limit_only_applies_to_exact_process_name_matches() {
  assert_eq!(process_name("pkill -x example"), Ok(Some("example")));
  assert_eq!(process_name("pgrep -f -x /usr/bin/example"), Ok(None));
  assert_eq!(process_name("# pkill -x example"), Ok(None));
  assert_eq!(process_name("other -x example"), Ok(None));
}

#[test]
fn nothing_matches_a_process_by_a_name_the_kernel_cannot_hold() -> Result<(), Failure> {
  const COMM: u32 = 15;

  let scripts = every(("/usr/local/bin/", ""))?;

  for path in scripts {
    let held = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    ) {
      Ok(held) => held,
      Err(_not_text_this_can_read) => continue,
    };

    'lines: for line in held.lines().map(str::trim) {
      let Ok(probe) = process_name(line);

      let pattern = match probe {
        Some(pattern) => pattern,
        None => continue 'lines,
      };
      let Ok(long) = fitted::<_, u32>(pattern.len());

      assert!(
        long <= COMM,
        "{} matches a process by the name {pattern:?}, which is {long} characters. The \
                 kernel keeps {COMM}, so this matches nothing and fails silently. Match the \
                 path with -f instead.",
        path.display(),
      );
    }
  }

  Ok(())
}

#[test]
fn the_keyboard_the_desktop_asks_is_one_the_manifest_installs() -> Result<(), Failure> {
  let installed = format!(
    "/usr/local/bin/{}",
    console_input_actions::mode::KEYBOARD
  );
  let held = manifest()?;
  let mut programs = names(&held, Section::Files)?;
  let built = section(&held, Section::Build)?;
  programs.extend(
    built
      .into_iter()
      .map(|name| format!("/usr/local/bin/{name}")),
  );

  assert!(
    programs.contains(&installed),
    "the manifest neither carries nor builds {installed}, so the toggle asks a program \
         no one has"
  );

  Ok(())
}

#[test]
fn the_compositors_file_binds_nothing() -> Result<(), Failure> {
  let lua = read("files/home/@user@/.config/console/hypr/hyprland.lua")?;
  let bound: Vec<&str> = lua
    .lines()
    .flat_map(|line| line.find("hl.bind(").map(|_| line))
    .collect();

  assert!(
    bound.is_empty(),
    "the table is the only place that says what a press does, and this file says it too: {}",
    bound.join("\n")
  );

  Ok(())
}

#[test]
fn reloading_the_compositor_restores_saved_display_settings() -> Result<(), Failure> {
  let lua = read("files/home/@user@/.config/console/hypr/hyprland.lua")?;
  let (_, hooked) = lua
    .split_once("hl.on(\"config.reloaded\", function()")
    .ok_or("the compositor does not handle a configuration reload")?;
  let (callback, _) = hooked
    .split_once("\nend)")
    .ok_or("unfinished reload hook")?;
  let Ok(scale) = InternalProgram::Scale.path();
  let restore = format!("hl.exec_cmd(\"{scale} apply\")");

  let instructions: BTreeSet<&str> = callback.lines().map(str::trim).collect();
  assert!(instructions.contains(restore.as_str()));
  Ok(())
}

#[test]
fn waking_the_display_does_not_require_a_backlight() -> Result<(), Failure> {
  let said = read("crates/console-application-settings/src/bin/console-brightness.rs")?;
  let (_, from) = said
    .split_once("fn run_with<")
    .ok_or("brightness effect handler")?;
  let body = from.split_once("\nfn ").map_or(from, |(body, _)| body);
  let (before_probe, _) = body
    .split_once("screen::here()")
    .ok_or("backlight lookup")?;

  assert!(
    before_probe.contains("wake_if_undim(asked, services)"),
    "undim must wake the display before probing the backlight"
  );
  let (_, wake) = said
    .split_once("fn wake_if_undim<")
    .ok_or("display wake handler")?;
  let wake_body = wake
    .split_once("\nfn ")
    .map_or(wake, |(handler, _)| handler);
  assert!(
    wake_body.contains("Brightness::Manual(Manual::Undim) => panel_on(&mut services.compositor)"),
    "undim must send the wake command to the compositor"
  );

  let unit = read("files/etc/systemd/user/console-idle.service")?;
  let directives: BTreeSet<&str> = unit.lines().collect();
  assert!(
    said.contains("console_compositor::DisplayPower::On.set().run(compositor)"),
    "undim does not use the shared command for putting the panel on"
  );
  assert!(
    directives.contains("ExecStartPre=-/usr/local/bin/console-compositor display-on"),
    "the idle unit no longer puts the screen on through the compositor adapter"
  );
  assert!(
    directives.contains("ExecStopPost=-/usr/local/bin/console-brightness undim"),
    "the idle unit no longer restores display power and brightness when it stops"
  );
  assert!(
    directives.contains("ExecStart=/usr/local/bin/lock-screen idle"),
    "the idle unit no longer starts Console's idle daemon"
  );

  Ok(())
}

fn written_in(at: &Path, endings: &[&str]) -> Result<Vec<PathBuf>, Failure> {
  let every = walked(at)?;
  let endings_2: BTreeSet<&str> = endings.iter().copied().collect();

  Ok(
    every
      .into_iter()
      .flat_map(|path| {
        let extension = path.extension().and_then(|kind| kind.to_str())?;
        let _ = endings_2.get(extension)?;
        Some(path)
      })
      .collect(),
  )
}

fn keys_in(asked: &str) -> Result<Vec<&str>, Never> {
  Ok(
    asked
      .split('=')
      .rev()
      .skip(1)
      .map(|before| {
        let end = before.trim_end();
        end
          .char_indices()
          .rev()
          .find_map(|(at, letter)| match letter {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => None,
            separator => end.get(at..).and_then(|tail| tail.strip_prefix(separator)),
          })
          .map_or(end, |name| name)
      })
      .collect(),
  )
}

fn dispatch_table(dispatch: &str) -> Result<Option<(&str, &str)>, Never> {
  let (named, table) = match dispatch.split_once('(') {
    Some(parts) => parts,
    None => return Ok(None),
  };

  for letter in named.chars() {
    match letter {
      'a'..='z' | '.' | '_' => {}
      _ => return Ok(None),
    }
  }

  Ok(table.strip_prefix('{').map(|_| {
    let asked = table.split_once(')').map_or(table, |(asked, _)| asked);
    (named, asked)
  }))
}

#[test]
fn every_key_a_dispatch_hands_the_compositor_is_one_it_reads() -> Result<(), Failure> {
  const READ: &[&str] = &[
    "action",
    "direction",
    "follow",
    "mode",
    "monitor",
    "relative",
    "window",
    "workspace",
    "x",
    "y",
  ];

  let Ok(root) = root();
  let mut written = written_in(&root.join("crates"), &["rs"])?;

  let configured = written_in(&root.join("files"), &["lua", "conf", "service"])?;

  written.extend(configured);

  let mut unread = Vec::new();

  for path in written {
    let said = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    ) {
      Ok(said) => said,
      Err(_not_text_this_can_read) => continue,
    };

    'dispatches: for dispatch in said.split("hl.dsp.").skip(1) {
      let Ok(parsed) = dispatch_table(dispatch);
      let (named, asked) = match parsed {
        Some(table) => table,
        None => continue 'dispatches,
      };

      let Ok(keys) = keys_in(asked);

      'keys: for key in keys {
        match (named, key) {
          ("send_key_state", "mods" | "key" | "state") => continue 'keys,
          _ => {}
        }

        unread.extend(
          (!READ.contains(&key))
            .then(|| format!("{}: {key} in hl.dsp.{named}({asked})", path.display())),
        );
      }
    }
  }

  assert!(
    unread.is_empty(),
    "a dispatch names a key this compositor does not read, which it answers with `ok` and \
         does nothing -- the renaming sweep turned `action` into `effect` inside these strings \
         once, and the screen stopped coming back on. A key Hyprland does read goes in READ \
         once it has been seen working:\n{}",
    unread.join("\n")
  );

  Ok(())
}

fn crate_manifests() -> Result<Vec<(String, PathBuf)>, Failure> {
  let crates = cargo_manifests()?;
  let mut holds = Vec::new();

  for (_, cargo) in crates {
    for binary in cargo.bin.into_iter().flatten() {
      holds.extend(binary.source.map(|source| (binary.name, source)));
    }
  }

  Ok(holds)
}

fn modules(held: &str) -> Result<BTreeSet<(String, String)>, Never> {
  Ok(
    held
      .match_indices("console_")
      .flat_map(|(at, _)| {
        let rest = held.get(at..)?;
        let Ok(whole) = Identifier::Rust.read(rest);
        let after = rest.get(whole.len()..)?;
        let after_2 = after.strip_prefix("::")?;
        let Ok(module) = Identifier::Rust.read(after_2);

        let first = module.chars().next()?;
        (!first.is_uppercase()).then(|| (whole.replace('_', "-"), module))
      })
      .collect(),
  )
}

fn reached_by(bin: &Path) -> Result<String, Failure> {
  let own = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(bin),
  )?;
  let Ok(root) = root();
  let crates = root.join("crates");
  let mut held = own.clone();
  let Ok(modules) = modules(&own);

  for (what, module) in modules {
    let crate_name = BuildName::parse(&what)?;
    let module_name = BuildName::parse(&module)?;
    let source = crates.join(crate_name).join("src").join(module_name);

    reached_by_for_module(&mut held, &source)?;
  }

  Ok(held)
}

fn reached_by_for_module(held: &mut String, source: &Path) -> Result<(), Failure> {
  for at in [source.with_extension("rs"), source.join("mod.rs")] {
    match LocalFiles::run(console_operating_system_atomic_writes::read(&at)) {
      Ok(Stored::Text(text)) => held.push_str(&text),
      Ok(Stored::Absent) => {}
      Ok(Stored::Failed(why)) => return Err(Failure::from(why)),
    }
  }

  Ok(())
}

const FORCES: [&str; 15] = [
  "LockPersonality",
  "MemoryDenyWriteExecute",
  "NoNewPrivileges",
  "PrivateDevices",
  "ProtectClock",
  "ProtectHostname",
  "ProtectKernelLogs",
  "ProtectKernelModules",
  "ProtectKernelTunables",
  "RestrictAddressFamilies",
  "RestrictNamespaces",
  "RestrictRealtime",
  "RestrictSUIDSGID",
  "SystemCallArchitectures",
  "SystemCallFilter",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bound {
  Seccomp,
  Free,
}

fn bound(value: &str) -> Result<Bound, Never> {
  Ok(match value.trim() {
    "" | "no" | "false" | "off" | "0" => Bound::Free,
    _ => Bound::Seccomp,
  })
}

fn read_for(unit: &Path) -> Result<Vec<PathBuf>, Failure> {
  let file_name = unit.file_name().ok_or("a unit name")?;
  let named = file_name.to_str().ok_or("a unit name in UTF-8")?;
  let whose = match named.strip_suffix(".service") {
    Some(whose) => whose,
    None => return Ok(Vec::new()),
  };
  let mut theirs = read_theirs(whose)?;

  theirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));

  Ok(theirs)
}

fn read_theirs(whose: &str) -> Result<Vec<PathBuf>, Failure> {
  let every = every(("etc/systemd/user", ".conf"))?;
  let theirs: Vec<PathBuf> = every
    .into_iter()
    .flat_map(|path| {
      let parent = path.parent()?;
      let file = parent.file_name()?;
      let name = file.to_str()?;
      let stem = name.strip_suffix(".service.d")?;
      let suffix = whose.strip_prefix(stem)?;

      match (stem.strip_suffix('-'), suffix) {
        (Some(_), _) | (None, "") => Some(path),
        (None, _) => None,
      }
    })
    .collect();
  Ok(theirs)
}

fn still_seccomp(unit: &Path) -> Result<BTreeSet<String>, Failure> {
  let mut standing: BTreeMap<String, Bound> = BTreeMap::new();
  let read_for = read_for(unit)?;

  for path in std::iter::once(unit.to_path_buf()).chain(read_for) {
    let held = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    )?;
    let Ok(service) = console_core_initialization_files::lines(
      &held,
      console_core_initialization_files::Under("Service"),
    );

    'lines: for line in service {
      let (key, value) = match line.split_once('=') {
        Some((key, value)) => (key.trim(), value),
        None => continue 'lines,
      };

      match FORCES.contains(&key) {
        true => {
          let Ok(how) = bound(value);
          standing.insert(key.to_owned(), how);
        }
        false => {}
      }
    }
  }

  Ok(
    standing
      .into_iter()
      .flat_map(|(key, how)| match how {
        Bound::Seccomp => Some(key),
        Bound::Free => None,
      })
      .collect(),
  )
}

#[cfg(test)]
fn crossing() -> Result<BTreeSet<String>, Failure> {
  let holds = crate_manifests()?;
  let mut reached: Vec<(String, String)> = Vec::new();

  for (name, bin) in holds {
    let near = reached_by(&bin)?;

    reached.push((name, near));
  }

  let crossing: BTreeSet<String> = reached
    .iter()
    .flat_map(|(name, near)| near.find("console_session_cachyos::").map(|_| name.clone()))
    .collect();

  assert!(
    !crossing.is_empty(),
    "nothing in the tree crosses to Game Mode"
  );

  let Ok(crosses) = extend_crossing_paths(&reached, &crossing);

  Ok(crosses)
}

#[cfg(test)]
fn extend_crossing_paths(
  reached: &[(String, String)],
  crossing: &BTreeSet<String>,
) -> Result<BTreeSet<String>, Never> {
  let mut crosses = crossing.clone();

  for (name, near) in reached {
    'dependencies: for far in crossing {
      match near.find(far.as_str()) {
        Some(_) => {
          crosses.insert(name.clone());
          break 'dependencies;
        }
        None => {}
      }
    }
  }

  Ok(crosses)
}

#[test]
fn every_unit_that_can_cross_to_game_mode_may_still_become_root() -> Result<(), Failure> {
  let crosses = prepare_crosses()?;

  let found = every(("etc/systemd/user", ".service"))?;

  for unit in found {
    let held = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&unit),
    )?;
    let Ok(started) = Unit(&held).commands();
    let starts: BTreeSet<String> = started
      .into_iter()
      .flat_map(|path| path.rsplit_once('/').map(|(_, name)| name.to_string()))
      .collect();

    match starts.intersection(&crosses).next() {
      None => continue,
      Some(_) => {}
    }

    let (named, standing) = prepare_named(&unit)?;

    assert!(
      standing.is_empty(),
      "{named} starts a program that crosses to Game Mode, which is done with pkexec, and \
             after everything read for it {standing:?} is still set. Each of those is seccomp, \
             and a unit of an unprivileged manager carrying any seccomp at all is a process with \
             the no-new-privileges bit whatever NoNewPrivileges= says: pkexec fails with \
             \"pkexec must be setuid root\", the session is never recorded, and the button does \
             nothing."
    );
  }

  Ok(())
}

#[cfg(test)]
fn prepare_crosses() -> Result<BTreeSet<String>, Failure> {
  let switcher = read("crates/console-session-cachyos/src/lib.rs")?;

  assert!(
    switcher.contains("Program::Pkexec"),
    "the switcher no longer becomes root, and what is below is only about the fact that it does"
  );

  let confining = read("files/etc/systemd/user/console-.service.d/confining.conf")?;

  assert!(
    confining.contains("NoNewPrivileges=yes"),
    "nothing takes the setuid bit away any more, so nothing has to be given it back"
  );

  let crosses = crossing()?;
  Ok(crosses)
}

#[cfg(test)]
fn prepare_named(unit: &Path) -> Result<(&str, BTreeSet<String>), Failure> {
  let file_name = unit.file_name().ok_or("a unit name")?;
  let named = file_name.to_str().ok_or("a unit name in UTF-8")?;
  let standing = still_seccomp(unit)?;
  Ok((named, standing))
}

#[test]
fn the_first_run_terminal_is_not_under_the_prefix_filter() -> Result<(), Failure> {
  let held = read("files/etc/systemd/user/console-first-run.service")?;

  assert!(
    held.contains("/usr/bin/alacritty"),
    "first-run no longer starts alacritty, so the reason the filter is off has gone"
  );

  let Ok(root) = root();
  let standing = still_seccomp(&root.join("files/etc/systemd/user/console-first-run.service"))?;

  assert!(
    standing.is_empty(),
    "console-first-run starts alacritty, and Mesa asks mincore, which @system-service \
     answers with SIGSYS. The apply then puts the release back. The setup inside that \
     terminal can also sudo, and any seccomp on a user manager sets no-new-privileges. \
     After every drop-in {standing:?} is still set."
  );

  Ok(())
}
