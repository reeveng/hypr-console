//! Native equivalents of the document operations in Bubblewrap 0.13.1
//! tests/test-sandbox.py. Keep the upstream test names for paired runs.
//! Path cases use test-run.sh and test-utils.c::test_has_path_prefix.
//! See docs/architecture/application-permissions.md for the pinned sources.

use super::{Check, Hashed, NOTES, boot, create, first_generation, settings};
use console_core_state_machine::identity::{Context, Grant};
use console_operating_system_consoleos_file_versions::{FileId, Path, VersionId};
use console_operating_system_consoleos_programs::{
  Decision, Document, Fault, Lifetime, Permission, Scope, Session, Term,
};
use console_operating_system_consoleos_software::Store;

const FILE: FileId = FileId([20; 16]);
const OTHER: FileId = FileId([21; 16]);
const CHILD: FileId = FileId([22; 16]);
const CHILD2: FileId = FileId([23; 16]);
const MISSING: FileId = FileId([24; 16]);
const SINGLE: Decision = Decision::Allow(Term::UntilExit);
const PARENT: Decision = Decision::AllowParentUntilExit;

struct Editor {
  session: Session<Hashed>,
  context: Context,
}

fn source_tree() -> Result<Editor, Check> {
  tree_with_child("src/subdir/child")
}

fn tree_with_child(path: &str) -> Result<Editor, Check> {
  let Ok(file) = create(FILE, "src/regular_file", b"hello");
  let Ok(other) = create(OTHER, "src/other_file", b"other");
  let Ok(child) = create(CHILD, path, b"child content");
  let Ok(child2) = create(CHILD2, "src/subdir2/child2", b"child2 content");
  let base = settings()?;
  let files = base.apply(&[file, other, child, child2])?;
  let Ok(mut software) = Store::new(Hashed);
  let installed = first_generation(&mut software)?;
  let mut session = boot(software, files, &installed)?;
  let started = session.launch(NOTES, Lifetime::Bound)?;
  Ok(Editor {
    session,
    context: started.context,
  })
}

impl Editor {
  fn allow(&mut self, file: FileId, right: Permission, choice: Decision) -> Result<Grant, Fault> {
    let request = self.session.request_document(self.context, file, right)?;
    let grant = self.session.decide_document(request, choice)?;
    grant.ok_or(Fault::Denied)
  }

  fn read(&mut self, grant: Grant, file: FileId) -> Result<Document<'_>, Fault> {
    self.session.read_document(self.context, grant, file)
  }

  fn save(&mut self, grant: Grant, file: FileId, version: VersionId) -> Result<VersionId, Fault> {
    let change = Document {
      version,
      bytes: b"changed",
    };
    self
      .session
      .save_document(self.context, grant, file, change)
  }
}

fn writable(file: FileId, choice: Decision) -> Result<(Editor, Grant, Grant), Check> {
  let mut editor = source_tree()?;
  let read = editor.allow(file, Permission::Read, choice)?;
  let write = editor.allow(file, Permission::Write, choice)?;
  Ok((editor, read, write))
}

#[test]
fn test_ro_bind_file() -> Result<(), Check> {
  let mut editor = source_tree()?;
  let grant = editor.allow(FILE, Permission::Read, SINGLE)?;
  let original = editor.read(grant, FILE)?;
  assert_eq!(original.bytes, b"hello");
  let version = original.version;
  assert_eq!(editor.save(grant, FILE, version), Err(Fault::Denied));
  let saved = editor.read(grant, FILE)?;
  assert_eq!(saved.version, version);
  assert_eq!(saved.bytes, b"hello");
  assert_eq!(editor.read(grant, OTHER), Err(Fault::Denied));
  Ok(())
}

#[test]
fn test_ro_bind_dir() -> Result<(), Check> {
  let mut editor = source_tree()?;
  let grant = editor.allow(CHILD, Permission::Read, PARENT)?;
  let original = editor.read(grant, CHILD)?;
  assert_eq!(original.bytes, b"child content");
  let version = original.version;
  assert_eq!(editor.save(grant, CHILD, version), Err(Fault::Denied));
  assert_eq!(editor.read(grant, CHILD2), Err(Fault::Denied));
  Ok(())
}

#[test]
fn test_bind_file() -> Result<(), Check> {
  let (mut editor, read, write) = writable(FILE, SINGLE)?;
  assert_eq!(editor.read(write, FILE), Err(Fault::Denied));
  let original = editor.read(read, FILE)?;
  assert_eq!(original.bytes, b"hello");
  let version = original.version;
  let next = editor.save(write, FILE, version)?;
  let saved = editor.read(read, FILE)?;
  assert_eq!(saved.version, next);
  assert_eq!(saved.bytes, b"changed");
  Ok(())
}

