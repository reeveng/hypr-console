use super::*;
use console_core_places::Base;
use console_core_search::{Match, Query};
use console_package_manager::{flatpak, system};

pub(super) const DESKTOP: [&str; 6] =
  ["gtk", "qt", "terminal", "handlers", "services", "launchers"];
const ENGINES: [&str; 3] = ["webkit", "servo", "chromium"];
const FREETUBE: &str = "io.freetubeapp.FreeTube";
const ITEMS: [(&str, &str); 16] = [
  (
    "login",
    "Use Console's pattern login instead of SDDM after reboot",
  ),
  ("gtk", "Use Console colors and dark styling in GTK apps"),
  (
    "qt",
    "Use Console colors, icons and widget style in Qt apps",
  ),
  (
    "terminal",
    "Use Console's Alacritty configuration and set the XDG terminal",
  ),
  (
    "handlers",
    "Use Console file defaults and LibreWolf for links",
  ),
  (
    "services",
    "Connect desktop services to Console and move Syncthing startup",
  ),
  (
    "launchers",
    "Refresh launchers and add a separate LibreWolf profile allowing unsigned extensions",
  ),
  ("delay", "Allow up to 15 seconds for locking before sleep"),
  (
    "zram",
    "Enable RAM-sized compressed swap at priority 100 next boot",
  ),
  ("watches", "Raise a smaller inotify watch limit to 524288"),
  (
    "plumber",
    "Enable InputPlumber at boot for external controllers",
  ),
  ("freetube", "Install FreeTube from Flathub"),
  ("pamac", "Install Pamac from the AUR using yay"),
  ("webkit", "Install WPE WebKit for Console Browser"),
  ("servo", "Install experimental Servo for Console Browser"),
  ("chromium", "Install Chromium for Console Browser"),
];

type Answers = BTreeMap<String, bool>;

fn engine_argument(names: &[String]) -> Result<String> {
  names
    .first()
    .is_some_and(|_| names.iter().all(|n| ENGINES.contains(&n.as_str())))
    .require("Choose one or more engines from webkit, servo and chromium")?;
  let chosen = ENGINES
    .into_iter()
    .reject(|key| !names.iter().any(|name| name == key))
    .map(|name| format!("\"{name}\""))
    .collect::<Vec<_>>()
    .join(" ");
  Ok(format!("[ {chosen} ]"))
}

pub(super) fn install_engines(user: &Account, names: &[String]) -> Result<()> {
  let selection = engine_argument(names)?;
  let Ok(state) = user.setup_state();
  LocalFiles::run(filesystem::create_private_folders(&state))?;
  let link = state.join("browser-engines");
  let entry = existing(&link)?;
  entry
    .is_none_or(|item| item.is_symlink())
    .require("Review the existing browser engine directory")?;
  let Ok(mut build) =
    console_package_manager::user::build_browser_engines(&user.release, &selection, &link);
  checked(&mut build)?;
  println!("Installed {selection}. Restart Console Browser to use these engines.");
  Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Platform {
  Desktop,
  Handheld,
}

pub(super) enum Visit {
  First,
  Manual,
}

pub(super) struct Device {
  platform: Platform,
  battery: Presence,
  lid: Presence,
  manager: String,
  ram: u64,
  gamepad: Presence,
}

fn probe(path: impl AsRef<Path>) -> Result<String, Never> {
  Ok(match text(path) {
    Ok(body) => body.trim().to_owned(),
    Err(_unavailable) => String::new(),
  })
}

pub(super) fn platform() -> Result<Platform, Never> {
  let Ok(product) = probe("/sys/class/dmi/id/product_name");
  let Ok(family) = probe("/sys/class/dmi/id/product_family");
  Platform::identified([&product, &family])
}

impl Platform {
  fn identified(names: [&str; 2]) -> Result<Self, Never> {
    let Ok(legion) = Query::new("Legion Go");

    for name in names {
      let Ok(found) = legion.matches_text(name);

      match found {
        Match::Found => return Ok(Self::Handheld),
        Match::Absent => {}
      }
    }

    Ok(Self::Desktop)
  }

  fn groups(self) -> Result<&'static [&'static str], Never> {
    Ok(match self {
      Self::Handheld => &["services", "launchers"],
      Self::Desktop => &DESKTOP,
    })
  }

  fn offer(self, (key, manager): (&str, &str)) -> Result<Membership, Never> {
    let Ok(allowed) = self.groups();

    Ok(match (key, self, manager) {
      ("login", Self::Desktop, "sddm") => Membership::Included,
      ("login", _, _) => Membership::Excluded,
      _ => Membership::from(!matches!(
        (DESKTOP.contains(&key), allowed.contains(&key)),
        (true, false)
      )),
    })
  }
}

