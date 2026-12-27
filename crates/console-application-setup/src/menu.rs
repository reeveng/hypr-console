use super::*;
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
  require(
    !names.is_empty() && names.iter().all(|n| ENGINES.contains(&n.as_str())),
    "Choose one or more engines from webkit, servo and chromium",
  )?;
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
  let state = user.home.join(STATE);
  LocalFiles::run(fs::create_private_folders(&state))?;
  let link = state.join("browser-engines");
  require(
    existing(&link)?.is_none_or(|entry| entry.is_symlink()),
    "Review the existing browser engine directory",
  )?;
  let Ok(mut build) =
    console_package_manager::user::build_browser_engines(&user.release, &selection, &link);
  checked(&mut build)?;
  println!("Installed {selection}. Restart Console Browser to use these engines.");
  Ok(())
}

pub(super) struct Device {
  handheld: bool,
  battery: bool,
  lid: bool,
  manager: String,
  ram: u64,
  gamepad: bool,
}

fn probe(path: impl AsRef<Path>) -> String {
  match text(path) {
    Ok(value) => value.trim().to_owned(),
    Err(_unavailable) => String::new(),
  }
}

pub(super) fn handheld() -> bool {
  ["product_name", "product_family"].iter().any(|key| {
    probe(Path::new("/sys/class/dmi/id").join(key))
      .to_lowercase()
      .contains("legion go")
  })
}

fn detected(folder: &str, mut predicate: impl FnMut(&Path) -> bool) -> bool {
  paths(Path::new(folder)).is_ok_and(|entries| entries.iter().any(|path| predicate(path)))
}

fn device() -> Result<Device> {
  let memory = probe("/proc/meminfo");
  let ram = memory
    .lines()
    .find_map(|line| line.strip_prefix("MemTotal:"))
    .and_then(|line| line.split_whitespace().next())
    .and_then(|size| size.parse::<u64>().ok())
    .map_or(0, |kb| kb >> 10);
  Ok(Device {
    handheld: handheld(),
    ram,
    manager: login::manager()?,
    gamepad: detected("/sys/class/input", |p| {
      p.file_name()
        .is_some_and(|s| s.as_encoded_bytes().starts_with(b"js"))
    }),
    lid: detected("/proc/acpi/button/lid", |p| file(&p.join("state"))),
    battery: detected("/sys/class/power_supply", |p| {
      probe(p.join("type")) == "Battery"
    }),
  })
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
    let mut missing = Vec::new();
    for name in contents(user, section)? {
      let present = match section {
        "build" => LocalFiles::run(fs::metadata(Path::new("/usr/local/bin").join(&name)))
          .is_ok_and(|meta| meta.mode() & 0o111 != 0),
        "files" if name.starts_with("/usr/share/applications/") => file(Path::new(&name)),
        "services" => {
          let unit = Path::new("/etc/systemd/user").join(&name);
          file(&unit)
            && current(
              &user
                .home
                .join(".config/systemd/user/console.target.wants")
                .join(&name),
            )? == Entry::Link(unit)
        }
        _ => continue,
      };
      match present {
        false => missing.push(name),
        true => {}
      }
    }
    println!(
      "{section} — {} missing {}",
      missing.len(),
      missing.join(" ")
    );
  }
  for group in DESKTOP {
    match desktop::pending(user, group) {
      Ok(count) => println!("{group} — {count} pending"),
      Err(error) => println!("{group} — review {error}"),
    }
  }
  Ok(())
}

