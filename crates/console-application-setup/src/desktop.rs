//! Keep the marked KDE palette together when sorting and merging INI sections.

use super::*;
use console_device_locations::{APPLICATIONS, Base};
use serde_json::{Value, json};

type Plan = BTreeMap<String, Entry>;
type Settings = BTreeMap<String, BTreeMap<String, String>>;

fn setting(settings: &mut Settings, group: Option<&str>, row: &str) -> Result<()> {
  let section = group.ok_or("Missing settings section")?;
  let (key, value) = row
    .split_once('=')
    .ok_or("Unable to preserve a settings line")?;
  let _old = settings
    .entry(section.to_owned())
    .or_default()
    .insert(key.trim().to_owned(), value.trim().to_owned());
  Ok(())
}

fn merge(settings: &mut Settings, source: &str) -> Result<()> {
  let mut group = None;

  for row in source
    .lines()
    .map(str::trim)
    .reject(|row| matches!(row.as_bytes(), [] | [b'#' | b';', ..]))
  {
    let Ok(heading) = console_core_initialization_files::heading(row);

    match heading {
      Some(section) => group = Some(section),
      None => setting(settings, group, row)?,
    }
  }

  Ok(())
}

fn render(settings: Settings) -> Result<Entry, Never> {
  let Ok(text) = settings_text(settings);
  Ok(Entry::from(text))
}

fn settings_text(settings: Settings) -> Result<String, Never> {
  let mut text = String::new();

  for (group, values) in settings {
    text.push_str(&format!("[{group}]\n"));

    for (key, value) in values {
      text.push_str(&format!("{key}={value}\n"));
    }

    text.push('\n');
  }

  Ok(text)
}

fn source(user: &Account, name: &str) -> Result<String> {
  let path = under(&user.release.join("files/home/@user@"), name)?;
  let body = text(path)?;
  Ok(body.replace("@user@", &user.name))
}

fn existing_settings(user: &Account, name: &str) -> Result<Settings> {
  let path = user_path(&user.home, name)?;
  let old = optional(path)?;
  let mut settings = Settings::new();
  merge(&mut settings, &old)?;
  Ok(settings)
}

fn gtk(user: &Account, result: &mut Plan) -> Result<()> {
  for version in ["3.0", "4.0"] {
    let css = format!(".config/gtk-{version}/gtk.css");
    let content = source(user, &css)?;
    let _previous = result.insert(css, Entry::from(content));
    let name = format!(".config/gtk-{version}/settings.ini");
    let mut settings = existing_settings(user, &name)?;
    let shipped = source(user, &name)?;
    merge(&mut settings, &shipped)?;
    let Ok(()) = gtk_defaults(&mut settings);
    let Ok(entry) = render(settings);
    let _settings = result.insert(name, entry);
  }

  Ok(())
}

fn gtk_defaults(settings: &mut Settings) -> Result<(), Never> {
  let section = settings.entry(String::from("Settings")).or_default();

  for (key, value) in [
    ("gtk-font-name", "Noto Sans, 10"),
    ("gtk-cursor-theme-name", "breeze_cursors"),
    ("gtk-cursor-theme-size", "24"),
    ("gtk-theme-name", "Adwaita"),
  ] {
    let _old = section.insert(key.to_owned(), value.to_owned());
  }

  let _removed = section.remove("gtk-xft-dpi");
  let _removed = section.remove("gtk-modules");

  Ok(())
}

fn qt(user: &Account, result: &mut Plan) -> Result<()> {
  let name = ".config/kdeglobals";
  let mut settings = existing_settings(user, name)?;
  let dialog = "KFileDialog Settings";
  let previous = settings.remove(dialog);
  let shipped = source(user, name)?;
  merge(&mut settings, &shipped)?;
  settings
    .entry(String::from(dialog))
    .or_default()
    .extend(previous.into_iter().flatten());
  fonts(&mut settings)?;
  let Ok(()) = icons(&mut settings);
  let item = qt_entry(settings, &shipped)?;
  let _old = result.insert(String::from(name), item);
  Ok(())
}