pub(super) fn apply_desktop(user: &Account) -> Result<()> {
  let Ok(target) = platform();
  let Ok(groups) = target.groups();
  desktop::apply(user, groups)
}

fn detected(folder: &str, predicate: impl Fn(&Path) -> bool) -> Result<Presence, Never> {
  Ok(Presence::from(paths(Path::new(folder)).is_ok_and(
    |entries| entries.iter().any(|path| predicate(path)),
  )))
}

fn device() -> Result<Device> {
  let Ok(memory) = probe("/proc/meminfo");
  let capacity = memory
    .lines()
    .find_map(|line| line.strip_prefix("MemTotal:"))
    .and_then(|line| line.split_whitespace().next())
    .map(str::parse::<u64>)
    .transpose()?;
  let ram = capacity.map_or(0, |kb| ::core::primitive::u64::wrapping_shr(kb, 10_u32));
  let Ok(platform) = platform();
  let manager = login::manager()?;
  let Ok(gamepad) = detected("/sys/class/input", |p| {
    p.file_name()
      .is_some_and(|s| s.as_encoded_bytes().starts_with(b"js"))
  });
  let Ok(lid) = detected("/proc/acpi/button/lid", |p| {
    file(&p.join("state")) == Ok(Presence::Present)
  });
  let Ok(battery) = detected("/sys/class/power_supply", |p| {
    probe(p.join("type")).is_ok_and(|kind| kind == "Battery")
  });
  Ok(Device {
    ram,
    platform,
    manager,
    gamepad,
    lid,
    battery,
  })
}

fn service(user: &Account, name: &str) -> Result<Presence> {
  let unit = desktop::service_unit(name)?;
  let Ok(config) = Base::Configuration.under(&user.home);
  let link = under(&config.join("systemd/user/console.target.wants"), name)?;
  let entry = current(&link)?;
  let Ok(installed) = file(&unit);
  Ok(match Presence::from(installed == Presence::Present) {
    Presence::Present => Presence::from(entry == Entry::Link(unit)),
    Presence::Absent => Presence::Absent,
  })
}

fn installed(user: &Account, (section, name): (&str, &str)) -> Result<Presence> {
  match section {
    "build" => {
      let binary = under(Path::new("/usr/local/bin"), name)?;
      Ok(Presence::from(
        LocalFiles::run(filesystem::metadata(binary)).is_ok_and(|meta| meta.mode() & 0o111 != 0),
      ))
    }
    "files" => launcher(Path::new(name)),
    "services" => service(user, name),
    _ => Err(Box::<dyn std::error::Error>::from("Unknown section")),
  }
}

fn launcher(path: &Path) -> Result<Presence> {
  match path.strip_prefix("/usr/share/applications") {
    Ok(_) => {
      let Ok(found) = file(path);
      Ok(found)
    }
    Err(_outside) => Ok(Presence::Present),
  }
}

fn report_section(user: &Account, section: &str) -> Result<()> {
  let values = contents(user, section)?;
  let mut missing = Vec::new();

  for name in values {
    let found = installed(user, (section, &name))?;

    match found {
      Presence::Absent => {}
      Presence::Present => continue,
    }

    missing.push(name);
  }

  println!(
    "{section} — {} missing {}",
    missing.len(),
    missing.join(" ")
  );
  Ok(())
}

