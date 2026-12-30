//! Select the first value a row supplies. A step can skip the row, supply
//! a value, or fail. Only a skip authorizes inspecting the next row.

use super::{Borrow, Effect, Equivalence, Identity, Never, Schema};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection<T> {
  Skip,
  Take(T),
}

#[doc = "Run at most one effect per row in order. Dropping the unrun effect does no work."]
#[must_use = "run the selection with its provider"]
pub fn select_first<'a, Row, T, E, C: ?Sized, Work: Effect<Selection<T>, E, C>>(
  rows: &'a [Row],
  select: impl Fn(&'a Row) -> Work,
) -> impl Effect<Option<T>, E, C> {
  move |context: &mut C| {
    for row in rows {
      let decision = select(row).run(context)?;

      match decision {
        Selection::Skip => continue,
        Selection::Take(value) => return Ok(Some(value)),
      }
    }

    Ok(None)
  }
}

pub(super) enum Extreme {
  Minimum,
  Maximum,
}

#[must_use = "run to select a row using the schema's order"]
pub(super) fn extreme<'a, S: Schema + ?Sized, Row, K: Borrow<S::Value>>(
  schema: &S,
  rows: &'a [Row],
  key: impl Fn(&'a Row) -> K,
  extreme: Extreme,
) -> impl Effect<Option<&'a Row>, S::Error, S::Requirements>
where
  S::Value: Ord,
{
  use core::cmp::Ordering::{Equal, Greater, Less};

  move |_: &mut S::Requirements| {
    let (mut selected, rest) = match rows.split_first() {
      Some(parts) => parts,
      None => return Ok(None),
    };
    let mut best = key(selected);
    schema.check(best.borrow())?;

    for row in rest {
      let candidate = key(row);
      schema.check(candidate.borrow())?;
      let Ok(order) = schema.order_of_valid(candidate.borrow(), best.borrow());

      match (&extreme, order) {
        (Extreme::Minimum, Less) | (Extreme::Maximum, Greater | Equal) => {
          selected = row;
          best = candidate;
        }
        (Extreme::Minimum, Greater | Equal) | (Extreme::Maximum, Less) => {}
      }
    }

    Ok(Some(selected))
  }
}

pub(super) enum Matches {
  First,
  Unique,
}

#[must_use = "run to check keys using the supplied schema"]
pub(super) fn lookup<'a, S: Schema + ?Sized, Row, K: Borrow<S::Value>>(
  schema: &S,
  rows: &'a [Row],
  wanted: &S::Value,
  key: impl Fn(&'a Row) -> K,
  matches: Matches,
) -> impl Effect<Option<(u64, &'a Row)>, S::Error, S::Requirements>
where
  S::Value: PartialEq,
{
  move |_: &mut S::Requirements| {
    schema.check(wanted)?;
    let mut found = None;

    for (position, row) in (0u64..).zip(rows) {
      let projected = key(row);
      let candidate = projected.borrow();
      schema.check(candidate)?;
      let Ok(relation) = schema.equivalence_of_valid(candidate, wanted);

      match (&matches, relation, found) {
        (Matches::First | Matches::Unique, Equivalence::Different, None | Some(_)) => continue,
        (Matches::First, Equivalence::Equal, None | Some(_)) => return Ok(Some((position, row))),
        (Matches::Unique, Equivalence::Equal, None) => found = Some((position, row)),
        (Matches::Unique, Equivalence::Equal, Some(_)) => return Ok(None),
      }
    }

    Ok(found)
  }
}

#[doc = "Borrow the first row using the identity schema for its borrowed key."]
#[must_use = "run the lookup to borrow the selected row"]
pub fn first_by_key<'a: 'k, 'k, Row, Key: PartialEq + ?Sized>(
  rows: &'a [Row],
  wanted: &'k Key,
  key: impl Fn(&Row) -> &Key,
) -> impl Effect<Option<&'a Row>, Never, ()> {
  move |context: &mut ()| {
    Identity::<&Key>::SCHEMA
      .first_by_key(rows, &wanted, |row| -> &'k Key { key(row) })
      .run(context)
  }
}

