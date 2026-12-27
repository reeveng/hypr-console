//! Identities survive reconnects. A grant is only meaningful in the live
//! table of the authenticated caller and is never an identity on the wire.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Device(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operation(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct User(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program(pub u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Surface(pub u64);