pub(super) fn status(user: &Account) -> Result<Device> {
  let facts = device()?;
  let model = probe("/sys/class/dmi/id/product_family");
  let model = match model.is_empty() {
    true => probe("/sys/class/dmi/id/product_name"),
    false => model,
  };
  println!(
    "Console Setup {} ({model})",
    probe(user.release.join(".git/console-release"))
  );
  println!(
    "Memory {} MiB, battery {}, lid {}, gamepad {}",
    facts.ram, facts.battery, facts.lid, facts.gamepad
  );
  println!(
    "Login {}. Saved pattern {}",
    facts.manager,
    file(&user.config().join(PATTERN))
  );
  for path in paths(Path::new("/sys/class/drm"))? {
    match probe(path.join("status")).as_str() {
      "connected" => println!(
        "Display {} {}",
        path.display(),
        probe(path.join("modes"))
          .lines()
          .next()
          .map_or("unknown", |m| m)
      ),
      _ => {}
    }
  }
  report(user)?;
  for name in host::NAMES {
    let state = host::status(name)?;
    println!("{name} — {}", state.as_deref().map_or("available", |s| s));
  }
  let disk = probe("/proc/swaps")
    .lines()
    .skip(1)
    .any(|line| !line.starts_with("/dev/zram"));
  println!(
    "Active disk swap {disk}. USB autosuspend delay {} s",
    probe("/sys/module/usbcore/parameters/autosuspend")
  );
  println!(
    "Console power key {}. External reader override {}",
    file(Path::new("/etc/systemd/user/console-power-key.service")),
    file(Path::new("/etc/console-auth/external-reader"))
  );
  println!(
    "InputPlumber enabled {}. Pamac installed {}. FreeTube installed {}",
    detected("/etc/systemd/system", |p| file(
      &p.join("inputplumber.service")
    )),
    file(Path::new("/usr/bin/pamac-manager")),
    file(Path::new("/usr/bin/freetube"))
      || [
        PathBuf::from("/var/lib/flatpak"),
        user.home.join(".local/share/flatpak")
      ]
      .iter()
      .any(
        |base| existing(&base.join("app").join(FREETUBE).join("current"))
          .is_ok_and(|m| m.is_some())
      )
  );
  for engine in ENGINES {
    let binary = user
      .home
      .join(STATE)
      .join("browser-engines/bin")
      .join(format!("console-browser-renderer-{engine}"));
    println!("{engine} selected through Nix {}", file(&binary));
  }
  println!("Restore with --undo, --restore-login or --restore-host NAME.");
  Ok(facts)
}

fn settings(answers: &mut Answers, body: &str) -> Result<()> {
  let mut section = None;
  for row in body.lines().map(str::trim) {
    let Ok(group) = ini::heading(row);
    match group {
      Some(name) => {
        section = Some(name);
        continue;
      }
      None if row.is_empty() || row.starts_with(['#', ';']) => continue,
      None => {}
    }
    let (name, value) = row.split_once('=').ok_or("Malformed setup preference")?;
    let key = name.trim();
    let expected = match key {
      _ if DESKTOP.contains(&key) => "desktop",
      _ if ENGINES.contains(&key) => "browser",
      _ if ITEMS.iter().any(|(id, _)| *id == key) => "host",
      _ => return Err(format!("Unknown preference {key}").into()),
    };
    require(
      section == Some(expected),
      format!("Expected {key} under [{expected}]"),
    )?;
    let enabled = match value.trim().to_ascii_lowercase().as_str() {
      "1" | "yes" | "true" | "on" => true,
      "0" | "no" | "false" | "off" => false,
      _ => return Err(format!("Expected yes or no for {key}").into()),
    };
    answers.insert(key.to_owned(), enabled);
  }
  Ok(())
}

fn recommendations(user: &Account, facts: &Device) -> Result<Answers> {
  let mut defaults = Answers::new();
  settings(
    &mut defaults,
    include_str!("../../../files/usr/local/share/console/setup/defaults.ini"),
  )?;
  for path in [
    PathBuf::from("/usr/local/share/console/setup/defaults.ini"),
    PathBuf::from("/etc/console-setup.ini"),
    user.config().join("setup.ini"),
  ] {
    settings(&mut defaults, &optional(path)?)?;
  }
  for (key, name) in [
    ("gtk", ".config/gtk-3.0/gtk.css"),
    ("qt", ".config/kdeglobals"),
    ("terminal", ".config/alacritty/alacritty.toml"),
    ("handlers", ".config/mimeapps.list"),
  ] {
    match file(&user.home.join(name)) {
      true => {
        defaults.insert(key.to_owned(), false);
      }
      false => {}
    }
  }
  let terminals = optional(user.home.join(".config/xdg-terminals.list"))?;
  match !terminals.is_empty() && !terminals.contains("Alacritty.desktop") {
    true => {
      defaults.insert("terminal".into(), false);
    }
    false => {}
  }
  let choices = user.home.join(STATE).join("choices.json");
  match file(&choices) {
    true => {
      let saved: Answers = serde_json::from_str(&text(choices)?)?;
      for (key, enabled) in saved {
        match DESKTOP.contains(&key.as_str()) {
          true => {
            defaults.insert(key, enabled);
          }
          false => {}
        }
      }
    }
    false => {}
  }
  match facts.lid || facts.battery {
    false => {
      defaults.insert("delay".into(), false);
    }
    true => {}
  }
  Ok(defaults)
}

fn selected(answers: &Answers, key: &str) -> bool {
  answers.get(key) == Some(&true)
}