#[test]
fn test_bind_dir() -> Result<(), Check> {
  let (mut editor, read, write) = writable(FILE, PARENT)?;
  let original = editor.read(read, CHILD)?;
  assert_eq!(original.bytes, b"child content");
  let version = original.version;
  let next = editor.save(write, CHILD, version)?;
  let saved = editor.read(read, CHILD)?;
  assert_eq!(saved.version, next);
  assert_eq!(saved.bytes, b"changed");
  Ok(())
}

#[test]
fn test_multiple_binds() -> Result<(), Check> {
  let mut editor = source_tree()?;
  let file = editor.allow(FILE, Permission::Read, SINGLE)?;
  let folder = editor.allow(CHILD, Permission::Read, PARENT)?;
  let first = editor.read(file, FILE)?;
  assert_eq!(first.bytes, b"hello");
  assert_eq!(editor.read(file, CHILD), Err(Fault::Denied));
  assert_eq!(editor.read(folder, FILE), Err(Fault::Denied));
  editor.session.revoke_document(editor.context, file)?;
  assert_eq!(editor.read(file, FILE), Err(Fault::Denied));
  assert_eq!(
    editor.read(folder, CHILD).map(|child| child.bytes),
    Ok(b"child content".as_slice())
  );
  Ok(())
}

#[test]
fn test_ro_bind_root_is_recursive() -> Result<(), Check> {
  let mut editor = source_tree()?;
  let root = editor.allow(FILE, Permission::Read, PARENT)?;

  for (file, expected) in [
    (FILE, b"hello".as_slice()),
    (OTHER, b"other"),
    (CHILD, b"child content"),
    (CHILD2, b"child2 content"),
  ] {
    let original = editor.read(root, file)?;
    assert_eq!(original.bytes, expected);
    let version = original.version;
    assert_eq!(editor.save(root, file, version), Err(Fault::Denied));
    let unchanged = editor.read(root, file)?;
    assert_eq!(unchanged.version, version);
    assert_eq!(unchanged.bytes, expected);
  }

  Ok(())
}

#[test]
fn test_remount_ro() -> Result<(), Check> {
  let (mut editor, read, write) = writable(CHILD, PARENT)?;
  let original = editor.read(read, CHILD)?;
  let version = original.version;
  let next = editor.save(write, CHILD, version)?;
  editor.session.revoke_document(editor.context, write)?;
  assert_eq!(editor.save(write, CHILD, next), Err(Fault::Denied));
  let saved = editor.read(read, CHILD)?;
  assert_eq!(saved.version, next);
  assert_eq!(saved.bytes, b"changed");
  Ok(())
}

#[test]
fn test_bind_nonexistent_source() -> Result<(), Check> {
  let mut editor = source_tree()?;

  for right in [Permission::Read, Permission::Write] {
    assert_eq!(editor.allow(MISSING, right, SINGLE), Err(Fault::Denied));
    let root = editor.allow(FILE, right, PARENT)?;
    assert_eq!(
      editor
        .session
        .authorize_document(editor.context, root, MISSING, right),
      Err(Fault::Denied)
    );
  }

  Ok(())
}

#[test]
fn empty_paths_never_grant_the_root() -> Result<(), Check> {
  let mut editor = source_tree()?;

  for name in ["", "/", "//", ".", "src/..", "src//subdir", "src/"] {
    for right in [Permission::Read, Permission::Write] {
      let scope = Scope::Folder(Path(String::from(name)));
      let grant = editor
        .session
        .approve_document(editor.context, scope, right, Term::UntilExit);
      assert_eq!(grant, Err(Fault::Denied), "{name:?} {right:?}");
    }
  }

  Ok(())
}

#[test]
fn test_has_path_prefix() -> Result<(), Check> {
  for (path, prefix, expected) in [
    ("/run/host/usr", "/run/host", Ok(())),
    ("/run/host", "/run/host", Err(Fault::Denied)),
    ("/run/hostage", "/run/host", Err(Fault::Denied)),
    ("foo/bar", "/foo", Err(Fault::Denied)),
    ("/foo/bar", "foo", Err(Fault::Denied)),
  ] {
    let mut editor = tree_with_child(path)?;
    let scope = Scope::Folder(Path(String::from(prefix)));
    let grant = editor.session.approve_document(
      editor.context,
      scope,
      Permission::Read,
      Term::UntilExit,
    )?;
    let result = editor.read(grant, CHILD).map(|_| ());
    assert_eq!(result, expected, "{prefix:?} covering {path:?}");
  }

  Ok(())
}

#[test]
fn extra_separators_cannot_expand_a_folder_grant() -> Result<(), Check> {
  let mut editor = tree_with_child("////run///host////usr")?;

  for prefix in ["/run/host/", "//run//host", "//run//host////"] {
    let scope = Scope::Folder(Path(String::from(prefix)));
    let grant =
      editor
        .session
        .approve_document(editor.context, scope, Permission::Read, Term::UntilExit);
    assert_eq!(grant, Err(Fault::Denied), "{prefix:?}");
  }

  assert_eq!(
    editor.allow(CHILD, Permission::Read, PARENT),
    Err(Fault::Denied)
  );
  Ok(())
}
