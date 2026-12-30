//! Bound a synchronous provider turn by both local and global admission.
#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_partitioned_semaphore::{Partitions, Refused};
use console_core_state_machine::portable::Effect;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Refused(Refused),
  Operation(E),
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<const N: usize, R: ?Sized, A, E>(
  limits: &Partitions<N>,
  partition: u32,
  work: impl Effect<A, E, R>,
) -> impl Effect<A, Failure<E>, R> {
  move |provider: &mut R| {
    let _admitted = Partitions::acquire(partition)
      .run(&mut { limits })
      .map_err(Failure::Refused)?;
    work.run(provider).map_err(Failure::Operation)
  }
}
