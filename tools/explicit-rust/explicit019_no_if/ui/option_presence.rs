// edition:2024

#![allow(dead_code)]

use std::option::Option::{None as Absent, Some as Present};

fn predicate(ready: bool) -> u8 {
    match ready.then_some(()) {
        Some(()) => 1,
        None => 0,
    }
}

fn wildcard(value: &Option<String>) -> u8 {
    match value {
        Absent => 0,
        Present(_) => 1,
    }
}

fn omitted_field(value: Option<u8>) -> u8 {
    match value {
        Option::Some(..) => 1,
        _ => 0,
    }
}

type Unit = ();

fn bound_unit(value: Option<Unit>) -> Unit {
    match value {
        Some(unit) => unit,
        None => (),
    }
}

fn inspect_value(value: Option<u8>) -> u8 {
    match value {
        Some(0) => 0,
        Some(_) => 1,
        None => 2,
    }
}

fn extract_value(value: Option<String>) -> String {
    match value {
        Some(text) => text,
        None => String::new(),
    }
}

fn struct_pattern(value: &Option<(u8, u8)>) -> u8 {
    match value {
        &Some { 0: (_, _) } => 1,
        &None {} => 0,
    }
}

enum LocalOption {
    Some(()),
    None,
}

fn local_variants(value: LocalOption) -> u8 {
    match value {
        LocalOption::Some(()) => 1,
        LocalOption::None => 0,
    }
}

fn main() {}
