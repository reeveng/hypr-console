use super::*;

const DIGITS: Choices<u8> = Choices(&[
  Variant {
    encoded: "zero",
    value: 0,
  },
  Variant {
    encoded: "one",
    value: 1,
  },
]);

#[test]
fn translation_checks_both_domains_and_names_the_failing_stage() {
  let short = Choices(&[Variant {
    encoded: "I",
    value: 1u8,
  }]);
  assert_eq!(DIGITS.translate("one", &short).as_deref(), Ok("I"));
  assert_eq!(short.translate("I", &DIGITS).as_deref(), Ok("one"));
  assert_eq!(
    DIGITS.translate("zero", &short),
    Err(TranslationError::Encode(Unknown::Value))
  );
  assert_eq!(
    DIGITS.translate("unknown", &short),
    Err(TranslationError::Decode(Unknown::Encoding))
  );

  let numbers = Integer(-1..=1);
  assert_eq!(
    numbers.translate_with("-1", &DIGITS, u8::try_from),
    Err(TranslationError::Convert(
      u8::try_from(-1).expect_err("negative digit")
    ))
  );
  assert_eq!(
    numbers
      .translate_with("1", &DIGITS, u8::try_from)
      .as_deref(),
    Ok("one")
  );
}

#[test]
fn order_and_equality_use_checked_values() {
  use core::cmp::Ordering;

  assert_eq!(DIGITS.compare(&0, &1), Ok(Ordering::Less));
  assert_eq!(DIGITS.compare(&1, &0), Ok(Ordering::Greater));
  assert_eq!(DIGITS.compare(&1, &1), Ok(Ordering::Equal));
  assert_eq!(DIGITS.equivalent(&1, &0), Ok(Equivalence::Different));
  assert_eq!(DIGITS.equivalent(&1, &1), Ok(Equivalence::Equal));

  for (left, right) in [(0, 2), (2, 0), (2, 2)] {
    assert_eq!(DIGITS.compare(&left, &right), Err(Unknown::Value));
    assert_eq!(DIGITS.equivalent(&left, &right), Err(Unknown::Value));
  }
}

#[test]
fn absence_and_invalid_input_are_different() {
  assert_eq!(DIGITS.decode_or(None, 1), Ok(1));
  assert_eq!(DIGITS.decode_or(Some("zero"), 1), Ok(0));
  assert_eq!(DIGITS.decode_or(Some(""), 1), Err(Unknown::Encoding));
  assert_eq!(DIGITS.encode(&2), Err(Unknown::Value));
}

#[test]
fn every_advertised_choice_round_trips() {
  let Ok(items) = DIGITS.describe();

  for item in items {
    assert_eq!(DIGITS.decode(item.encoded), Ok(item.value));
    assert_eq!(DIGITS.encode(&item.value).as_deref(), Ok(item.encoded));
  }
}

#[test]
fn unknown_inputs_are_checked_on_the_correct_side() {
  assert_eq!(DIGITS.validate(&1u8), Ok(&1));
  assert_eq!(DIGITS.asserts(&2u8), Err(Rejected::Invalid(Unknown::Value)));
  assert_eq!(DIGITS.asserts(&"one"), Err(Rejected::WrongValueType));
  assert_eq!(DIGITS.is(&1u8), Ok(Membership::Member));
  assert_eq!(DIGITS.is(&2u8), Ok(Membership::Outside));
  assert_eq!(DIGITS.decode_unknown(&"one").run(&mut ()), Ok(1));
  assert_eq!(
    DIGITS.decode_unknown(&String::from("zero")).run(&mut ()),
    Ok(0)
  );
  assert_eq!(
    DIGITS.decode_unknown(&2u8).run(&mut ()),
    Err(Rejected::WrongEncodedType)
  );
  assert_eq!(
    DIGITS.encode_unknown(&1u8).run(&mut ()).as_deref(),
    Ok("one")
  );
  assert_eq!(
    DIGITS.encode_unknown(&"one").run(&mut ()),
    Err(Rejected::WrongValueType)
  );
  assert_eq!(DIGITS.decode_or(None, 2), Err(Unknown::Value));
}

struct Lookup;

struct Dictionary {
  value: Option<u8>,
  written: Option<u8>,
}

impl Schema for Lookup {
  type Value = u8;
  type Encoded = str;
  type Requirements = Dictionary;
  type Error = Unknown;
  type Description = &'static str;

  fn describe(&self) -> Result<Self::Description, Never> {
    Ok("digit")
  }

  fn check(&self, value: &u8) -> Result<(), Unknown> {
    DIGITS.check(value)
  }

  fn read(&self, encoded: &str, names: &mut Dictionary) -> Result<u8, Unknown> {
    match encoded {
      "digit" => names.value.take().ok_or(Unknown::Encoding),
      _ => Err(Unknown::Encoding),
    }
  }

  fn write(&self, value: &u8, names: &mut Dictionary) -> Result<String, Unknown> {
    names.written = Some(*value);
    Ok(String::from("digit"))
  }
}

