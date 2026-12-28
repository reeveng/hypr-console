//! Settings and the launcher serialize changes through the same private lock.
//! A one-launch decision is consumed before any descriptors leave the broker.

use console_core_atomic_writes::{LocalFiles, filesystem, whole_with_permissions};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_places::{Base, LocalPlaces};
use std::fs::Permissions;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Permission {
  Read,
  Edit,
  Network,
}

impl Permission {
  pub fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Read => "Read",
      Self::Edit => "Read and edit",
      Self::Network => "Network",
    })
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
  Ask,
  Deny,
  Once,
  Session,
  Allow,
}

impl Decision {
  pub fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Ask => "Ask",
      Self::Deny => "Deny",
      Self::Once => "Next launch",
      Self::Session => "This session",
      Self::Allow => "Allow",
    })
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
  pub application: String,
  pub folder: String,
  pub permission: Permission,
  pub decision: Decision,
  pub(super) identity: String,
  pub(super) session: Option<u128>,
}

impl Rule {
  fn parse(line: &str) -> io::Result<Self> {
    let fields: Vec<_> = line.split('\t').collect();

    let record =
      <[&str; 5]>::try_from(fields.as_slice()).map_err(|_| io::ErrorKind::InvalidData)?;
    Self::from_fields(record)
  }

  fn from_fields([choice, access, identity, program, path]: [&str; 5]) -> io::Result<Self> {
    let (decision, session) = parse_choice(choice)?;
    let permission = parse_permission(access)?;
    let application = super::workspace::display(Path::new(program))?;
    let folder = parse_folder(permission, path)?;
    let rule = Self {
      application,
      folder,
      identity: String::from(identity),
      permission,
      decision,
      session,
    };
    (!identity.is_empty())
      .then_some(rule)
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
  }

  fn record(&self) -> Result<String, Never> {
    let Ok(access) = self.permission.label();
    let Ok(label) = self.decision.label();
    let choice = match self.session {
      Some(token) => format!("session={token}"),
      None => label.to_owned(),
    };
    Ok(format!(
      "{choice}\t{access}\t{}\t{}\t{}\n",
      self.identity, self.application, self.folder
    ))
  }
}

fn parse_folder(permission: Permission, path: &str) -> io::Result<String> {
  match (permission, path) {
    (Permission::Network, "-") => Ok(String::from("-")),
    (Permission::Network, _) => Err(io::Error::from(io::ErrorKind::InvalidData)),
    (Permission::Read | Permission::Edit, _) => super::workspace::display(Path::new(path)),
  }
}

fn parse_permission(access: &str) -> io::Result<Permission> {
  match access {
    "Read" => Ok(Permission::Read),
    "Read and edit" => Ok(Permission::Edit),
    "Network" => Ok(Permission::Network),
    _unknown => Err(io::Error::from(io::ErrorKind::InvalidData)),
  }
}

fn parse_choice(choice: &str) -> io::Result<(Decision, Option<u128>)> {
  match choice {
    "Ask" => Ok((Decision::Ask, None)),
    "Deny" => Ok((Decision::Deny, None)),
    "Next launch" => Ok((Decision::Once, None)),
    "Allow" => Ok((Decision::Allow, None)),
    other => parse_session(other),
  }
}

fn parse_session(choice: &str) -> io::Result<(Decision, Option<u128>)> {
  let saved = choice
    .strip_prefix("session=")
    .ok_or(io::ErrorKind::InvalidData)?;
  let token = saved
    .parse::<u128>()
    .map_err(|_| io::ErrorKind::InvalidData)?;

  let valid = current_session().is_ok_and(|active| active == token);

  match valid.then_some(token) {
    Some(confirmed) => Ok((Decision::Session, Some(confirmed))),
    None => Ok((Decision::Ask, None)),
  }
}