fn qt_entry(mut settings: Settings, shipped: &str) -> Result<Entry> {
  let begin = "# console-palette:begin";
  let end = "# console-palette:end";
  let (_, tail) = shipped
    .split_once(begin)
    .ok_or("Missing KDE palette start")?;
  let (body, _) = tail.split_once(end).ok_or("Missing KDE palette end")?;
  let mut managed = Settings::new();
  merge(&mut managed, body)?;

  for (group, colors) in managed {
    let section = settings.get_mut(&group).ok_or("Missing KDE color group")?;
    section.retain(|key, _| !colors.contains_key(key));
  }

  settings.retain(|_, group| !group.is_empty());
  let Ok(text) = settings_text(settings);
  Ok(Entry::from(format!("{text}{begin}{body}{end}\n")))
}

fn fonts(settings: &mut Settings) -> Result<()> {
  let general = settings.get_mut("General").ok_or("Missing KDE defaults")?;

  for key in [
    "font",
    "menuFont",
    "toolBarFont",
    "smallestReadableFont",
    "fixed",
  ] {
    let value = general.get_mut(key).ok_or("Missing font")?;
    *value = {
      let checked_value = font((key, value))?;
      checked_value
    };
  }

  Ok(())
}

fn font((key, value): (&str, &str)) -> Result<String> {
  let mut parts = value.split(',');
  let original = parts.next().ok_or("Missing font family")?;
  let (family, size) = match key {
    "fixed" => ("monospace", "10"),
    "smallestReadableFont" => (original, "9"),
    _ => (original, "10"),
  };
  parts.next().ok_or("Missing font size")?;
  Ok(
    [family, size]
      .into_iter()
      .chain(parts)
      .collect::<Vec<_>>()
      .join(","),
  )
}

fn icons(settings: &mut Settings) -> Result<(), Never> {
  for (group, size) in [
    ("SmallIcons", "16"),
    ("ToolbarIcons", "22"),
    ("MainToolbarIcons", "22"),
  ] {
    let _old = settings
      .entry(String::from(group))
      .or_default()
      .insert(String::from("Size"), String::from(size));
  }

  Ok(())
}

fn font_block((previous, template): (&str, &str)) -> Result<String> {
  let (_, tail) = previous.split_once("[font]").ok_or("Missing font")?;
  let font = tail.split("\n[").next().ok_or("Missing font block")?;
  let (before, _) = template
    .split_once("[font]")
    .ok_or("Missing terminal font")?;
  let (_, after) = template
    .split_once("[colors]")
    .ok_or("Missing terminal colors")?;
  Ok(format!(
    "{before}[font]\n{}\n\n[colors]{after}",
    font.trim()
  ))
}

fn terminal_settings(user: &Account, old: &str) -> Result<String> {
  let shipped = source(user, ".config/alacritty/alacritty.toml")?;
  let template = shipped.replace("working_directory = \"None\"\n", "");
  let settings = match Presence::from(old.contains("[font]")) {
    Presence::Present => font_block((old, &template))?,
    Presence::Absent => template.replace("size = 12.0", "size = 10.0"),
  };
  shortcuts(old, settings)
}

fn shortcuts(old: &str, mut settings: String) -> Result<String> {
  let parsed: toml::Table = toml::from_str(old).map_err(|error| error.to_string())?;
  let bindings = old
    .lines()
    .reject(|line| {
      ["{ key = \"Insert\"", "{ key = \"Return\""]
        .into_iter()
        .all(|prefix| !line.starts_with(prefix))
    })
    .collect::<Vec<_>>()
    .join("\n");
  let start = "[keyboard]\nbindings = [";
  settings = settings.replace(start, &format!("{start}\n{bindings}"));

  match parsed
    .get("terminal")
    .and_then(|v| v.get("osc52"))
    .and_then(toml::Value::as_str)
  {
    Some("CopyPaste") => settings.push_str("\n[terminal]\nosc52 = \"CopyPaste\"\n"),
    Some(_) | None => {}
  }

  let _: toml::Table = toml::from_str(&settings).map_err(|error| error.to_string())?;

  Ok(settings)
}

