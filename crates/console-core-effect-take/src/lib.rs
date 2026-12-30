//! One observation from a pull source. Only End is terminal.

#![no_std]
#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take<T> {
  Item(T),
  Pending,
  End,
}