fn current_session() -> io::Result<u128> {
  let Ok(runtime) = LocalPlaces::run(console_core_places::application_runtime());
  let root = runtime.ok_or(io::ErrorKind::NotFound)?;
  let at = root.join("folder-session");

  match LocalFiles::run(filesystem::read(&at)) {
    Ok(bytes) => bytes
      .try_into()
      .map(u128::from_le_bytes)
      .map_err(|_| io::Error::from(io::ErrorKind::InvalidData)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => new_session(&root, &at),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn new_session(root: &Path, at: &Path) -> io::Result<u128> {
  enum FolderSession {}

  LocalFiles::run(filesystem::create_private_folders(root))?;
  let id = console_core_randomness::reserve_identifier::<FolderSession>(
    &mut console_core_randomness::SystemRandomness,
    |candidate| {
      let Ok(bits) = candidate.bits();
      LocalFiles::run(console_core_atomic_writes::create_private(
        at,
        &bits.to_le_bytes(),
      ))
      .map_err(io::Error::other)?;
      Ok(console_core_randomness::Claim::Reserved)
    },
  )?;
  let Ok(bits) = id.bits();
  Ok(bits)
}

pub(super) fn directory() -> io::Result<PathBuf> {
  let Ok(root) = LocalPlaces::run(Base::State.ours());
  let state = root.ok_or(io::ErrorKind::NotFound)?;
  Ok(state.join("permissions"))
}

fn read(root: &Path) -> io::Result<Vec<Rule>> {
  let path = root.join("folders");

  match LocalFiles::run(filesystem::read_text(path)) {
    Ok(text) => text.lines().map(Rule::parse).collect(),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(Vec::new()),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
    },
  }
}

#[must_use = "read the current decisions"]
pub fn list() -> impl Effect<Vec<Rule>, io::Error, ()> {
  |_: &mut ()| {
    let root = directory()?;
    read(&root)
  }
}

fn update<T>(root: &Path, apply: impl FnOnce(&mut Vec<Rule>) -> io::Result<T>) -> io::Result<T> {
  let _lock = locked(root)?;
  let mut rules = read(root)?;
  let outcome = apply(&mut rules)?;
  save(root, &rules)?;
  Ok(outcome)
}

fn locked(root: &Path) -> io::Result<std::fs::File> {
  LocalFiles::run(filesystem::create_private_folders(root))?;
  let lock = LocalFiles::run(filesystem::open_nonblocking_lock_file(&root.join("lock")))?;
  lock.try_lock()?;
  Ok(lock)
}

fn save(root: &Path, rules: &[Rule]) -> io::Result<()> {
  let mut text = String::new();

  for rule in rules {
    let Ok(line) = rule.record();
    text.push_str(&line);
  }

  LocalFiles::run(whole_with_permissions(
    &root.join("folders"),
    text.as_bytes(),
    Permissions::from_mode(0o600),
  ))
  .map_err(io::Error::other)
}

#[must_use = "apply only to the decision still shown to the owner"]
pub fn change(shown: &Rule, next: Decision) -> impl Effect<(), io::Error, ()> {
  move |_: &mut ()| {
    let root = directory()?;
    update(&root, |rules| {
      reconcile(rules, shown, next)?;
      let rule = rules
        .iter_mut()
        .find(|rule| *rule == shown)
        .ok_or(io::ErrorKind::NotFound)?;
      let session = session_for(next)?;
      rule.session = session;
      rule.decision = next;
      Ok(())
    })
  }
}

fn session_for(next: Decision) -> io::Result<Option<u128>> {
  match next {
    Decision::Session => current_session().map(Some),
    Decision::Allow | Decision::Once | Decision::Deny | Decision::Ask => Ok(None),
  }
}

fn reconcile(rules: &mut [Rule], shown: &Rule, next: Decision) -> io::Result<()> {
  match (shown.permission, next) {
    (Permission::Read, Decision::Deny) => {
      let Ok(()) = deny_edits(rules, shown);
    }
    (Permission::Edit, Decision::Once | Decision::Session | Decision::Allow) => {
      check_read(rules, shown)?;
    }
    _ => {}
  }

  Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
  Folders,
  Network,
}

#[must_use = "withdraw all remembered permissions"]
pub fn revoke_all() -> impl Effect<(), io::Error, ()> {
  |_: &mut ()| {
    let root = directory()?;
    update(&root, |rules| {
      rules.clear();
      Ok(())
    })
  }
}

impl Rule {
  pub fn scope(&self) -> Result<Scope, Never> {
    Ok(match self.permission {
      Permission::Network => Scope::Network,
      Permission::Read | Permission::Edit => Scope::Folders,
    })
  }
}

#[must_use = "withdraw remembered permissions for this scope"]
pub fn revoke(scope: Scope) -> impl Effect<(), io::Error, ()> {
  move |_: &mut ()| {
    let root = directory()?;
    update(&root, |rules| {
      rules.retain(|rule| rule.scope() != Ok(scope));
      Ok(())
    })
  }
}

fn deny_edits(rules: &mut [Rule], shown: &Rule) -> Result<(), Never> {
  let target = (&shown.application, &shown.folder, Permission::Edit);
  let editor = rules
    .iter_mut()
    .find(|entry| (&entry.application, &entry.folder, entry.permission) == target);

  match editor {
    Some(entry) => {
      entry.decision = Decision::Deny;
      entry.session = None;
    }
    None => {}
  }

  Ok(())
}

fn check_read(rules: &[Rule], shown: &Rule) -> io::Result<()> {
  let denied = rules.iter().any(|rule| {
    matches!(
      (
        rule.application == shown.application,
        rule.permission,
        rule.decision,
        Path::new(&shown.folder).starts_with(&rule.folder)
      ),
      (true, Permission::Read, Decision::Deny, true)
    )
  });
  (!denied)
    .then_some(())
    .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
}

pub(super) fn check(request: Rule) -> io::Result<(Decision, Vec<PathBuf>)> {
  let root = directory()?;
  update(&root, |rules| {
    let Ok(boundary) = boundary(rules, &request);

    match boundary {
      Boundary::Denied => Ok((Decision::Deny, Vec::new())),
      Boundary::Exclude(excluded) => {
        let decision = consume(rules, request)?;
        Ok((decision, excluded))
      }
    }
  })
}

enum Boundary {
  Denied,
  Exclude(Vec<PathBuf>),
}

enum Overlap<'a> {
  Covers,
  Nested(&'a Path),
  Unrelated,
}

fn denial<'a>(rule: &'a Rule, request: &Rule) -> Result<Option<&'a Path>, Never> {
  let applies = matches!(
    (
      rule.decision,
      rule.application == request.application,
      rule.permission,
      request.permission
    ),
    (
      Decision::Deny,
      true,
      Permission::Read,
      Permission::Read | Permission::Edit
    ) | (Decision::Deny, true, Permission::Edit, Permission::Edit)
  );
  Ok(applies.then_some(Path::new(&rule.folder)))
}

