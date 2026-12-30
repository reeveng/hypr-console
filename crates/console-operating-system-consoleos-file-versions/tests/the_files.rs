use console_core_never::Never;
use console_operating_system_consoleos_file_versions::{
  Collision, ContentHash, Digest, FileId, Files, FilesError, Operation, Path,
};

#[derive(Clone)]
struct Fnv;

impl Digest for Fnv {
  fn digest_parts<'a>(
    &self,
    parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never> {
    use console_core_checksums::fnv1a::{OFFSET64, update64};

    let hash = parts.into_iter().fold(OFFSET64, |state, part| {
      let Ok(next) = update64(state, part);

      next
    });

    let mut out = [0; 32];

    for (place, byte) in out.iter_mut().zip(hash.to_le_bytes()) {
      *place = byte;
    }

    Ok(ContentHash(out))
  }
}

fn empty() -> Result<Files<Fnv>, Never> {
  Files::new(Fnv)
}

fn at(path: &str) -> Result<Path, Never> {
  Ok(Path(path.to_string()))
}

fn create<'a>(file: FileId, path: &str, bytes: &'a [u8]) -> Result<Operation<'a>, Never> {
  let Ok(at) = at(path);

  Ok(Operation::Create { file, at, bytes })
}

const ONE: FileId = FileId([1; 16]);
const TWO: FileId = FileId([2; 16]);
const THREE: FileId = FileId([3; 16]);

#[test]
fn application_retains_new_content_after_the_caller_reuses_its_buffer() -> Result<(), FilesError>
{
  let Ok(mut files) = empty();
  let mut payload = *b"original";
  let Ok(first) = create(ONE, "a", &payload);
  files.apply_one(&first)?;
  let from = files.head(ONE)?;
  let Ok(revision) = from.bytes();
  payload = *b"modified";
  files.apply_one(&Operation::Modify {
    file: ONE,
    from,
    bytes: &payload,
  })?;
  let Ok(duplicate) = create(TWO, "b", &payload);
  files.apply_one(&duplicate)?;
  payload.fill(0);
  let Ok(hashes) = files.hashes();
  assert_eq!(hashes.len(), 2);
  assert_eq!(
    files.read_revision(ONE, revision),
    Ok(b"original".as_slice())
  );
  assert_eq!(files.read(ONE), Ok(b"modified".as_slice()));
  assert_eq!(files.read(TWO), Ok(b"modified".as_slice()));
  Ok(())
}

#[test]
fn a_revision_is_scoped_to_its_live_file_even_when_content_is_shared() -> Result<(), FilesError> {
  let Ok(mut files) = empty();
  let Ok(first) = create(ONE, "a", b"shared");
  let Ok(second) = create(TWO, "b", b"shared");
  files.apply_one(&first)?;
  files.apply_one(&second)?;
  let original = files.head(ONE)?;
  let Ok(revision) = original.bytes();
  files.apply_one(&Operation::Modify {
    file: ONE,
    from: original,
    bytes: b"changed",
  })?;
  let Ok(to) = at("renamed");
  files.apply_one(&Operation::Rename { file: ONE, to })?;
  let current = files.head(ONE)?;
  let Ok(latest) = current.bytes();
  let before = files.read_revision(ONE, revision)?;
  let after = files.read_revision(ONE, latest)?;
  assert_eq!(before, b"shared");
  assert_eq!(after, b"changed");
  assert_eq!(
    files.read_revision(TWO, revision),
    Err(FilesError::StaleVersion(TWO))
  );
  assert_eq!(
    files.read_revision(ONE, [255; 32]),
    Err(FilesError::StaleVersion(ONE))
  );
  assert_eq!(
    files.read_revision(THREE, revision),
    Err(FilesError::NotFound(THREE))
  );
  files.apply_one(&Operation::Delete { file: ONE })?;
  assert_eq!(
    files.read_revision(ONE, revision),
    Err(FilesError::Deleted(ONE))
  );
  Ok(())
}

#[derive(Clone)]
struct Fixed;

impl Digest for Fixed {
  fn digest_parts<'a>(
    &self,
    _parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never> {
    Ok(ContentHash([7; 32]))
  }
}