fn report(user: &Account) -> Result<()> {
  let packages = contents(user, "packages")?;
  let named = packages.iter().map(String::as_str).collect::<Vec<_>>();
  let missing = system::LocalPacman::run(system::unmet_dependencies(&named))?;
  println!(
    "{} packages checked. Missing {}",
    packages.len(),
    missing.join(" ")
  );

  for section in ["build", "files", "services"] {
    report_section(user, section)?;
  }

  Ok(())
}

fn desktop_status(user: &Account) -> Result<()> {
  for group in DESKTOP {
    match desktop::pending(user, group) {
      Ok(count) => println!("{group} — {count} pending"),
      Err(error) => println!("{group} — review {error}"),
    }
  }

  Ok(())
}

fn displays() -> Result<()> {
  let outputs = paths(Path::new("/sys/class/drm"))?;

  for path in outputs {
    let Ok(state) = probe(path.join("status"));

    match state.as_str() {
      "connected" => {
        let Ok(modes) = probe(path.join("modes"));
        println!(
          "Display {} {}",
          path.display(),
          modes.lines().next().map_or("unknown", |m| m)
        );
      }
      _ => {}
    }
  }

  Ok(())
}

fn host_status() -> Result<()> {
  for name in host::NAMES {
    let state = host::status(name)?;
    println!("{name} — {}", state.as_deref().map_or("available", |s| s));
  }

  let Ok(swaps) = probe("/proc/swaps");
  let disk = swaps
    .lines()
    .skip(1)
    .any(|line| host::swap_device(line) == Ok(host::Swap::Disk));
  let Ok(delay) = probe("/sys/module/usbcore/parameters/autosuspend");
  println!("Active disk swap {disk}. USB autosuspend delay {delay} s");
  let Ok(power) = file(Path::new("/etc/systemd/user/console-power-key.service"));
  let Ok(reader) = file(Path::new("/etc/console-auth/external-reader"));
  println!("Console power key {power:?}. External reader override {reader:?}");
  Ok(())
}

fn apps(user: &Account) -> Result<()> {
  let Ok(plumber) = detected("/etc/systemd/system", |p| {
    file(&p.join("inputplumber.service")) == Ok(Presence::Present)
  });
  let Ok(pamac) = file(Path::new("/usr/bin/pamac-manager"));
  let Ok(data) = Base::Share.under(&user.home);
  let freetube = match file(Path::new("/usr/bin/freetube")) {
    Ok(Presence::Present) => true,
    Ok(Presence::Absent) => [PathBuf::from("/var/lib/flatpak"), data.join("flatpak")]
      .iter()
      .any(|base| {
        existing(&base.join("app").join(FREETUBE).join("current")).is_ok_and(|m| m.is_some())
      }),
  };
  println!(
    "InputPlumber enabled {plumber:?}. Pamac installed {pamac:?}. FreeTube installed {freetube}"
  );
  let Ok(state) = user.setup_state();
  let folder = state.join("browser-engines/bin");

  for engine in ENGINES {
    let binary = under(&folder, format!("console-browser-renderer-{engine}"))?;
    let Ok(selected) = file(&binary);
    println!("{engine} selected through Nix {selected:?}");
  }

  Ok(())
}

fn describe(user: &Account, facts: &Device) -> Result<(), Never> {
  let Ok(family) = probe("/sys/class/dmi/id/product_family");
  let model = match family.as_str() {
    "" => {
      let Ok(product) = probe("/sys/class/dmi/id/product_name");
      product
    }
    _ => family,
  };
  let Ok(revision) = probe(user.release.join(".git/console-release"));
  let Ok(pattern) = file(&user.config.join(PATTERN));
  println!("Console Setup {revision} ({model})");
  println!(
    "Memory {} MiB, battery {:?}, lid {:?}, gamepad {:?}",
    facts.ram, facts.battery, facts.lid, facts.gamepad
  );
  println!("Login {}. Saved pattern {pattern:?}", facts.manager);
  Ok(())
}