fn terminal(user: &Account, result: &mut Plan) -> Result<()> {
  let name = ".config/alacritty/alacritty.toml";
  let Ok(config) = Base::Configuration.under(&user.home);
  let old = optional(config.join("alacritty/alacritty.toml"))?;
  let settings = terminal_settings(user, &old)?;
  let _old = result.insert(String::from(name), Entry::from(settings));
  let _terminals = result.insert(
    String::from(".config/xdg-terminals.list"),
    Entry::from(String::from(
      "# Console's default for terminal-based applications.\nAlacritty.desktop\n",
    )),
  );
  Ok(())
}

fn units(user: &Account, plan: &mut Plan) -> Result<()> {
  let services = contents(user, "services")?;

  for name in services {
    let unit = service_unit(&name)?;
    let body = text(&unit)?;
    body
      .contains("WantedBy=console.target")
      .require(format!("Review unit {name}"))?;
    let _previous = plan.insert(
      format!(".config/systemd/user/console.target.wants/{name}"),
      Entry::Link(unit),
    );
  }

  Ok(())
}

pub(super) fn service_unit(name: &str) -> Result<PathBuf> {
  (!name.contains('/')).require("Invalid service name")?;
  under(Path::new("/etc/systemd/user"), name)
}

fn services(user: &Account, plan: &mut Plan) -> Result<()> {
  units(user, plan)?;
  let masks = contents(user, "masked")?;

  for name in masks {
    (name == "mako.service").require("Review notification mask")?;
    let _old = plan.insert(
      format!(".config/systemd/user/{name}"),
      Entry::Link(PathBuf::from("/dev/null")),
    );
  }

  old_services(user, plan)
}

fn old_services(user: &Account, plan: &mut Plan) -> Result<()> {
  let old = ".config/systemd/user/default.target.wants/syncthing.service";
  let path = user_path(&user.home, old)?;
  let item = current(&path)?;

  match item {
    Entry::Link(_) => {
      let _old = plan.insert(String::from(old), Entry::Absent);
    }
    Entry::Data(_) | Entry::Absent => {}
  }

  old_equalizer(user, plan)
}

fn old_equalizer(user: &Account, plan: &mut Plan) -> Result<()> {
  for rel in [
    "wireplumber.service.d/zz-console-playback.conf",
    "console-panels.service.d/zz-console-equalizer.conf",
  ] {
    obsolete(
      user,
      plan,
      format!(".config/systemd/user/{rel}"),
      "equalizer-v0.1.23",
    )?;
  }

  Ok(())
}

fn obsolete(user: &Account, plan: &mut Plan, name: String, marker: &str) -> Result<()> {
  let path = user_path(&user.home, &name)?;
  let body = optional(path)?;
  let stale = Membership::from(body.contains(marker));

  match stale {
    Membership::Included => {
      let _old = plan.insert(name, Entry::Absent);
    }
    Membership::Excluded => {}
  }

  Ok(())
}

fn launchers(user: &Account, plan: &mut Plan) -> Result<()> {
  obsolete(
    user,
    plan,
    String::from(".local/share/applications/console-habits.desktop"),
    ".local/libexec/console-habits/launch",
  )?;
  let profile = user.home.join(".librewolf/console");
  let Ok(present) = file(&profile.join("user.js"));
  (present == Presence::Present).require("Missing separate LibreWolf profile")?;
  let _old=plan.insert(".local/share/applications/console-librewolf.desktop".to_owned(),Entry::from(format!(
    "[Desktop Entry]\nName=LibreWolf (Console profile)\nComment=Open Console's separate browser profile\nType=Application\nExec=/usr/bin/librewolf --no-remote --profile \"{}\"\nTerminal=false\nIcon=librewolf\nCategories=Network;WebBrowser;\n",profile.display())));
  Ok(())
}

fn handlers(user: &Account, plan: &mut Plan) -> Result<()> {
  let name = ".config/mimeapps.list";
  let mut settings = existing_settings(user, name)?;
  let defaults = text(user.release.join("files/etc/xdg/mimeapps.list"))?;
  merge(&mut settings, &defaults)?;
  let _old = settings
    .entry(String::from("Default Applications"))
    .or_default()
    .insert(
      String::from("inode/directory"),
      String::from("console-files.desktop"),
    );
  let Ok(data) = render(settings);
  let _setting = plan.insert(String::from(name), data);
  Ok(())
}