fn apply(user: &Account, answers: &Answers) -> Result<()> {
  let desktop = DESKTOP
    .into_iter()
    .reject(|key| !selected(answers, key))
    .collect::<Vec<_>>();
  desktop::apply(user, &desktop)?;
  write(
    &user.home.join(STATE).join("choices.json"),
    &serde_json::to_vec_pretty(answers)?,
    0o600,
  )?;
  let mut failures = Vec::new();
  for key in [
    "login", "plumber", "freetube", "pamac", "presets", "browser",
  ] {
    let result = match key {
      "presets" | "browser" => {
        let group = match key {
          "presets" => host::NAMES,
          _ => ENGINES,
        };
        let names = group
          .into_iter()
          .reject(|name| !selected(answers, name))
          .map(str::to_owned)
          .collect::<Vec<_>>();
        match (names.is_empty(), key) {
          (true, _) => continue,
          (false, "presets") => admin("--apply-host", &names),
          (false, _) => install_engines(user, &names),
        }
      }
      _ if !selected(answers, key) => continue,
      "login" => login::preview(user),
      "plumber" => checked(program(Program::Sudo).args([
        "/usr/bin/systemctl",
        "enable",
        "inputplumber.service",
      ])),
      "freetube" => {
        let Ok(mut install) =
          flatpak::Installation::System.interactive_install("flathub", FREETUBE);
        checked(&mut install)
      }
      "pamac" => {
        let Ok(mut install) = system::applications::interactive_aur_install("pamac-aur");
        checked(&mut install)
      }
      _ => return Err("Unknown setup action".into()),
    };
    match result {
      Ok(()) => {}
      Err(fault) => failures.push(format!("{key} — {fault}")),
    }
  }
  require(failures.is_empty(), failures.join("\n"))?;
  println!("Reopen apps for desktop changes. Reboot for system changes.");
  Ok(())
}

fn ask(user: &Account, device: &Device) -> Result<Answers> {
  let suggested = recommendations(user, device)?;
  let mut answers = Answers::new();
  println!("Review each change. Nothing is applied before final confirmation.");
  for (key, label) in ITEMS {
    match key {
      "login" if device.manager != "sddm" => continue,
      "login" | "gtk" | "qt" | "terminal" | "handlers" if device.handheld => continue,
      "webkit" => {
        println!("\nChoose one or more engines. Nix may download or build large packages.");
        println!("This replaces your selection. Skip all three to keep the current engines.");
        println!("Other browsers stay installed.");
      }
      "zram" if (1..8192).contains(&device.ram) => {
        println!("Less than 8 GiB of RAM. Compressed swap may help.")
      }
      "plumber" if device.gamepad => println!("Controller detected."),
      _ => {}
    }
    match host::NAMES.contains(&key) && host::status(key)?.is_some() {
      true => continue,
      false => {}
    }
    answers.insert(key.to_owned(), confirm(label, selected(&suggested, key))?);
  }
  Ok(answers)
}

fn first_run(user: &Account, id: &str) -> Result<bool> {
  let machine = id.trim();
  require(
    machine.len() == 32 && machine.bytes().all(|c| c.is_ascii_hexdigit()),
    "Invalid machine ID",
  )?;
  let stamp = user.home.join(STATE).join(format!("first-run-{machine}"));
  match existing(&stamp)? {
    Some(_) => Ok(false),
    None => {
      LocalFiles::run(console_core_atomic_writes::whole_in_new_file_with_folders(
        &stamp, b"",
      ))?;
      Ok(true)
    }
  }
}

pub(super) fn checklist(user: &Account, first: bool) -> Result<()> {
  let facts = status(user)?;
  match first && !first_run(user, &text("/etc/machine-id")?)? {
    true => return Ok(()),
    false => {}
  }
  match first && !confirm("Review the recommended settings now?", true)? {
    true => return Ok(()),
    false => {}
  }
  let answers = ask(user, &facts)?;
  println!("\nSelected changes");
  for (key, label) in ITEMS {
    match selected(&answers, key) {
      true => println!("  + {label}"),
      false => {}
    }
  }
  match confirm("Save these choices and apply the selected changes?", false)? {
    true => apply(user, &answers),
    false => {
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
    let user = crate::tests::user(&tree);
    let id = "0123456789abcdef0123456789abcdef";
    assert!(first_run(&user, id)?);
    assert!(!first_run(&user, id)?);
    assert!(first_run(&user, "abcdef0123456789abcdef0123456789")?);
    assert!(first_run(&user, "../other").is_err());
    assert!(!file(&user.home.join(STATE).join("choices.json")));
    assert!(existing(&user.config())?.is_none());
    Ok(())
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
    assert!(engine_argument(&[]).is_err());
    assert!(engine_argument(&["other".into()]).is_err());
    assert_eq!(
      engine_argument(&["servo".into(), "servo".into()])?,
      "[ \"servo\" ]"
    );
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
    assert!(
      selected(&answers, "servo")
        && selected(&answers, "webkit")
        && !selected(&answers, "chromium")
    );
    assert!(settings(&mut answers, "[host]\ncommand=run").is_err());
    Ok(())
  }
}