fn overlap<'a>(rule: &'a Rule, request: &Rule) -> Result<Overlap<'a>, Never> {
  let Ok(denial) = denial(rule, request);
  let folder = Path::new(&request.folder);
  let denied = match denial {
    Some(path) => path,
    None => return Ok(Overlap::Unrelated),
  };

  Ok(
    match (folder.starts_with(denied), denied.strip_prefix(folder)) {
      (true, _) => Overlap::Covers,
      (false, Ok(relative)) => Overlap::Nested(relative),
      (false, Err(_outside)) => Overlap::Unrelated,
    },
  )
}

fn boundary(rules: &[Rule], request: &Rule) -> Result<Boundary, Never> {
  let mut excluded = Vec::new();

  for rule in rules {
    let Ok(scope) = overlap(rule, request);

    match scope {
      Overlap::Covers => return Ok(Boundary::Denied),
      Overlap::Nested(relative) => excluded.push(relative.to_path_buf()),
      Overlap::Unrelated => {}
    }
  }

  Ok(Boundary::Exclude(excluded))
}

fn consume(rules: &mut Vec<Rule>, request: Rule) -> io::Result<Decision> {
  let target = (&request.application, &request.folder, request.permission);
  let previous = rules
    .iter_mut()
    .find(|rule| (&rule.application, &rule.folder, rule.permission) == target);

  match previous {
    Some(rule) => {
      let Ok(decision) = consume_matching(rule, request);
      Ok(decision)
    }
    None => {
      (rules.len() < 512)
        .then_some(())
        .ok_or(io::ErrorKind::QuotaExceeded)?;
      rules.push(request);
      Ok(Decision::Ask)
    }
  }
}