type Configure = fn(&Account, &mut Plan) -> Result<()>;
const GROUPS: [(&str, Configure); 6] = [
  ("gtk", gtk),
  ("qt", qt),
  ("terminal", terminal),
  ("handlers", handlers),
  ("services", services),
  ("launchers", launchers),
];

fn configure(group: &str) -> Result<Configure> {
  GROUPS
    .iter()
    .find(|(name, _)| *name == group)
    .map(|(_, configure)| *configure)
    .ok_or_else(|| Box::<dyn std::error::Error>::from("Unknown desktop setting"))
}

fn plan(user: &Account, groups: &[&str]) -> Result<Plan> {
  let mut result = Plan::new();

  for group in groups {
    let build = configure(group)?;
    build(user, &mut result)?;
  }

  Ok(result)
}

fn changes(user: &Account, proposed: Plan) -> Result<Plan> {
  let mut todo = Plan::new();

  for (name, item) in proposed {
    let path = user_path(&user.home, &name)?;
    let actual = current(&path)?;

    match Equality::from(actual == item) {
      Equality::Unequal => {}
      Equality::Equal => continue,
    }

    let _old = todo.insert(name, item);
  }

  Ok(todo)
}

pub(super) fn pending(user: &Account, group: &str) -> Result<u64> {
  let proposed = plan(user, &[group])?;
  let todo = changes(user, proposed)?;
  u64::try_from(todo.len()).map_err(From::from)
}

fn record(folder: &Path, name: &str, value: &Entry) -> Result<Value> {
  match value {
    Entry::Absent => Ok(json!({})),
    Entry::Link(target) => {
      let encoded = target.to_str().ok_or("Invalid symlink")?;
      Ok(json!({"link":encoded}))
    }
    Entry::Data(bytes) => save_bytes(folder, name, bytes),
  }
}

fn save_bytes(folder: &Path, name: &str, bytes: &[u8]) -> Result<Value> {
  let path = under(&folder.join("originals"), name)?;
  write(&path, bytes, 0o600)?;
  Ok(json!({"saved":true}))
}

fn backup_entry(path: &Path, folder: &Path, name: &str) -> Result<(Entry, Value)> {
  let value = current(path)?;
  let info = record(folder, name, &value)?;
  Ok((value, info))
}

fn backup(user: &Account, folder: &Path, todo: &Plan) -> Result<Plan> {
  let mut previous = Plan::new();
  let mut files = BTreeMap::new();

  for name in todo.keys() {
    let path = user_path(&user.home, name)?;
    let (value, info) = backup_entry(&path, folder, name)?;
    let _file = files.insert(name, info);
    let _old = previous.insert(name.clone(), value);
  }

  let encoded = serde_json::to_vec_pretty(&files)?;
  write(&folder.join("files.json"), &encoded, 0o600)?;
  Ok(previous)
}

fn replace(user: &Account, name: &str, item: &Entry) -> Result<()> {
  let path = user_path(&user.home, name)?;
  let entry = existing(&path)?;
  let mode = entry
    .reject(|meta| !meta.is_file())
    .map_or(0o600, |meta| meta.mode() & 0o777);
  put(&path, item, mode)
}

fn rollback(user: &Account, previous: &Plan, done: Vec<&String>) -> Result<()> {
  for saved in done.into_iter().rev() {
    let value = previous.get(saved).ok_or("Missing backup")?;
    replace(user, saved, value)?;
  }

  Ok(())
}

fn install(user: &Account, todo: &Plan, previous: &Plan, folder: &Path) -> Result<()> {
  let mut done = Vec::new();

  for (name, item) in todo {
    match replace(user, name, item) {
      Ok(()) => done.push(name),
      Err(fault) => {
        rollback(user, previous, done)?;
        return Err(fault);
      }
    }
  }

  finish(user, previous, done, folder)
}

fn finish(user: &Account, previous: &Plan, done: Vec<&String>, folder: &Path) -> Result<()> {
  match write(&folder.join("done"), b"", 0o600) {
    Ok(()) => Ok(()),
    Err(fault) => {
      rollback(user, previous, done)?;
      Err(fault)
    }
  }
}