fn desktop_report(user: &Account) -> Result<()> {
  displays()?;
  report(user)?;
  desktop_status(user)
}

pub(super) fn status(user: &Account) -> Result<Device> {
  let facts = device()?;
  let Ok(()) = describe(user, &facts);
  desktop_report(user)?;
  host_status()?;
  apps(user)?;
  println!("Restore with --undo, --restore-login or --restore-host NAME.");
  Ok(facts)
}

fn category(key: &str) -> Result<&'static str> {
  let desktop = DESKTOP.contains(&key);
  let browser = ENGINES.contains(&key);
  let known = ITEMS.iter().any(|(id, _)| *id == key);

  match (known, desktop, browser) {
    (true, true, false) => Ok("desktop"),
    (true, false, true) => Ok("browser"),
    (true, false, false) => Ok("host"),
    _ => Err(Box::<dyn std::error::Error>::from(format!(
      "Unknown or ambiguous preference {key}"
    ))),
  }
}

fn preference(answers: &mut Answers, section: Option<&str>, row: &str) -> Result<()> {
  let (name, value) = row.split_once('=').ok_or("Malformed setup preference")?;
  let key = name.trim();
  let expected = category(key)?;
  (section == Some(expected)).require(format!("Expected {key} under [{expected}]"))?;
  let enabled = setting(value)?;
  let _old = answers.insert(key.to_owned(), enabled == Choice::Yes);
  Ok(())
}

fn setting(value: &str) -> Result<Choice> {
  match value.trim().to_ascii_lowercase().as_str() {
    "1" | "yes" | "true" | "on" => Ok(Choice::Yes),
    "0" | "no" | "false" | "off" => Ok(Choice::No),
    _ => Err(Box::<dyn std::error::Error>::from(format!(
      "Expected yes or no, got {value}"
    ))),
  }
}

fn settings(answers: &mut Answers, body: &str) -> Result<()> {
  let mut section = None;

  for row in body
    .lines()
    .map(str::trim)
    .reject(|row| matches!(row.as_bytes(), [] | [b'#' | b';', ..]))
  {
    let Ok(group) = console_core_initialization_files::heading(row);

    match group {
      Some(name) => section = Some(name),
      None => preference(answers, section, row)?,
    }
  }

  Ok(())
}

fn defaults(user: &Account) -> Result<Answers> {
  let mut answers = Answers::new();
  settings(
    &mut answers,
    include_str!("../../../files/usr/local/share/console/setup/defaults.ini"),
  )?;

  for path in [
    PathBuf::from("/usr/local/share/console/setup/defaults.ini"),
    PathBuf::from("/etc/console-setup.ini"),
    user.config.join("setup.ini"),
  ] {
    let body = optional(path)?;
    settings(&mut answers, &body)?;
  }

  Ok(answers)
}

fn preserve(user: &Account, answers: &mut Answers) -> Result<()> {
  let Ok(config) = Base::Configuration.under(&user.home);

  for (key, name) in [
    ("gtk", "gtk-3.0/gtk.css"),
    ("qt", "kdeglobals"),
    ("terminal", "alacritty/alacritty.toml"),
    ("handlers", "mimeapps.list"),
  ] {
    let path = under(&config, name)?;
    let Ok(present) = file(&path);

    match present {
      Presence::Present => {}
      Presence::Absent => continue,
    }

    let _old = answers.insert(key.to_owned(), false);
  }

  preserve_terminal(&config, answers)
}

