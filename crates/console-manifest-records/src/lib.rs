//! Deployment manifests, machine definitions, file modes and generation records.
//!
//! The engine and other readers share the same interpretation of `desktop.conf`,
//! `machines.conf` and installed generations. The `console` command handles
//! building and installation.

pub mod generations;
pub mod machines;
pub mod manifest;
pub mod modes;
pub mod unapplied;
