use super::*;
use alloc::vec::Vec;
use core::{cell::Cell, cmp::Ordering};

struct Letter<'a>(&'a Cell<Vec<u8>>);

#[derive(Debug, PartialEq, Eq)]
struct InvalidLetter(u8);

impl Schema for Letter<'_> {
  type Value = u8;
  type Encoded = u8;
  type Requirements = ();
  type Error = InvalidLetter;
  type Description = ();

  fn describe(&self) -> Result<(), Never> {
    Ok(())
  }

  fn check(&self, value: &u8) -> Result<(), InvalidLetter> {
    let mut checked = self.0.take();
    checked.push(*value);
    self.0.set(checked);

    match *value {
      b'A'..=b'Z' | b'a'..=b'z' => Ok(()),
      other => Err(InvalidLetter(other)),
    }
  }

  fn read(&self, input: &u8, _: &mut ()) -> Result<u8, InvalidLetter> {
    Ok(*input)
  }

  fn write(&self, value: &u8, _: &mut ()) -> Result<u8, InvalidLetter> {
    Ok(*value)
  }

  fn order_of_valid(&self, left: &u8, right: &u8) -> Result<Ordering, Never> {
    Ok(left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase()))
  }

  fn equivalence_of_valid(&self, left: &u8, right: &u8) -> Result<Equivalence, Never> {
    self.equivalence_from_order(left, right)
  }
}

#[test]
fn comparison_is_deferred_and_invalid_values_stop_before_mapping() {
  let checks = Cell::new(Vec::new());
  let letters = Letter(&checks);
  let pending = letters.equivalent_effect(&b'a', &b'A');
  assert_eq!(checks.take().as_slice(), b"");
  assert_eq!(pending.run(&mut ()), Ok(Equivalence::Equal));
  assert_eq!(checks.take().as_slice(), b"aA");
  assert_eq!(
    letters.compare_effect(&b'a', &b'B').run(&mut ()),
    Ok(Ordering::Less)
  );
  let rejected = letters.compare_effect(&0, &1).map(|_| ());
  assert_eq!(checks.take().as_slice(), b"aB");
  assert_eq!(rejected.run(&mut ()), Err(InvalidLetter(0)));
  assert_eq!(checks.take().as_slice(), b"\0");
}

#[test]
fn lookups_use_the_decorated_schema_and_stop_at_the_decisive_row() {
  let checks = Cell::new(Vec::new());
  let letters = Annotated {
    schema: Letter(&checks),
    metadata: "letter",
  };
  let rows = [(b'A', 1), (b'a', 2), (0, 3)];
  let first = letters.first_by_key(&rows, &b'a', |row| &row.0);
  assert_eq!(checks.take().as_slice(), b"");
  assert_eq!(first.run(&mut ()), Ok(rows.first()));
  assert_eq!(checks.take().as_slice(), b"aA");
  let only = letters.unique_by_key(&rows, &b'a', |row| row.0);
  assert_eq!(only.run(&mut ()), Ok(None));
  assert_eq!(checks.take().as_slice(), b"aAa");
  let absent = letters.first_by_key(&rows, &b'b', |row| row.0);
  assert_eq!(absent.run(&mut ()), Err(InvalidLetter(0)));
  let empty = letters.unique_by_key(&[], &1, |key: &u8| *key);
  assert_eq!(empty.run(&mut ()), Err(InvalidLetter(1)));
  assert_eq!(letters.compare(&b'A', &b'a'), Ok(Ordering::Equal));
}

#[test]
fn first_in_returns_the_original_value_and_skips_unvisited_invalid_values() {
  let checks = Cell::new(Vec::new());
  let letters = Letter(&checks);
  let values = [b'A', b'a', 0];
  let pending = letters.first_in(&values, &b'a');
  assert_eq!(checks.take().as_slice(), b"");
  assert_eq!(pending.run(&mut ()), Ok(values.first()));
  assert_eq!(checks.take().as_slice(), b"aA");
  assert_eq!(
    letters.first_in(&values, &b'z').run(&mut ()),
    Err(InvalidLetter(0))
  );
  assert_eq!(checks.take().as_slice(), b"zAa\0");
}

#[test]
fn position_uses_domain_equality_before_mapping_to_a_ui_result() {
  let checks = Cell::new(Vec::new());
  let letters = Letter(&checks);
  let rows = [b'B', b'A', b'a', 0];
  let selected = letters
    .position_by_key(&rows, &b'a', |row| row)
    .map(|position| position.map(|index| ("selected", index)));

  assert_eq!(checks.take().as_slice(), b"");
  assert_eq!(selected.run(&mut ()), Ok(Some(("selected", 1))));
  assert_eq!(checks.take().as_slice(), b"aBA");
}