fn preserve_terminal(config: &Path, answers: &mut Answers) -> Result<()> {
  let terminals = optional(config.join("xdg-terminals.list"))?;
  let other = terminals
    .as_bytes()
    .first()
    .is_some_and(|_| !terminals.contains("Alacritty.desktop"));

  match Presence::from(other) {
    Presence::Present => {}
    Presence::Absent => return Ok(()),
  }

  let _old = answers.insert(String::from("terminal"), false);
  Ok(())
}

fn restore_choices(user: &Account, answers: &mut Answers) -> Result<()> {
  let Ok(state) = user.setup_state();
  let choices = state.join("choices.json");
  let Ok(present) = file(&choices);

  match present {
    Presence::Present => {}
    Presence::Absent => return Ok(()),
  }

  let body = text(choices)?;
  let saved: Answers = serde_json::from_str(&body)?;
  answers.extend(
    saved
      .into_iter()
      .reject(|(key, _)| !DESKTOP.contains(&key.as_str())),
  );
  Ok(())
}

fn recommendations(user: &Account, facts: &Device) -> Result<Answers> {
  let mut answers = defaults(user)?;
  preserve(user, &mut answers)?;
  restore_choices(user, &mut answers)?;

  match (facts.lid, facts.battery) {
    (Presence::Absent, Presence::Absent) => {
      let _old = answers.insert(String::from("delay"), false);
    }
    _ => {}
  }

  Ok(answers)
}

fn save(user: &Account, answers: &Answers) -> Result<()> {
  let groups = DESKTOP
    .into_iter()
    .reject(|key| answers.get(*key) != Some(&true))
    .collect::<Vec<_>>();
  desktop::apply(user, &groups)?;
  let data = serde_json::to_vec_pretty(answers)?;
  let Ok(state) = user.setup_state();
  write(&state.join("choices.json"), &data, 0o600)
}

fn chosen(answers: &Answers, options: [&str; 3]) -> Result<Vec<String>, Never> {
  Ok(
    options
      .into_iter()
      .reject(|key| answers.get(*key) != Some(&true))
      .map(str::to_owned)
      .collect(),
  )
}

fn install(user: &Account, key: &str) -> Result<()> {
  match key {
    "login" => login::preview(user),
    "plumber" => {
      let Ok(mut sudo) = program(Program::Sudo);
      checked(sudo.args(["/usr/bin/systemctl", "enable", "inputplumber.service"]))
    }
    "freetube" => {
      let Ok(mut install) = flatpak::Installation::System.interactive_flathub_install(FREETUBE);
      checked(&mut install)
    }
    "pamac" => {
      let Ok(mut install) = system::applications::interactive_aur_install("pamac-aur");
      checked(&mut install)
    }
    _ => Err(Box::<dyn std::error::Error>::from("Unknown setup action")),
  }
}

fn run_group(user: &Account, answers: &Answers, key: &str) -> Result<()> {
  match key {
    "presets" => batch(user, answers, host::NAMES, |_, names| {
      admin("--apply-host", names)
    }),
    "browser" => batch(user, answers, ENGINES, install_engines),
    _ => match answers.get(key) {
      Some(true) => install(user, key),
      Some(false) | None => Ok(()),
    },
  }
}

fn batch(
  user: &Account,
  answers: &Answers,
  options: [&str; 3],
  run: fn(&Account, &[String]) -> Result<()>,
) -> Result<()> {
  let Ok(names) = chosen(answers, options);

  match names.as_slice() {
    [] => Ok(()),
    [_, ..] => run(user, &names),
  }
}

fn apply(user: &Account, answers: &Answers) -> Result<()> {
  save(user, answers)?;
  let mut failures = Vec::new();

  for key in [
    "login", "plumber", "freetube", "pamac", "presets", "browser",
  ] {
    match run_group(user, answers, key) {
      Ok(()) => {}
      Err(fault) => failures.push(format!("{key} — {fault}")),
    }
  }

  failures.is_empty().require(failures.join("\n"))?;
  println!("Reopen apps for desktop changes. Reboot for system changes.");
  Ok(())
}

