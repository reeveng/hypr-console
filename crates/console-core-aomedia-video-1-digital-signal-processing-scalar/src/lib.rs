//! Shared AV1 digital signal processing interfaces and scalar kernels.
//!
//! Motion compensation works on borrowed sample views. Picture guards and
//! allocation belong to the decoder. All strides and positions are in samples.

#![no_std]
#![forbid(unsafe_code)]

pub mod cdef;
mod motion;
mod taps;

pub use motion::{
  EightTap, FilterFootprint, MotionCompensation, MotionScratch, PlaneMut, PlaneRef, Prediction,
  RowFilters, SCRATCH_COLUMNS, VerticalInput, WordTapDirection, apply, copy_pixels,
  copy_predictors, filter_word_tap_row, horizontal_windows, read_extent, scalar_vertical_put,
};
pub use taps::{TapTable, taps};
