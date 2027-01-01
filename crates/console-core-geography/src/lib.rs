//! Geographic coordinates and solar position.
//! Latitude and longitude give one point in signed decimal degrees.

#![no_std]
#![forbid(unsafe_code)]

pub mod sun;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coordinates {
  pub latitude: Latitude,
  pub longitude: Longitude,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Latitude(pub f64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Longitude(pub f64);