#[test]
fn ordered_keys_agree_on_equality_in_both_directions() {
  let checks = Cell::new(Vec::new());
  let letters = Letter(&checks);
  assert_eq!(
    laws::order_agreement(&letters, &b'A', &0),
    Err(laws::Violation::Invalid(InvalidLetter(0)))
  );
  assert_eq!(checks.take().as_slice(), b"A\0");

  for left in b"AZaz" {
    for right in b"AZaz" {
      assert_eq!(laws::order_agreement(&letters, left, right), Ok(()));
    }
  }
}

#[test]
fn producing_an_output_requires_valid_equivalent_inputs() {
  let checks = Cell::new(Vec::new());
  let letters = Letter(&checks);
  let output = Cell::new(None);
  let produce = || {
    output.set(Some("selected"));
    "selected"
  };
  assert_eq!(letters.when_equivalent(&b'A', &b'b', produce), Ok(None));
  assert_eq!(
    letters.when_equivalent(&0, &b'A', produce),
    Err(InvalidLetter(0))
  );
  assert_eq!(output.get(), None);
  assert_eq!(
    letters.when_equivalent(&b'A', &b'a', produce),
    Ok(Some("selected"))
  );
  assert_eq!(output.get(), Some("selected"));
}

#[test]
fn matching_keeps_the_decoded_value_and_distinguishes_invalid_inputs() {
  let checks = Cell::new(Vec::new());
  let letters = Letter(&checks);
  let pending = letters.decode_matching_effect(&b'A', &b'a');
  assert_eq!(checks.take().as_slice(), b"");
  assert_eq!(pending.run(&mut ()), Ok(Some(b'A')));
  assert_eq!(checks.take().as_slice(), b"aA");
  assert_eq!(
    letters.decode_matching_effect(&b'B', &b'a').run(&mut ()),
    Ok(None)
  );
  assert_eq!(
    letters.decode_matching_effect(&0, &b'a').run(&mut ()),
    Err(InvalidLetter(0))
  );
  assert_eq!(
    letters.decode_matching_effect(&0, &1).run(&mut ()),
    Err(InvalidLetter(1))
  );
  assert_eq!(checks.take().as_slice(), b"aBa\0\x01");
}

#[test]
fn extrema_validate_once_and_respect_domain_order_and_ties() {
  let checks = Cell::new(Vec::new());
  let letters = Letter(&checks);
  let rows = [(b'b', 1), (b'A', 2), (b'a', 3), (b'B', 4)];
  let minimum = letters.minimum_by_key(&rows, |row| &row.0);
  assert_eq!(checks.take().as_slice(), b"");
  assert_eq!(minimum.run(&mut ()), Ok(rows.get(1)));
  assert_eq!(checks.take().as_slice(), b"bAaB");
  let maximum = letters.maximum_by_key(&rows, |row| row.0);
  assert_eq!(maximum.run(&mut ()), Ok(rows.last()));
  assert_eq!(checks.take().as_slice(), b"bAaB");
  assert_eq!(
    letters.maximum_by_key(&[], |key: &u8| *key).run(&mut ()),
    Ok(None)
  );
  assert_eq!(checks.take().as_slice(), b"");
  let invalid = [b'a', 1, b'c'];
  let rejected = letters.minimum_by_key(&invalid, |key| *key);
  assert_eq!(rejected.run(&mut ()), Err(InvalidLetter(1)));
  assert_eq!(checks.take().as_slice(), b"a\x01");
}

#[test]
fn refinements_defaults_and_versions_keep_the_inner_comparison() {
  let checks = Cell::new(Vec::new());
  let letters = Refine {
    schema: Letter(&checks),
    rule: |letter| match letter {
      b'x' | b'X' => Err(InvalidLetter(*letter)),
      _accepted => Ok(()),
    },
  };
  let current = Versioned {
    schema: WithDefault {
      schema: letters,
      fallback: b'a',
    },
    version: 1,
    migrate: |_version, _encoded, _context| Err(Conversion::Rule(InvalidLetter(0))),
  };
  let mapped = current.compare_effect(&b'a', &b'B').map(Ordering::reverse);
  assert_eq!(checks.take().as_slice(), b"");
  assert_eq!(mapped.run(&mut ()), Ok(Ordering::Greater));
  assert_eq!(checks.take().as_slice(), b"aB");
  assert_eq!(current.equivalent(&b'A', &b'a'), Ok(Equivalence::Equal));
  assert_eq!(
    current.compare(&b'x', &b'A'),
    Err(VersionError::Invalid(Conversion::Rule(InvalidLetter(b'x'))))
  );
  assert_eq!(checks.take().as_slice(), b"Aax");
}

#[test]
fn a_record_checks_the_exact_encoding_after_normalization() {
  let fields = [Integer(1..=9)];
  let record = Struct {
    fields: &fields,
    key: |_| Ok("priority"),
  };
  let input = Assignments::from([(String::from("priority"), String::from("01"))]);
  let expected = Assignments::from([(String::from("priority"), String::from("1"))]);
  assert!(matches!(
    record.check(&input),
    Err(RecordError::NonCanonical(_))
  ));
  assert!(matches!(record.decode(&input), Ok(value) if value == expected));
  assert!(matches!(record.check(&expected), Ok(())));
}