#[test]
fn a_content_collision_preserves_the_original_bytes_and_head() -> Result<(), FilesError> {
  let Ok(mut files) = Files::new(Fixed);
  let Ok(first) = create(ONE, "a", b"original");
  files.apply_one(&first)?;
  let from = files.head(ONE)?;
  let changed = Operation::Modify {
    file: ONE,
    from,
    bytes: b"different",
  };
  assert_eq!(
    files.apply_one(&changed),
    Err(FilesError::ContentCollision(ContentHash([7; 32])))
  );
  assert_eq!(files.head(ONE), Ok(from));
  let stored = files.read(ONE)?;
  assert_eq!(stored, b"original");
  Ok(())
}

#[derive(Clone)]
struct RevisionDigest<'a>(&'a std::cell::Cell<ContentHash>);

impl Digest for RevisionDigest<'_> {
  fn digest_parts<'a>(
    &self,
    _parts: impl IntoIterator<Item = &'a [u8]>,
  ) -> Result<ContentHash, Never> {
    Ok(self.0.get())
  }

  fn digest(&self, bytes: &[u8]) -> Result<ContentHash, Never> {
    Fnv.digest(bytes)
  }
}

#[test]
fn a_version_collision_publishes_neither_bytes_nor_a_second_name() -> Result<(), FilesError> {
  let id = std::cell::Cell::new(ContentHash([1; 32]));
  let Ok(mut files) = Files::new(RevisionDigest(&id));
  let Ok(first) = create(ONE, "a", b"original");
  let Ok(second) = create(TWO, "b", b"original");
  files.apply_one(&first)?;
  let from = files.head(ONE)?;
  let Ok(before) = files.hashes();
  let changed = Operation::Modify {
    file: ONE,
    from,
    bytes: b"different",
  };
  assert_eq!(
    files.apply_one(&changed),
    Err(FilesError::VersionCollision(from))
  );
  assert_eq!(
    files.apply_one(&second),
    Err(FilesError::VersionCollision(from))
  );
  let Ok(after) = files.hashes();
  assert_eq!(before, after);
  assert_eq!(files.head(TWO), Err(FilesError::NotFound(TWO)));
  let history = files.history(ONE)?;
  assert_eq!(history.len(), 1);
  let stored = files.read(ONE)?;
  assert_eq!(stored, b"original");
  Ok(())
}

#[test]
fn an_inconsistent_revision_cannot_be_read_or_extended() -> Result<(), FilesError> {
  let id = std::cell::Cell::new(ContentHash([1; 32]));
  let Ok(mut files) = Files::new(RevisionDigest(&id));
  let Ok(first) = create(ONE, "a", b"original");
  files.apply_one(&first)?;
  let from = files.head(ONE)?;
  let Ok(revision) = from.bytes();
  id.set(ContentHash([2; 32]));
  let failure = FilesError::InconsistentVersion(from);
  assert_eq!(files.read_revision(ONE, revision), Err(failure));
  assert_eq!(files.history(ONE), Err(failure));
  let changed = Operation::Modify {
    file: ONE,
    from,
    bytes: b"different",
  };
  assert_eq!(files.apply_one(&changed), Err(failure));
  id.set(ContentHash(revision));
  let stored = files.read(ONE)?;
  assert_eq!(stored, b"original");
  Ok(())
}

#[test]
fn a_rename_keeps_the_identity_and_its_history() -> Result<(), FilesError> {
  let Ok(files) = empty();
  let Ok(made) = create(ONE, "notes", b"first");
  let files_2 = files.apply(&[made])?;
  let files_3 = prepare_files(&files_2)?;
  let before = files_3.head(ONE)?;
  let Ok(to) = at("letters/notes");
  let files_4 = files_3.apply(&[Operation::Rename {
    file: ONE,
    to: to.clone(),
  }])?;

  let path = files_4.path(ONE)?;
  assert_eq!(path, &to);
  let head = files_4.head(ONE)?;
  assert_eq!(head, before);
  check_read_one(&files_4)
}

#[cfg(test)]
fn prepare_files(files_2: &Files<Fnv>) -> Result<Files<Fnv>, FilesError> {
  let from = files_2.head(ONE)?;
  files_2.apply(&[Operation::Modify {
    file: ONE,
    from,
    bytes: b"second",
  }])
}

#[cfg(test)]
fn check_read_one(files_4: &Files<Fnv>) -> Result<(), FilesError> {
  let read_one = files_4.read(ONE)?;
  assert_eq!(read_one, b"second");
  let history = files_4.history(ONE)?;
  assert_eq!(history.len(), 2);

  Ok(())
}

