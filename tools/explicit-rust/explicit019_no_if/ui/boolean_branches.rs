// edition:2024

#![allow(dead_code)]

use std::cmp::Ordering;

enum Error {
    InvalidData,
}

fn folders(home: u32, work: u32) -> Result<(), Error> {
    (home != work)
        .then_some(())
        .ok_or(Error::InvalidData)?;
    Ok(())
}

fn disguised_equality(home: u32, work: u32) -> Result<(), Error> {
    match home.cmp(&work) {
        Ordering::Equal => Err(Error::InvalidData),
        Ordering::Less | Ordering::Greater => Ok(()),
    }
}

fn branches(ready: &bool) {
    let _ = ready.then(|| println!("start"));
    let _ = ready.then_some(42);
    let _ = ready.ok_or(Error::InvalidData);
    let _ = ready.ok_or_else(|| Error::InvalidData);
    let _ = bool::then(*ready, || 42);
    let convert = core::primitive::bool::then_some::<u8>;
    let _ = convert(*ready, 1);
    type Flag = bool;
    let _ = Flag::ok_or(*ready, Error::InvalidData);
    assert!(ready.then_some(42).is_some());
}

macro_rules! generated {
    ($input:expr) => { $input.then_some(1) };
}

struct Job;

impl Job {
    fn then(self, next: Job) -> Job { next }
    fn then_some(self, next: Job) -> Job { next }
}

fn method_resolution(value: Option<u32>) {
    let _ = generated!(true);
    let _ = Job.then(Job);
    let _ = Job::then_some(Job, Job);
    let _ = value.ok_or(Error::InvalidData);
    let _ = Option::ok_or_else(value, || Error::InvalidData);
    let _ = Ordering::Equal.then(Ordering::Greater);
}

macro_rules! choose {
    ($condition:expr) => { if $condition { 1 } else { 0 } };
}

fn indirect(ready: bool, input: Option<bool>) -> u8 {
    let _ = choose!(ready);
    let _ = match (ready, input) {
        (true, Some(_)) => 1,
        _ => 0,
    };
    let _ = match input {
        Some(false) => 0,
        Some(true) | None => 1,
    };
    match (ready, input) {
        (flag, Some(value)) => u8::from(flag) + u8::from(value),
        (_, None) => 0,
    }
}

fn threshold(order: &Ordering) -> u8 {
    match order {
        Ordering::Less => 1,
        _ => 0,
    }
}

fn direction(order: Ordering) -> i8 {
    match order {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

fn main() {}

fn lookup(rows: &[(&str, u8)], spoken: &str) -> Option<u8> {
    rows.iter().find_map(|&(named, command)| match named.cmp(spoken) {
        Ordering::Equal => Some(command),
        Ordering::Less => None,
        Ordering::Greater => None,
    })
}

fn split_arms(order: Ordering) -> u8 {
    match order {
        Ordering::Less => 1,
        Ordering::Equal => 2,
        Ordering::Greater => { 1 }
    }
}

enum Other { Less, Equal, Greater }

fn unrelated(order: Other) -> u8 {
    match order {
        Other::Less => 1,
        Other::Equal => 2,
        Other::Greater => 1,
    }
}