fn refresh(user: &Account, todo: &Plan) -> Result<()> {
  let apps = todo
    .keys()
    .any(|name| name.starts_with(".local/share/applications/"));
  let services = todo
    .keys()
    .any(|name| name.starts_with(".config/systemd/user/"));

  match Presence::from(apps) {
    Presence::Present => {
      let Ok(mut database) = program(Program::UpdateDesktopDatabase);
      let Ok(data) = Base::Share.under(&user.home);
      let _status = checked(database.arg(data.join(APPLICATIONS)));
    }
    Presence::Absent => {}
  }

  match Presence::from(services) {
    Presence::Present => {
      let Ok(mut systemctl) = program(Program::Systemctl);
      let _status = checked(systemctl.args(["--user", "daemon-reload"]));
    }
    Presence::Absent => {}
  }

  Ok(())
}

fn commit(user: &Account, proposed: Plan, label: &str) -> Result<()> {
  let todo = changes(user, proposed)?;

  match Emptiness::from(todo.is_empty()) {
    Emptiness::Empty => Ok(()),
    Emptiness::NonEmpty => commit_batch(user, todo, label),
  }
}

fn commit_batch(user: &Account, todo: Plan, label: &str) -> Result<()> {
  let Ok(state) = user.setup_state();
  LocalFiles::run(filesystem::create_private_folders(&state))?;
  let folder = private(&state, label)?;
  let previous = backup(user, &folder, &todo)?;
  println!("Private backup {}", folder.display());
  install(user, &todo, &previous, &folder)?;
  refresh(user, &todo)
}

pub(super) fn apply(user: &Account, groups: &[&str]) -> Result<()> {
  let proposed = plan(user, groups)?;
  commit(user, proposed, "desktop")
}

fn load(folder: &Path, name: &str, info: Value) -> Result<Entry> {
  match (
    info.get("link").and_then(Value::as_str),
    info.get("saved").and_then(Value::as_bool),
    info == json!({}),
  ) {
    (Some(target), None, _) => Ok(Entry::Link(PathBuf::from(target))),
    (None, Some(true), _) => read_saved(folder, name),
    (None, None, true) => Ok(Entry::Absent),
    _ => Err(Box::<dyn std::error::Error>::from("Invalid backup record")),
  }
}

fn read_saved(folder: &Path, name: &str) -> Result<Entry> {
  let path = under(&folder.join("originals"), name)?;
  LocalFiles::run(filesystem::read(path))
    .map(Entry::Data)
    .map_err(From::from)
}

fn previous(folder: &Path, user: &Account) -> Result<Plan> {
  let body = text(folder.join("files.json"))?;
  let files: BTreeMap<String, Value> = serde_json::from_str(&body)?;
  let mut plan = Plan::new();

  for (name, info) in files {
    user_path(&user.home, &name)?;
    let item = load(folder, &name, info)?;
    let _old = plan.insert(name, item);
  }

  Ok(plan)
}

fn available(path: &Path) -> Result<Presence> {
  let name = path
    .file_name()
    .and_then(|s| s.to_str())
    .ok_or("Invalid backup name")?;
  let Ok(done) = file(&path.join("done"));
  let Ok(undone) = file(&path.join("undone"));
  Ok(
    match Presence::from(
      ["desktop-", "console-desktop-"]
        .into_iter()
        .any(|prefix| name.starts_with(prefix)),
    ) {
      Presence::Present => match Presence::from(done == Presence::Present) {
        Presence::Present => Presence::from(undone == Presence::Absent),
        Presence::Absent => Presence::Absent,
      },
      Presence::Absent => Presence::Absent,
    },
  )
}

fn modified(path: &Path) -> Result<std::time::SystemTime> {
  let meta = LocalFiles::run(filesystem::metadata(path))?;
  meta.modified().map_err(From::from)
}

fn undo_batch(path: PathBuf) -> Result<Option<(std::time::SystemTime, PathBuf)>> {
  let active = available(&path)?;

  match active {
    Presence::Present => modified(&path).map(|time| Some((time, path))),
    Presence::Absent => Ok(None),
  }
}