fn guidance(key: &str, device: &Device) -> Result<(), Never> {
  match (key, device.ram, device.gamepad) {
    ("webkit", _, _) => {
      println!("\nChoose one or more engines. Nix may download or build large packages.");
      println!("This replaces your selection. Skip all three to keep the current engines.");
      println!("Other browsers stay installed.");
    }
    ("zram", 1..=8191, _) => println!("Less than 8 GiB of RAM. Compressed swap may help."),
    ("plumber", _, Presence::Present) => println!("Controller detected."),
    _ => {}
  }

  Ok(())
}

fn offer(key: &str, device: &Device) -> Result<Membership> {
  let Ok(allowed) = device.platform.offer((key, &device.manager));

  match (allowed, host::NAMES.contains(&key)) {
    (Membership::Included, true) => {
      let state = host::status(key)?;
      Ok(Membership::from(state.is_none()))
    }
    _ => Ok(allowed),
  }
}

fn ask(user: &Account, device: &Device) -> Result<Answers> {
  let suggested = recommendations(user, device)?;
  ask_choices(device, suggested)
}

fn ask_choices(device: &Device, suggested: Answers) -> Result<Answers> {
  let mut answers = Answers::new();
  println!("Review each change. Nothing is applied before final confirmation.");

  for (key, label) in ITEMS {
    let allowed = offer(key, device)?;

    match allowed {
      Membership::Included => {}
      Membership::Excluded => continue,
    }

    let Ok(()) = guidance(key, device);
    let response = confirm(label, Choice::from(suggested.get(key) == Some(&true)))?;
    let _old = answers.insert(key.to_owned(), response == Choice::Yes);
  }

  Ok(answers)
}

fn first_run(user: &Account, id: &str) -> Result<Choice> {
  let machine = id.trim();
  machine
    .as_bytes()
    .as_array::<32>()
    .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
    .require("Invalid machine ID")?;
  let Ok(state) = user.setup_state();
  let stamp = under(&state, format!("first-run-{machine}"))?;
  stamp_first_visit(&stamp)
}

fn stamp_first_visit(stamp: &Path) -> Result<Choice> {
  let found = existing(stamp)?;

  match found {
    Some(_stamp) => return Ok(Choice::No),
    None => {}
  }

  LocalFiles::run(console_core_atomic_writes::whole_in_new_file_with_folders(
    &stamp, b"",
  ))?;
  Ok(Choice::Yes)
}

fn review(user: &Account, visit: Visit) -> Result<Choice> {
  match visit {
    Visit::First => review_first_visit(user),
    Visit::Manual => Ok(Choice::Yes),
  }
}

fn review_first_visit(user: &Account) -> Result<Choice> {
  let id = text("/etc/machine-id")?;
  let offer = first_run(user, &id)?;

  match offer {
    Choice::Yes => {}
    Choice::No => return Ok(Choice::No),
  }

  confirm("Review the recommended settings now?", Choice::Yes)
}

fn approved(answers: &Answers) -> Result<Choice> {
  println!("\nSelected changes");

  for (key, label) in ITEMS {
    match answers.get(key) {
      Some(true) => {}
      Some(false) | None => continue,
    }

    println!("  + {label}");
  }

  confirm(
    "Save these choices and apply the selected changes?",
    Choice::No,
  )
}

pub(super) fn checklist(user: &Account, visit: Visit) -> Result<()> {
  let facts = status(user)?;
  let decision = review(user, visit)?;

  match decision {
    Choice::Yes => {}
    Choice::No => return Ok(()),
  }

  let answers = ask(user, &facts)?;
  submit(user, &answers)
}

