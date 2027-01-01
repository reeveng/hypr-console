use super::*;
use console_core_schema::Codec;
use console_device_locations::Base;
pub(super) use console_device_preferences::setup::Platform;
use console_device_preferences::setup::{self, Answers, Category, Defaults, Item, Saved};
use console_manifest_records::machines;
use console_package_manager::{flatpak, system};

const FREETUBE: &str = "io.freetubeapp.FreeTube";

fn keys(category: Category) -> Result<impl Iterator<Item = &'static str>, Never> {
  let Ok(items) = Item::in_category(category);
  Ok(items.map(|item| {
    let Ok(key) = item.key();
    key
  }))
}

fn engine_argument(names: &[String]) -> Result<String> {
  let Ok(engines) = keys(Category::Browser);
  let engines = engines.collect::<Vec<_>>();
  names
    .first()
    .is_some_and(|_| names.iter().all(|n| engines.contains(&n.as_str())))
    .require("Choose one or more engines from webkit, servo and chromium")?;
  let chosen = engines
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

// The privileged login path repeats this check with the same built-in table.
// Neither the user's release path nor their saved choices supply a platform.
pub(super) fn platform() -> Result<Platform> {
  let Ok(names) = machines::called(Path::new(machines::FIRMWARE));
  identified(machines::SHIPPED, &names)
}

fn identified(table: &str, names: &[String]) -> Result<Platform> {
  let rows = machines::Profiles.decode(table)?;
  let selected = machines::identify(&rows, names)?;
  Ok(match selected {
    None => Platform::Desktop,
    Some(machine) => match machine.platform {
      Some(machines::Platform::Desktop) => Platform::Desktop,
      Some(machines::Platform::Handheld) => Platform::Handheld,
      None => return Err(format!("Missing setup platform for [{}]", machine.named).into()),
    },
  })
}

pub(super) fn apply_desktop(user: &Account) -> Result<()> {
  let target = platform()?;
  let Ok(items) = Item::in_category(Category::Desktop);
  let groups = items
    .reject(|item| item.offered(target, "") == Ok(Membership::Excluded))
    .map(|item| {
      let Ok(key) = item.key();
      key
    })
    .collect::<Vec<_>>();
  desktop::apply(user, &groups)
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
  let platform = platform()?;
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
  let Ok(groups) = keys(Category::Desktop);
  for group in groups {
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
  let Ok(presets) = host::items();
  for item in presets {
    let Ok(name) = item.key();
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

  let Ok(engines) = keys(Category::Browser);
  for engine in engines {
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
  println!("Detected setup profile: {:?}", facts.platform);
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

fn defaults(user: &Account) -> Result<Answers> {
  let mut answers = Defaults.decode(setup::SHIPPED)?;

  for path in [
    PathBuf::from("/usr/local/share/console/setup/defaults.ini"),
    PathBuf::from("/etc/console-setup.ini"),
    user.config.join("setup.ini"),
  ] {
    let body = optional(path)?;
    let layer = Defaults.decode(&body)?;
    answers.extend(layer);
  }

  Ok(answers)
}

fn preserve(user: &Account, answers: &mut Answers) -> Result<()> {
  let Ok(config) = Base::Configuration.under(&user.home);

  for (key, name) in [
    (Item::Gtk, "gtk-3.0/gtk.css"),
    (Item::Qt, "kdeglobals"),
    (Item::Terminal, "alacritty/alacritty.toml"),
    (Item::Handlers, "mimeapps.list"),
  ] {
    let path = under(&config, name)?;
    let Ok(present) = file(&path);

    match present {
      Presence::Present => {}
      Presence::Absent => continue,
    }

    let _old = answers.insert(key, false);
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

  let _old = answers.insert(Item::Terminal, false);
  Ok(())
}

fn restore_choices(user: &Account, answers: &mut Answers) -> Result<()> {
  let Ok(state) = user.setup_state();
  let choices = state.join(setup::FILE);
  let Ok(present) = file(&choices);

  match present {
    Presence::Present => {}
    Presence::Absent => return Ok(()),
  }

  let body = text(choices)?;
  let raw = serde_json::from_str(&body)?;
  let saved = Saved.decode(&raw)?;
  answers.extend(
    saved
      .into_iter()
      .reject(|(key, _)| key.category() != Ok(Category::Desktop)),
  );
  Ok(())
}

fn recommendations(user: &Account, facts: &Device) -> Result<Answers> {
  let mut answers = defaults(user)?;
  preserve(user, &mut answers)?;
  restore_choices(user, &mut answers)?;

  match (facts.lid, facts.battery) {
    (Presence::Absent, Presence::Absent) => {
      let _old = answers.insert(Item::Delay, false);
    }
    _ => {}
  }

  Ok(answers)
}

fn save(user: &Account, answers: &Answers) -> Result<()> {
  let saved = Saved.encode(answers)?;
  let data = serde_json::to_vec_pretty(&saved)?;
  let Ok(groups) = keys(Category::Desktop);
  let groups = groups
    .reject(|key| saved.get(*key) != Some(&true))
    .collect::<Vec<_>>();
  desktop::apply(user, &groups)?;
  let Ok(state) = user.setup_state();
  write(&state.join(setup::FILE), &data, 0o600)
}

fn chosen(
  answers: &Answers,
  options: impl IntoIterator<Item = Item>,
) -> Result<Vec<String>, Never> {
  Ok(
    options
      .into_iter()
      .reject(|item| answers.get(item) != Some(&true))
      .map(|item| {
        let Ok(key) = item.key();
        key.to_owned()
      })
      .collect(),
  )
}

fn install(user: &Account, key: Item) -> Result<()> {
  match key {
    Item::Login => login::preview(user),
    Item::InputPlumber => {
      let Ok(mut sudo) = program(Program::Sudo);
      checked(sudo.args(["/usr/bin/systemctl", "enable", "inputplumber.service"]))
    }
    Item::FreeTube => {
      let Ok(mut install) = flatpak::Installation::System.interactive_flathub_install(FREETUBE);
      checked(&mut install)
    }
    Item::Pamac => {
      let Ok(mut install) = system::applications::interactive_aur_install("pamac-aur");
      checked(&mut install)
    }
    _ => Err(Box::<dyn std::error::Error>::from("Unknown setup action")),
  }
}

fn batch(
  user: &Account,
  answers: &Answers,
  options: impl IntoIterator<Item = Item>,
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

  for item in [Item::Login, Item::InputPlumber, Item::FreeTube, Item::Pamac] {
    match answers.get(&item) {
      Some(true) => {}
      Some(false) | None => continue,
    }
    let Ok(key) = item.key();
    match install(user, item) {
      Ok(()) => {}
      Err(fault) => failures.push(format!("{key} — {fault}")),
    }
  }

  let Ok(presets) = host::items();
  match batch(user, answers, presets, |_, names| {
    admin("--apply-host", names)
  }) {
    Ok(()) => {}
    Err(fault) => failures.push(format!("presets — {fault}")),
  }
  let Ok(engines) = Item::in_category(Category::Browser);
  match batch(user, answers, engines, install_engines) {
    Ok(()) => {}
    Err(fault) => failures.push(format!("browser — {fault}")),
  }

  failures.is_empty().require(failures.join("\n"))?;
  println!("Reopen apps for desktop changes. Reboot for system changes.");
  Ok(())
}

fn guidance(key: Item, device: &Device) -> Result<(), Never> {
  match (key, device.ram, device.gamepad) {
    (Item::WebKit, _, _) => {
      println!("\nChoose one or more engines. Nix may download or build large packages.");
      println!("This replaces your selection. Skip all three to keep the current engines.");
      println!("Other browsers stay installed.");
    }
    (Item::Zram, 1..=8191, _) => println!("Less than 8 GiB of RAM. Compressed swap may help."),
    (Item::InputPlumber, _, Presence::Present) => println!("Controller detected."),
    _ => {}
  }

  Ok(())
}

fn offer(key: Item, device: &Device) -> Result<Membership> {
  let Ok(allowed) = key.offered(device.platform, &device.manager);

  let Ok(presets) = host::items();
  match (allowed, presets.contains(&key)) {
    (Membership::Included, true) => {
      let Ok(name) = key.key();
      let state = host::status(name)?;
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

  for &key in Item::VARIANTS {
    let allowed = offer(key, device)?;

    match allowed {
      Membership::Included => {}
      Membership::Excluded => continue,
    }

    let Ok(()) = guidance(key, device);
    let Ok(label) = host::review_label(key);
    let response = confirm(&label, Choice::from(suggested.get(&key) == Some(&true)))?;
    let _old = answers.insert(key, response == Choice::Yes);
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

  LocalFiles::run(
    console_operating_system_atomic_writes::whole_in_new_file_with_folders(&stamp, b""),
  )?;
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

  for &key in Item::VARIANTS {
    match answers.get(&key) {
      Some(true) => {}
      Some(false) | None => continue,
    }

    let Ok(label) = host::review_label(key);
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
    let Ok(choices) = file(&state.join(setup::FILE));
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
  fn product_or_family_can_identify_a_handheld() -> Result<()> {
    for (product, family, expected) in [
      ("Lenovo Legion GO", "", Platform::Handheld),
      ("83E1", "LEGION Go", Platform::Handheld),
      ("Legion", "Go", Platform::Desktop),
      ("", "", Platform::Desktop),
    ] {
      let actual = identified(machines::SHIPPED, &[product.to_owned(), family.to_owned()])?;
      assert_eq!(actual, expected);
    }
    Ok(())
  }

  #[test]
  fn only_an_unambiguous_declared_platform_can_offer_profile_options() -> Result<()> {
    let handheld = "[pad]\nmatches = example\nplatform = handheld\n";
    let desktop = "[tower]\nmatches = tower\nplatform = desktop\n";
    let names = ["Example Tower".to_owned()];
    let profile = identified(handheld, &names)?;
    let Ok(login) = Item::Login.offered(profile, "sddm");
    let Ok(services) = Item::Services.offered(profile, "sddm");
    assert_eq!(
      (login, services),
      (Membership::Excluded, Membership::Included)
    );
    let tower = identified(desktop, &names)?;
    assert_eq!(tower, Platform::Desktop);
    assert!(identified(&format!("{desktop}{handheld}"), &names).is_err());
    assert!(identified("[pad]\nmatches = example\n", &names).is_err());
    Ok(())
  }

  #[test]
  fn restored_answers_cannot_enable_desktop_only_options_on_a_handheld() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let Ok(user) = crate::tests::user(&tree);
    let Ok(state) = user.setup_state();
    let choices = state.join(setup::FILE);
    write(&choices, br#"{"gtk":true,"login":true}"#, 0o600)?;
    let mut suggested = Answers::new();
    restore_choices(&user, &mut suggested)?;
    assert_eq!(suggested.get(&Item::Gtk), Some(&true));
    assert_eq!(suggested.get(&Item::Login), None);
    let device = Device {
      platform: identified(machines::SHIPPED, &["Legion Go".to_owned()])?,
      manager: "sddm".to_owned(),
      battery: Presence::Present,
      lid: Presence::Absent,
      ram: 8192,
      gamepad: Presence::Present,
    };
    for item in [Item::Gtk, Item::Login] {
      let allowed = offer(item, &device)?;
      assert_eq!(allowed, Membership::Excluded);
    }
    write(&choices, br#"{"platform":true}"#, 0o600)?;
    assert!(restore_choices(&user, &mut suggested).is_err());
    Ok(())
  }

  #[test]
  fn setup_policy_for_each_platform_and_manager() {
    for platform in [Platform::Handheld, Platform::Desktop] {
      for manager in ["sddm", "Console", "unknown"] {
        for item in Item::VARIANTS {
          let Ok(key) = item.key();
          let Ok(offered) = item.offered(platform, manager);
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
    let Ok(engines) = keys(Category::Browser);
    let engines = engines.collect::<Vec<_>>();
    for names in [
      vec!["webkit"],
      vec!["servo"],
      vec!["chromium"],
      vec!["servo", "webkit"],
      vec!["chromium", "webkit"],
      vec!["servo", "chromium"],
      engines.clone(),
    ] {
      let values = names
        .iter()
        .map(|name| name.to_string())
        .collect::<Vec<_>>();
      let argument = engine_argument(&values)?;

      for engine in &engines {
        assert_eq!(argument.contains(*engine), names.contains(engine));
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
  fn saved_answers_only_suggest_desktop_choices() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let Ok(user) = crate::tests::user(&tree);
    let Ok(state) = user.setup_state();
    let path = state.join(setup::FILE);
    let mut defaults = Defaults.decode(setup::SHIPPED)?;
    write(&path, br#"{"gtk":false,"login":true,"servo":true}"#, 0o600)?;
    restore_choices(&user, &mut defaults)?;
    assert_eq!(defaults.get(&Item::Gtk), Some(&false));
    assert_eq!(defaults.get(&Item::Login), Some(&false));
    assert_eq!(defaults.get(&Item::Servo), Some(&false));
    let before = defaults.clone();
    for invalid in [r#"{"gtk":true,"bad":false}"#, r#"{"gtk":"yes"}"#] {
      write(&path, invalid.as_bytes(), 0o600)?;
      assert!(restore_choices(&user, &mut defaults).is_err());
      assert_eq!(defaults, before);
    }
    Ok(())
  }

  #[test]
  fn defaults_and_overrides_are_bounded_by_the_menu() -> Result<()> {
    let mut answers = Defaults.decode(setup::SHIPPED)?;
    assert_eq!(answers.len(), Item::VARIANTS.len());
    let layer = Defaults.decode("[browser]\nwebkit=yes\nservo=yes\n")?;
    answers.extend(layer);
    let Ok(items) = Item::in_category(Category::Browser);
    let Ok(names) = chosen(&answers, items);
    assert_eq!(names, ["webkit", "servo"]);
    assert!(matches!(
      Defaults.decode("[host]\ncommand=run"),
      Err(_invalid_selection)
    ));
    Ok(())
  }
}