#[test]
fn translation_is_deferred_and_invalid_values_never_reach_the_writer() {
  let mut names = Dictionary {
    value: Some(1),
    written: None,
  };
  let transfer = Lookup.translate_effect("digit", &Lookup, Ok::<_, Never>);
  assert_eq!(names.value, Some(1));
  assert_eq!(transfer.run(&mut names).as_deref(), Ok("digit"));
  assert_eq!(names.written, Some(1));

  names.written = None;
  names.value = Some(2);
  assert_eq!(
    Lookup
      .translate_effect("digit", &Lookup, |_| Ok::<_, Never>(0))
      .run(&mut names),
    Err(TranslationError::Decode(Unknown::Value))
  );
  names.value = Some(0);
  assert_eq!(
    Lookup
      .translate_effect("digit", &Lookup, |_| Ok::<_, Never>(2))
      .run(&mut names),
    Err(TranslationError::Encode(Unknown::Value))
  );
  assert_eq!(names.written, None);
}

#[test]
fn contextual_effects_check_service_results_and_reject_invalid_writes_before_io() {
  let mut names = Dictionary {
    value: Some(1),
    written: None,
  };
  let deferred = Lookup.decode_effect("digit");
  assert_eq!(names.value, Some(1));
  assert_eq!(deferred.run(&mut names), Ok(1));
  assert_eq!(
    Lookup.decode_effect("digit").run(&mut names),
    Err(Unknown::Encoding)
  );
  names.value = Some(2);
  assert_eq!(
    Lookup.decode_unknown(&"digit").run(&mut names),
    Err(Rejected::Invalid(Unknown::Value))
  );
  assert_eq!(
    Lookup.encode_unknown(&2u8).run(&mut names),
    Err(Rejected::Invalid(Unknown::Value))
  );
  assert_eq!(names.written, None);
  assert_eq!(
    Lookup.encode_effect(&1).run(&mut names).as_deref(),
    Ok("digit")
  );
  assert_eq!(names.written, Some(1));
}

#[test]
fn scalar_tools_share_the_same_choice_domain() {
  let Ok(shape) = DIGITS.shape();
  assert_eq!(
    shape.json_schema().as_deref(),
    Ok(
      r#"{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"string","enum":["zero","one"]}"#
    )
  );
  assert_eq!(DIGITS.arbitrary().run(&mut [3].into_iter()), Ok(1));
  assert_eq!(DIGITS.pretty(&1).as_deref(), Ok("one"));
  assert_eq!(DIGITS.equivalent(&1, &0), Ok(Equivalence::Different));
  assert_eq!(DIGITS.equivalent(&2, &2), Err(Unknown::Value));
}

#[test]
fn malformed_domains_cannot_generate_an_adapter_or_consume_entropy() {
  let empty: Choices<u8> = Choices(&[]);
  let Ok(shape) = empty.shape();
  assert_eq!(shape.standard_schema_v1(), Err(InvalidShape::EmptyDomain));
  let mut words = [22].into_iter();
  assert_eq!(
    empty.arbitrary().run(&mut words),
    Err(Generation::Draw(traversal::Failure::Operation(
      DrawError::Invalid(InvalidShape::EmptyDomain)
    )))
  );
  assert_eq!(words.next(), Some(22));
  let reversed = Shape::Scalar(Domain::Integer { min: 2, max: 1 });
  assert_eq!(reversed.json_schema(), Err(InvalidShape::ReversedBounds));
}

#[test]
fn explicit_absence_is_distinct_from_missing_input() {
  let timeout = Optional(Sentinel {
    schema: Unsigned(1..=600),
    none: "never",
  });
  assert_eq!(timeout.decode(&None), Ok(None));
  assert_eq!(timeout.decode(&Some(String::from("never"))), Ok(Some(None)));
  assert_eq!(
    timeout.decode(&Some(String::from("10"))),
    Ok(Some(Some(10)))
  );
  assert_eq!(
    timeout.decode(&Some(String::from("0"))),
    Err(SentinelError::Inner(InvalidInteger::OutOfRange))
  );
  assert_eq!(laws::round_trip(&timeout, &Some(None)), Ok(()));
}

#[test]
fn explicit_values_cannot_be_silently_encoded_as_absence() {
  let timeout = Sentinel {
    schema: Unsigned(0..=60),
    none: "0",
  };
  assert_eq!(timeout.decode("0"), Ok(None));
  assert_eq!(timeout.encode(&Some(0)), Err(SentinelError::Reserved));
  assert_eq!(laws::round_trip(&timeout, &Some(1)), Ok(()));
}

#[test]
fn structural_collections_preserve_error_paths_and_canonical_order() {
  let schema = Integer(1..=3);
  let words = ["1", "2", "3", "2"].map(String::from);
  assert_eq!(
    List(schema.clone()).decode(&words),
    Ok(alloc::vec![1, 2, 3, 2])
  );
  let set = Set(schema.clone());
  assert_eq!(laws::idempotent(&set, &words), Ok(()));
  assert_eq!(
    List(schema.clone()).decode(&["1", "5"].map(String::from)),
    Err(At {
      at: 1,
      error: InvalidInteger::OutOfRange
    })
  );
  let fields = Assignments::from([(String::from("invalid"), String::from("x"))]);
  assert_eq!(
    Map(schema).decode(&fields),
    Err(At {
      at: String::from("invalid"),
      error: InvalidInteger::Syntax
    })
  );
}

