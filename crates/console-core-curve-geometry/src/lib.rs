//! Shared curve calculations use caller coordinates from console-core-geometry.
//! The separate Kurbo adapter serves document, vector and diagram renderers.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod bezier;
pub mod integration;
pub mod traversal;