#[doc = "Borrow the only matching row using the identity schema for its borrowed key."]
#[must_use = "run the lookup to borrow the selected row"]
pub fn unique_by_key<'a: 'k, 'k, Row, Key: PartialEq + ?Sized>(
  rows: &'a [Row],
  wanted: &'k Key,
  key: impl Fn(&Row) -> &Key,
) -> impl Effect<Option<&'a Row>, Never, ()> {
  move |context: &mut ()| {
    Identity::<&Key>::SCHEMA
      .unique_by_key(rows, &wanted, |row| -> &'k Key { key(row) })
      .run(context)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::string::String;
  use alloc::vec::Vec;

  #[test]
  fn selected_rows_outlive_a_temporary_search_key() {
    let rows = [("one", 1), ("two", 2)];
    let (first, unique) = {
      let word = String::from("two");
      let Ok(first) = first_by_key(&rows, word.as_str(), |row| row.0).run(&mut ());
      let Ok(unique) = unique_by_key(&rows, word.as_str(), |row| row.0).run(&mut ());
      (first, unique)
    };

    assert_eq!(first, rows.last());
    assert_eq!(unique, rows.last());
  }

  #[test]
  fn positions_stop_at_the_first_match_and_propagate_rejected_keys() {
    use crate::{InvalidInteger, Unsigned};

    let range = Unsigned(1..=4);
    let rows = [4, 2, 2, 9];
    assert_eq!(
      range.position_by_key(&rows, &2, |key| key).run(&mut ()),
      Ok(Some(1))
    );
    assert_eq!(
      range.position_by_key(&rows, &3, |key| key).run(&mut ()),
      Err(InvalidInteger::OutOfRange)
    );
    assert_eq!(
      range.position_by_key(&[4, 2], &3, |key| key).run(&mut ()),
      Ok(None)
    );
    assert_eq!(
      range.position_by_key(&[], &0, |key: &u32| key).run(&mut ()),
      Err(InvalidInteger::OutOfRange)
    );
  }

  #[test]
  fn borrowed_keys_select_the_first_row_without_sorting() {
    let rows = [("z", 1), ("a", 2), ("z", 3)];
    assert_eq!(
      first_by_key(&rows, "z", |row| row.0).run(&mut ()),
      Ok(rows.first())
    );
    assert_eq!(
      first_by_key(&rows, &2, |row| &row.1).run(&mut ()),
      Ok(Some(&("a", 2)))
    );
    assert_eq!(
      first_by_key(&rows, "other", |row| row.0).run(&mut ()),
      Ok(None)
    );
  }

  #[derive(Debug, PartialEq, Eq)]
  enum Failure {
    Refused,
  }

  #[must_use = "run the inspection to record the visited row"]
  fn inspect(row: &u8) -> impl Effect<Selection<u8>, Failure, Vec<u8>> {
    move |seen: &mut Vec<u8>| {
      seen.push(*row);

      match row {
        0 => Ok(Selection::Skip),
        1 => Err(Failure::Refused),
        value => Ok(Selection::Take(*value)),
      }
    }
  }

  #[test]
  fn a_failure_or_selection_ends_the_search_and_a_fresh_run_can_recover() {
    let mut seen = Vec::new();
    let pending = select_first(&[0, 1, 2], inspect);
    assert_eq!(seen.as_slice(), &[]);
    assert_eq!(pending.run(&mut seen), Err(Failure::Refused));
    assert_eq!(seen.as_slice(), &[0, 1]);
    seen.clear();
    assert_eq!(
      select_first(&[0, 2, 1], inspect).run(&mut seen),
      Ok(Some(2))
    );
    assert_eq!(seen.as_slice(), &[0, 2]);
    assert_eq!(select_first(&[], inspect).run(&mut seen), Ok(None));
  }
}
