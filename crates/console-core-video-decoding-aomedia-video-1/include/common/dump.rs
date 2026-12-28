#![forbid(unsafe_code)]

use crate::include::common::bitdepth::BitDepth;
use crate::src::owned_recon::ReconDst;
use crate::src::strided::Strided;
use console_core_geometry::Size;
use console_core_number_conversion::{checked_index, checked_offset};
use console_core_pixel_buffers::RowLayout;
use core::fmt::Display;
use std::io::{self, Write};

fn write_pixel_row<BD: BitDepth>(out: &mut impl io::Write, row: &[BD::Pixel]) -> io::Result<()> {
  for &pixel in row {
    write!(out, " {}", BD::display(pixel))?;
  }

  writeln!(out)
}

fn pixel_row_step(size: Size<u64>, stride: u64) -> Result<u64, console_core_never::Never> {
  Ok(match size.height {
    1 => size.width,
    _ => stride,
  })
}

fn dump_laid_out_pixel_rows<BD: BitDepth>(
  out: &mut impl io::Write,
  buf: &[BD::Pixel],
  size: Size<u64>,
  stride: u64,
) -> io::Result<()> {
  let Ok(row_step) = pixel_row_step(size, stride);
  let signed_step = i64::try_from(row_step).map_err(|_too_wide| io::ErrorKind::InvalidInput)?;
  let layout =
    RowLayout::new(size, 0, signed_step).map_err(|_layout| io::ErrorKind::InvalidInput)?;
  let rows = layout
    .rows(buf)
    .map_err(|_bounds| io::ErrorKind::UnexpectedEof)?;

  for row in rows {
    write_pixel_row::<BD>(out, row)?;
  }

  Ok(())
}

fn pixel_rows<BD: BitDepth>(
  out: &mut impl io::Write,
  buf: &[BD::Pixel],
  size: Size<u64>,
  stride: u64,
  what: &str,
) -> io::Result<()> {
  write!(out, "{what}")?;

  match size.height {
    0 => return Ok(()),
    1.. => {}
  }

  dump_laid_out_pixel_rows::<BD>(out, buf, size, stride)
}

pub fn hex_dump<BD: BitDepth>(
  buf: &[BD::Pixel],
  size: Size<u64>,
  stride: u64,
  what: &str,
) -> io::Result<()> {
  pixel_rows::<BD>(&mut io::stdout().lock(), buf, size, stride, what)
}

fn picture_row_offset(y: u64, stride: i64) -> io::Result<i64> {
  let row_number = i64::try_from(y).map_err(|_too_many_rows| io::ErrorKind::InvalidInput)?;

  row_number
    .checked_mul(stride)
    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

pub fn hex_dump_pic<BD: BitDepth>(
  buf: &ReconDst<'_>,
  size: Size<u64>,
  what: &str,
) -> io::Result<()> {
  let width =
    checked_index(size.width).map_err(|_outside_indices| io::ErrorKind::InvalidInput)?;
  let mut out = io::stdout().lock();
  write!(out, "{what}")?;
  let Ok(source) = buf.as_src();
  let Ok(stride) = buf.fixed_pixel_stride::<BD>();

  for y in 0..size.height {
    let row = hex_dump_pic_row(source, stride, y)?;
    let pixels = row.slice::<BD>(width).map_err(|fault| {
      io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid debug row: {fault:?}"),
      )
    })?;

    write_pixel_row::<BD>(&mut out, &pixels)?;
  }

  Ok(())
}

fn hex_dump_pic_row(
  source: crate::src::owned_recon::ReconSrc<'_>,
  stride: i64,
  y: u64,
) -> io::Result<crate::src::owned_recon::ReconSrc<'_>> {
  let position = picture_row_offset(y, stride)?;
  let offset =
    checked_offset(position).map_err(|_outside_offsets| io::ErrorKind::InvalidInput)?;
  let Ok(row) = source.at(offset);
  Ok(row)
}

fn write_coefficient_row<Coef: Display>(
  out: &mut impl io::Write,
  row: &[Coef],
  field_width: u32,
) -> io::Result<()> {
  let decimal_places =
    checked_index(field_width).map_err(|_outside_indices| io::ErrorKind::InvalidInput)?;

  for coefficient in row {
    write!(out, " {coefficient:0decimal_places$}")?;
  }

  writeln!(out)
}

fn dump_coefficient_rows<Coef: Display>(
  out: &mut impl io::Write,
  buf: &[Coef],
  size: Size<u64>,
  field_width: u32,
) -> io::Result<()> {
  let stride = i64::try_from(size.width).map_err(|_too_wide| io::ErrorKind::InvalidInput)?;
  let layout = RowLayout::new(size, 0, stride).map_err(|_layout| io::ErrorKind::InvalidInput)?;
  let rows = layout
    .rows(buf)
    .map_err(|_bounds| io::ErrorKind::UnexpectedEof)?;

  for row in rows {
    write_coefficient_row(out, row, field_width)?;
  }

  Ok(())
}

pub fn coef_dump<Coef: Display>(
  buf: &[Coef],
  size: Size<u64>,
  field_width: u32,
  what: &str,
) -> io::Result<()> {
  let mut out = io::stdout().lock();
  writeln!(out, "{what}")?;

  match size.height {
    0 => return Ok(()),
    1.. => {}
  }

  dump_coefficient_rows(&mut out, buf, size, field_width)
}