#[test]
fn nested_maps_translate_each_list_and_preserve_empty_entries() {
  use alloc::{collections::BTreeMap, vec};

  let words = Map(List(DIGITS));
  let digits = Map(List(Choices(&[
    Variant {
      encoded: "0",
      value: 0u8,
    },
    Variant {
      encoded: "1",
      value: 1u8,
    },
  ])));
  let input = BTreeMap::from([
    (
      String::from("sequence"),
      alloc::vec::Vec::from(["one", "zero", "one"].map(String::from)),
    ),
    (String::from("empty"), vec![]),
  ]);
  let output = BTreeMap::from([
    (
      String::from("sequence"),
      alloc::vec::Vec::from(["1", "0", "1"].map(String::from)),
    ),
    (String::from("empty"), vec![]),
  ]);

  assert_eq!(words.translate(&input, &digits).as_ref(), Ok(&output));
  assert_eq!(digits.translate(&output, &words), Ok(input));
}

#[test]
fn nested_maps_report_the_key_and_index_on_read_check_and_write_failures() {
  use alloc::{collections::BTreeMap, vec};

  let fields = Map(List(Sentinel {
    schema: Unsigned(0..=2),
    none: "0",
  }));
  let key = String::from("limits");
  let failure = |error| At {
    at: key.clone(),
    error: At { at: 1, error },
  };
  let input = BTreeMap::from([(key.clone(), vec![String::from("1"), String::from("bad")])]);
  assert_eq!(
    fields.decode(&input),
    Err(failure(SentinelError::Inner(InvalidInteger::Syntax)))
  );
  let invalid = BTreeMap::from([(key.clone(), vec![Some(1), Some(3)])]);
  assert_eq!(
    fields.encode(&invalid),
    Err(failure(SentinelError::Inner(InvalidInteger::OutOfRange)))
  );
  let reserved = BTreeMap::from([(key.clone(), vec![Some(1), Some(0)])]);
  assert_eq!(
    fields.encode(&reserved),
    Err(failure(SentinelError::Reserved))
  );
}

#[test]
fn schema_selection_and_refinements_apply_in_both_directions() {
  let limits = Dependent {
    first: Integer(0..=100),
    select: |low| Ok(Integer(0..=*low)),
  };
  let ordered = Refine {
    schema: limits,
    rule: |pair| (pair.0 != pair.1).then_some(()).ok_or("equal thresholds"),
  };
  assert_eq!(laws::round_trip(&ordered, &(30, 10)), Ok(()));
  assert_eq!(
    ordered.decode(&(String::from("10"), String::from("20"))),
    Err(Conversion::Source(Either::Right(
      InvalidInteger::OutOfRange
    )))
  );
  assert_eq!(
    ordered.encode(&(10, 10)),
    Err(Conversion::Rule("equal thresholds"))
  );
  assert_eq!(
    ordered.encode(&(10, 20)),
    Err(Conversion::Source(Either::Right(
      InvalidInteger::OutOfRange
    )))
  );
}

#[test]
fn transformations_and_annotations_preserve_the_underlying_constraints() {
  let annotated = Annotated {
    schema: Integer(0..=100),
    metadata: "percent",
  };
  assert_eq!(annotated.describe(), Ok((0..=100, "percent")));
  let schema = Transform {
    schema: annotated,
    forward: |n| u8::try_from(n).map_err(|_| "range"),
    backward: |n| Ok(i32::from(*n)),
  };
  assert_eq!(schema.decode("+15"), Ok(15));
  assert_eq!(
    schema.encode(&101),
    Err(Conversion::Source(InvalidInteger::OutOfRange))
  );
  assert_eq!(laws::idempotent(&schema, "+15"), Ok(()));
}

#[test]
fn ambiguous_unions_are_rejected_on_input_and_output() {
  let either = Union(Integer(0..=10), Integer(10..=20));
  assert_eq!(either.decode("8"), Ok(Either::Left(8)));
  assert_eq!(either.decode("14"), Ok(Either::Right(14)));
  assert_eq!(either.decode("10"), Err(Alternatives::Ambiguous));
  assert_eq!(
    either.encode(&Either::Right(10)),
    Err(Alternatives::Ambiguous)
  );
}

#[test]
fn migrations_cannot_skip_output_validation_or_overwrite_future_versions() {
  let schema = Versioned {
    version: 2,
    schema: Integer(0..=100),
    migrate: |version, _, _| match version {
      1 => Ok(40),
      _ => Ok(-1),
    },
  };
  let mut old = Revision {
    version: 1,
    data: String::from("forty"),
  };
  assert_eq!(laws::idempotent(&schema, &old), Ok(()));
  assert_eq!(schema.decode(&old), Ok(40));
  old.version = 0;
  assert_eq!(
    schema.decode(&old),
    Err(VersionError::Invalid(InvalidInteger::OutOfRange))
  );
  old.version = 3;
  assert_eq!(schema.decode(&old), Err(VersionError::Future(3)));
}