fn latest(user: &Account) -> Result<PathBuf> {
  let Ok(state) = user.setup_state();
  let entries = paths(&state)?;
  let mut batches = Vec::new();

  for path in entries {
    let batch = undo_batch(path)?;
    batches.extend(batch);
  }

  batches
    .into_iter()
    .max()
    .map(|(_, folder)| folder)
    .ok_or_else(|| Box::<dyn std::error::Error>::from("No desktop changes left to undo"))
}

pub(super) fn undo(user: &Account) -> Result<()> {
  let folder = latest(user)?;
  let plan = previous(&folder, user)?;

  for name in plan.keys() {
    println!("  {name}");
  }

  let choice = confirm(
    "Restore these paths and back up their current versions first?",
    Choice::No,
  )?;
  restore(user, plan, &folder, choice)
}

fn restore(user: &Account, plan: Plan, folder: &Path, choice: Choice) -> Result<()> {
  match choice {
    Choice::Yes => {
      commit(user, plan, "before-undo")?;
      write(&folder.join("undone"), b"", 0o600)
    }
    Choice::No => Ok(()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn failed_completion_marker_restores_files() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let Ok(user) = crate::tests::user(&tree);
    let marker = tree.join("done");
    LocalFiles::run(filesystem::create_folders(&marker))?;
    let name = String::from(".config/changed");
    let before = Plan::from([(name.clone(), Entry::Absent)]);
    let after = Plan::from([(name, Entry::Data(vec![1]))]);
    assert!(matches!(
      install(&user, &after, &before, &tree),
      Err(_invalid_entry)
    ));
    let Ok(config) = Base::Configuration.under(&user.home);
    let restored = current(&config.join("changed"))?;
    assert_eq!(restored, Entry::Absent);
    Ok(())
  }

  const GROUPS: [&str; 4] = ["gtk", "qt", "terminal", "handlers"];
  const ORIGINAL: &[u8] = b"[KFileDialog Settings]\nView Style=Detail\n";

  #[test]
  fn repeat_is_empty_and_undo_preserves_preferences_and_links() -> Result<()> {
    let tree = crate::tests::scratch()?;
    let Ok(user) = crate::tests::user(&tree);
    let Ok(config) = Base::Configuration.under(&user.home);
    let qt = config.join("kdeglobals");
    let link = config.join("gtk-3.0/gtk.css");
    write(&qt, ORIGINAL, 0o600)?;
    put(&link, &Entry::Link(PathBuf::from("user.css")), 0o600)?;
    apply(&user, &GROUPS)?;
    check_repeat(&user, &qt)?;
    check_restore(&user, &qt, &link)
  }

  fn check_palette(qt: &Path) -> Result<()> {
    let settings = text(qt)?;
    assert!(settings.contains("View Style=Detail"));
    assert_eq!(settings.matches("[Colors:Window]").count(), 1);
    let (_, after) = settings
      .split_once("# console-palette:begin")
      .ok_or("no palette start")?;
    let (colors, _) = after
      .split_once("# console-palette:end")
      .ok_or("no palette end")?;
    assert!(colors.contains("[Colors:Window]"));
    assert!(!colors.contains("View Style=Detail"));
    Ok(())
  }

  fn check_repeat(user: &Account, qt: &Path) -> Result<()> {
    check_palette(qt)?;
    let proposed = plan(user, &GROUPS)?;
    let pending = changes(user, proposed)?;
    assert!(pending.is_empty());
    let folder = latest(user)?;
    let files = previous(&folder, user)?;
    restore(user, files, &folder, Choice::Yes)
  }

  fn check_restore(user: &Account, qt: &Path, link: &Path) -> Result<()> {
    let original = current(qt)?;
    assert_eq!(original, Entry::Data(ORIGINAL.to_vec()));
    let target = current(link)?;
    assert_eq!(target, Entry::Link(PathBuf::from("user.css")));
    let Ok(config) = Base::Configuration.under(&user.home);
    let Ok(css) = file(&config.join("gtk-4.0/gtk.css"));
    assert_eq!(css, Presence::Absent);
    assert!(matches!(
      user_path(&user.home, "../outside"),
      Err(_outside_home)
    ));
    Ok(())
  }
}