fn consume_matching(rule: &mut Rule, request: Rule) -> Result<Decision, Never> {
  match rule.identity.cmp(&request.identity) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {
      *rule = request;
      Ok(Decision::Ask)
    }
    std::cmp::Ordering::Equal => {
      let current = rule.decision;

      match current {
        Decision::Once => rule.decision = Decision::Ask,
        Decision::Session | Decision::Allow | Decision::Deny | Decision::Ask => {}
      }

      Ok(current)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::super::tests::{fixture, write};
  use super::*;

  fn rule() -> Result<Rule, Never> {
    Ok(Rule {
      application: String::from("/usr/bin/agent"),
      folder: String::from("/home/owner/My project"),
      identity: String::from("app:folder"),
      permission: Permission::Read,
      decision: Decision::Ask,
      session: None,
    })
  }

  #[test]
  fn denied_reads_also_block_edits_but_network_access_is_independent() -> Result<(), Never> {
    use Permission::{Edit, Network, Read};
    let Ok(mut denied) = rule();
    denied.decision = Decision::Deny;
    let Ok(mut requested) = rule();
    let folder = Path::new(&requested.folder).to_owned();

    for (permission, access, expected) in [
      (Read, Read, Some(folder.as_path())),
      (Read, Edit, Some(folder.as_path())),
      (Edit, Read, None),
      (Edit, Edit, Some(folder.as_path())),
      (Network, Read, None),
      (Network, Edit, None),
      (Network, Network, None),
      (Read, Network, None),
      (Edit, Network, None),
    ] {
      denied.permission = permission;
      requested.permission = access;
      let Ok(blocked) = denial(&denied, &requested);
      assert_eq!(blocked, expected);
    }

    Ok(())
  }

  #[test]
  fn one_launch_is_scoped_to_the_program_and_access_mode() -> io::Result<()> {
    let Ok(asked) = rule();
    let mut rules = vec![Rule {
      decision: Decision::Once,
      ..asked.clone()
    }];
    let edit = Rule {
      permission: Permission::Edit,
      ..asked.clone()
    };
    let other = Rule {
      application: String::from("/usr/bin/other"),
      ..asked.clone()
    };
    let different_program = consume(&mut rules, other)?;
    let different_mode = consume(&mut rules, edit)?;
    let once = consume(&mut rules, asked.clone())?;
    let again = consume(&mut rules, asked)?;
    assert_eq!(different_program, Decision::Ask);
    assert_eq!(different_mode, Decision::Ask);
    assert_eq!(once, Decision::Once);
    assert_eq!(again, Decision::Ask);
    Ok(())
  }

  #[test]
  fn replacement_invalidates_approval() -> io::Result<()> {
    let Ok(asked) = rule();
    let mut rules = vec![Rule {
      decision: Decision::Allow,
      ..asked.clone()
    }];
    let original = consume(&mut rules, asked.clone())?;
    let replacement = Rule {
      identity: String::from("new"),
      ..asked
    };
    let changed = consume(&mut rules, replacement)?;
    assert_eq!(original, Decision::Allow);
    assert_eq!(changed, Decision::Ask);
    Ok(())
  }

  #[test]
  fn malformed_state_is_never_an_approval() -> io::Result<()> {
    let root = fixture()?;
    write(&root.join("folders"), b"invalid")?;

    match read(&root) {
      Ok(_) => return Err(io::Error::other("invalid permission store accepted")),
      Err(fault) => assert_eq!(fault.kind(), io::ErrorKind::InvalidData),
    }

    root.remove()
  }
}
