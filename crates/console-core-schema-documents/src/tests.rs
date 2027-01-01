use super::*;

use console_core_schema::{At, InvalidInteger, List, Map, Unsigned};

#[test]
fn bare_keys_keep_only_the_allowed_ascii_spelling() {
  assert_eq!(toml_key("key-0_F"), Ok(String::from("key-0_F")));
  assert_eq!(toml_key(""), Ok(String::from("\"\"")));
  assert_eq!(toml_key("foo.bar"), Ok(String::from("\"foo.bar\"")));
}

#[test]
fn scalar_fields_are_checked_in_both_directions() -> Result<(), Error<At<String, InvalidInteger>>>
{
  let table = Toml {
    table: "one.table",
    schema: Map(Unsigned(1..=99)),
  };
  let changes = BTreeMap::from([("a.b".to_owned(), 25)]);
  let encoded = table.encode(&changes)?;
  assert_eq!(encoded, "[\"one.table\"]\n\"a.b\" = \"25\"\n");
  assert_eq!(table.decode(&encoded), Ok(changes));
  assert!(matches!(
    table.decode("[\"one.table\"]\nx = '100'"),
    Err(Error::Schema(_))
  ));
  let invalid = BTreeMap::from([("x".to_owned(), 0)]);
  assert!(matches!(table.merge("", &invalid), Err(Error::Schema(_))));
  Ok(())
}

#[test]
fn string_fields_escape_values_and_keys() -> Result<(), Error<At<String, Never>>> {
  let strings = Toml {
    table: "words",
    schema: Map(Text::<Never>(|_| Ok(()))),
  };
  let special = BTreeMap::from([("a\n".to_owned(), "x\n\"\\y".to_owned())]);
  let (merged, values) = strings.merge("[words]", &special)?;
  assert_eq!(values, special);
  assert_eq!(merged, "[words]\n\"a\\u000A\" = \"x\\u000A\\\"\\\\y\"");
  Ok(())
}

#[test]
fn only_the_requested_values_change() -> Result<(), Error<At<String, At<u64, Never>>>> {
  let table = Toml {
    table: "jobs",
    schema: Map(List(Text::<Never>(|_| Ok(())))),
  };
  let edits = table.decode("[jobs]\nmenu=''\nsettings=['ctrl + p', 'x']")?;

  for local in [
    "[jobs] # kept\n'menu' = [\n 'a',\n 'b'\n] # note\n'app.foo.menu' = 'x'\n",
    "jobs = { menu = 'a' } # kept\n",
    "jobs = {} # kept\n",
    "jobs.menu = 'b' # kept\n",
    "[jobs] # kept\n",
    "# kept\n",
  ] {
    let source = format!("{local}[other]\nkey = 'menu = 1'\n");
    let (updated, tasks) = table.merge(&source, &edits)?;
    assert!(updated.ends_with("[other]\nkey = 'menu = 1'\n") || updated.starts_with(&source));
    assert!(updated.contains("# kept"));
    assert_eq!(
      updated.contains(" # note\n'app.foo.menu' = 'x'"),
      local.contains("# note")
    );

    for (job, bindings) in &edits {
      assert_eq!(tasks.get(job), Some(bindings));
    }

    let (retry, _) = table.merge(&updated, &edits)?;
    assert_eq!(retry, updated);
  }

  Ok(())
}