fn submit(user: &Account, answers: &Answers) -> Result<()> {
  let response = approved(answers)?;

  match response {
    Choice::Yes => apply(user, answers),
    Choice::No => {
      println!("Cancelled. Nothing changed.");
      Ok(())
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn first_prompt_is_per_machine_and_leaves_settings_untouched() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let Ok(user) = crate::tests::user(&tree);
    check_visits(&user)?;
    let Ok(state) = user.setup_state();
    let Ok(choices) = file(&state.join("choices.json"));
    assert_eq!(choices, Presence::Absent);
    let entry = existing(&user.config)?;
    assert!(entry.is_none());
    Ok(())
  }

  fn check_visits(user: &Account) -> Result<()> {
    let id = "0123456789abcdef0123456789abcdef";
    let first = first_run(user, id)?;
    let next = first_run(user, id)?;
    let another = first_run(user, "abcdef0123456789abcdef0123456789")?;
    assert_eq!(
      (first, next, another),
      (Choice::Yes, Choice::No, Choice::Yes)
    );
    assert!(matches!(first_run(user, "../other"), Err(_invalid_id)));
    Ok(())
  }

  #[test]
  fn product_or_family_can_identify_a_handheld() {
    assert_eq!(
      Platform::identified(["Lenovo Legion GO", ""]),
      Ok(Platform::Handheld)
    );
    assert_eq!(
      Platform::identified(["83E1", "LEGION Go"]),
      Ok(Platform::Handheld)
    );
    assert_eq!(
      Platform::identified(["Legion", "Go"]),
      Ok(Platform::Desktop)
    );
    assert_eq!(Platform::identified(["", ""]), Ok(Platform::Desktop));
  }

  #[test]
  fn setup_policy_for_each_platform_and_manager() {
    for platform in [Platform::Handheld, Platform::Desktop] {
      for manager in ["sddm", "Console", "unknown"] {
        for (key, _) in ITEMS {
          let Ok(offered) = platform.offer((key, manager));
          let Ok(expected) = expected_offer(platform, (key, manager));
          assert_eq!(offered, expected, "{key} for {platform:?} with {manager}");
        }
      }
    }
  }

  fn expected_offer(device: Platform, inputs: (&str, &str)) -> Result<Membership, Never> {
    let (key, manager) = inputs;
    let restricted = ["login", "gtk", "qt", "terminal", "handlers"].contains(&key);
    let blocked = matches!((restricted, device), (true, Platform::Handheld));
    let unsupported = matches!((key, manager != "sddm"), ("login", true));
    Ok(Membership::from(matches!(
      (blocked, unsupported),
      (false, false)
    )))
  }

  #[test]
  fn engine_selection_is_a_nonempty_set_of_known_names() -> Result<()> {
    for names in [
      vec!["webkit"],
      vec!["servo"],
      vec!["chromium"],
      vec!["servo", "webkit"],
      vec!["chromium", "webkit"],
      vec!["servo", "chromium"],
      ENGINES.to_vec(),
    ] {
      let values = names
        .iter()
        .map(|name| name.to_string())
        .collect::<Vec<_>>();
      let argument = engine_argument(&values)?;

      for engine in ENGINES {
        assert_eq!(argument.contains(engine), names.contains(&engine));
      }
    }

    assert!(matches!(engine_argument(&[]), Err(_empty_engines)));
    assert!(matches!(
      engine_argument(&[String::from("other")]),
      Err(_invalid_engine)
    ));
    let single = engine_argument(&[String::from("servo"), String::from("servo")])?;
    assert_eq!(single, "[ \"servo\" ]");
    Ok(())
  }

  #[test]
  fn defaults_and_overrides_are_bounded_by_the_menu() -> Result<()> {
    let mut answers = Answers::new();
    settings(
      &mut answers,
      include_str!("../../../files/usr/local/share/console/setup/defaults.ini"),
    )?;
    assert_eq!(answers.len(), ITEMS.len());
    settings(&mut answers, "[browser]\nwebkit=yes\nservo=yes\n")?;
    let Ok(names) = chosen(&answers, ENGINES);
    assert_eq!(names, ["webkit", "servo"]);
    assert!(matches!(
      settings(&mut answers, "[host]\ncommand=run"),
      Err(_invalid_selection)
    ));
    Ok(())
  }
}