#[test]
fn the_same_bytes_are_stored_once() -> Result<(), FilesError> {
  let Ok(files) = empty();
  let Ok(one) = create(ONE, "a", b"same");
  let Ok(two) = create(TWO, "b", b"same");
  let files_2 = files.apply(&[one, two])?;
  let Ok(stored) = files_2.hashes();

  assert_eq!(stored.len(), 1);
  let read_one = files_2.read(ONE)?;
  let read_two = files_2.read(TWO)?;
  assert_eq!(read_one, read_two);

  Ok(())
}

#[test]
fn two_identities_may_claim_one_path_and_it_is_reported() -> Result<(), FilesError> {
  let Ok(files) = empty();
  let Ok(one) = create(ONE, "shared", b"one");
  let Ok(two) = create(TWO, "shared", b"two");
  let Ok(three) = create(THREE, "alone", b"three");
  let files_2 = files.apply(&[one, two, three])?;
  let Ok(collisions) = files_2.collisions();
  let Ok(shared) = at("shared");

  assert_eq!(
    collisions,
    vec![Collision {
      at: shared,
      claimed_by: vec![ONE, TWO]
    }]
  );
  let read_one = files_2.read(ONE)?;
  assert_eq!(read_one, b"one");
  let read_two = files_2.read(TWO)?;
  assert_eq!(read_two, b"two");

  Ok(())
}

#[test]
fn a_change_that_fails_midway_changes_nothing() -> Result<(), FilesError> {
  let Ok(initial) = empty();
  let Ok(made) = create(ONE, "kept", b"kept");
  let files = initial.apply(&[made])?;
  let from = files.head(ONE)?;
  let Ok(moved) = at("moved");
  let Ok(added) = create(TWO, "added", b"added");

  let failed = files.apply(&[
    Operation::Rename {
      file: ONE,
      to: moved,
    },
    added,
    Operation::Modify {
      file: ONE,
      from,
      bytes: b"changed",
    },
    Operation::Delete { file: THREE },
  ]);

  assert!(matches!(failed, Err(FilesError::NotFound(THREE))));
  let Ok(kept) = at("kept");
  let path = files.path(ONE)?;
  assert_eq!(path, &kept);
  let read_one = files.read(ONE)?;
  assert_eq!(read_one, b"kept");
  assert_eq!(files.head(TWO), Err(FilesError::NotFound(TWO)));
  let Ok(stored) = files.hashes();
  assert_eq!(stored.len(), 1);

  Ok(())
}

#[test]
fn a_change_made_against_an_old_version_is_refused() -> Result<(), FilesError> {
  let Ok(files) = empty();
  let Ok(made) = create(ONE, "notes", b"first");
  let files_2 = files.apply(&[made])?;
  let from = files_2.head(ONE)?;
  let files_3 = files_2.apply(&[Operation::Modify {
    file: ONE,
    from,
    bytes: b"second",
  }])?;

  let stale = files_3.apply(&[Operation::Modify {
    file: ONE,
    from,
    bytes: b"third",
  }]);

  assert!(matches!(stale, Err(FilesError::StaleVersion(ONE))));

  Ok(())
}

#[test]
fn history_walks_parents_back_to_the_first_version_and_outlives_a_delete()
-> Result<(), FilesError> {
  let Ok(initial) = empty();
  let Ok(made) = create(ONE, "notes", b"first");
  let mut files = initial.apply(&[made])?;

  for bytes in [b"second".as_slice(), b"third".as_slice()] {
    let from = files.head(ONE)?;

    let changed = files.apply(&[Operation::Modify {
      file: ONE,
      from,
      bytes,
    }])?;

    files = changed;
  }

  check_files(&files)
}

#[cfg(test)]
fn check_files(files: &Files<Fnv>) -> Result<(), FilesError> {
  let removed = files.apply(&[Operation::Delete { file: ONE }])?;
  let history = removed.history(ONE)?;
  let mut read = Vec::new();

  for version in &history {
    let content = removed.content(version.content)?;
    read.push(content);
  }

  assert_eq!(
    read,
    vec![
      b"third".as_slice(),
      b"second".as_slice(),
      b"first".as_slice()
    ]
  );
  let parents: Vec<_> = history.iter().map(|version| version.parent).collect();
  let ids: Vec<_> = history
    .iter()
    .skip(1)
    .map(|version| Some(version.id))
    .chain([None])
    .collect();
  assert_eq!(parents, ids);
  assert_eq!(removed.read(ONE), Err(FilesError::Deleted(ONE)));

  Ok(())
}
