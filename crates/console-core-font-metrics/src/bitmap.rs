//! Bitmap strikes and glyphs.

use crate::explicit_answers::Flag;
use alloc::vec::Vec;
use console_core_never::Never;

use super::{MetadataProvider, instance::Size, metrics::GlyphMetrics};
use crate::prelude::LocationRef;
use console_core_font_reading::{
  FontData, FontRef, TableProvider,
  tables::{bitmap, cbdt, cblc, ebdt, eblc, sbix},
  types::{GlyphId, Tag},
};

#[doc = " Set of strikes, each containing embedded bitmaps of a single size."]
#[derive(Clone)]
pub struct BitmapStrikes<'a>(StrikesKind<'a>);

impl<'a> BitmapStrikes<'a> {
  #[doc = " Creates a new `BitmapStrikes` for the given font."]
  #[doc = ""]
  #[doc = " This will prefer `sbix`, `CBDT`, and `CBLC` formats in that order."]
  #[doc = ""]
  #[doc = " To select a specific format, use [`with_format`](Self::with_format)."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Self, Never> {
    for format in [BitmapFormat::Sbix, BitmapFormat::Cbdt, BitmapFormat::Ebdt] {
      {
        let Ok(explicit_value) = Self::with_format(font, format);

        match explicit_value {
          Some(strikes) => return Ok(strikes),
          None => {}
        }
      }
    }

    Ok(Self(StrikesKind::None))
  }

  #[doc = " Creates a new `BitmapStrikes` for the given font and format."]
  #[doc = ""]
  #[doc = " Returns `None` if the requested format is not available."]
  #[must_use]
  pub fn with_format(
    font: &FontRef<'a>,
    format: BitmapFormat,
  ) -> core::result::Result<Option<Self>, Never> {
    let kind = match format {
      BitmapFormat::Sbix => StrikesKind::Sbix(
        match match font.sbix() {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        },
        font.glyph_metrics(
          {
            let Ok(explicit_value) = Size::unscaled();
            explicit_value
          },
          LocationRef::default(),
        ),
      ),
      BitmapFormat::Cbdt => StrikesKind::Cbdt({
        let Ok(explicit_value) = CbdtTables::new(
          match match font.cblc() {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          } {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          },
          match match font.cbdt() {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          } {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          },
        );
        explicit_value
      }),
      BitmapFormat::Ebdt => StrikesKind::Ebdt({
        let Ok(explicit_value) = EbdtTables::new(
          match match font.eblc() {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          } {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          },
          match match font.ebdt() {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          } {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          },
        );
        explicit_value
      }),
    };

    Ok(Some(Self(kind)))
  }

  #[doc = " Returns the format representing the underlying table for this set of"]
  #[doc = " strikes."]
  #[must_use]
  pub fn format(&self) -> core::result::Result<Option<BitmapFormat>, Never> {
    Ok(match &self.0 {
      StrikesKind::None => None,
      StrikesKind::Sbix(..) => Some(BitmapFormat::Sbix),
      StrikesKind::Cbdt(..) => Some(BitmapFormat::Cbdt),
      StrikesKind::Ebdt(..) => Some(BitmapFormat::Ebdt),
    })
  }

  #[doc = " Returns the number of available strikes."]
  #[must_use]
  #[expect(
    clippy::len_without_is_empty,
    reason = "is_empty returns the named Emptiness outcome"
  )]
  pub fn len(
    &self,
  ) -> core::result::Result<
    ::console_core_application_programming_interface_compatibility::NativeSize,
    Never,
  > {
    Ok(match &self.0 {
      StrikesKind::None => 0,
      StrikesKind::Sbix(sbix, _) => {
        let Ok(strikes) = sbix.strikes();
        let Ok(value) = strikes.len();

        {
          let Ok(value_2) = console_core_number_conversion::index(value);
          value_2
        }
      }
      StrikesKind::Cbdt(cbdt) => {
        let Ok(bitmap_sizes) = cbdt.location.bitmap_sizes();

        bitmap_sizes.len()
      }
      StrikesKind::Ebdt(ebdt) => {
        let Ok(bitmap_sizes) = ebdt.location.bitmap_sizes();

        bitmap_sizes.len()
      }
    })
  }

  #[doc = " Returns true if there are no available strikes."]
  #[must_use]
  pub fn is_empty(&self) -> core::result::Result<crate::explicit_answers::Emptiness, Never> {
    Ok(crate::explicit_answers::Emptiness::from(
      (match self.len() {
        Ok(position) => position,
      }) == 0,
    ))
  }

  #[doc = " Returns the strike at the given index."]
  #[must_use]
  pub fn get(
    &self,
    index: ::console_core_application_programming_interface_compatibility::NativeSize,
  ) -> core::result::Result<Option<BitmapStrike<'a>>, Never> {
    let kind = match &self.0 {
      StrikesKind::None => return Ok(None),
      StrikesKind::Sbix(sbix, metrics) => {
        let Ok(strikes) = sbix.strikes();

        StrikeKind::Sbix(
          match match strikes.get({
            let Ok(value) = console_core_number_conversion::fitted::<_, u64>(index);
            value
          }) {
            ::core::result::Result::Ok(value_) => Some(value_),
            ::core::result::Result::Err(_unreadable_font_data) => None,
          } {
            Some(explicit_value) => explicit_value,
            None => return Ok(None),
          },
          metrics.clone(),
        )
      }
      StrikesKind::Cbdt(tables) => {
        let Ok(bitmap_sizes) = tables.location.bitmap_sizes();

        let checked_value = match (bitmap_sizes.get({
          let Ok(position) = console_core_number_conversion::index(index);
          position
        }))
        .copied()
        {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        StrikeKind::Cbdt(checked_value, tables.clone())
      }
      StrikesKind::Ebdt(tables) => {
        let Ok(bitmap_sizes) = tables.location.bitmap_sizes();

        let checked_value_2 = match (bitmap_sizes.get({
          let Ok(position) = console_core_number_conversion::index(index);
          position
        }))
        .copied()
        {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        StrikeKind::Ebdt(checked_value_2, tables.clone())
      }
    };

    Ok(Some(BitmapStrike(kind)))
  }

  #[doc = " Returns the best matching glyph for the given size and glyph"]
  #[doc = " identifier."]
  #[doc = ""]
  #[doc = " In this case, \"best\" means a glyph of the exact size, nearest larger"]
  #[doc = " size, or nearest smaller size, in that order."]
  #[must_use]
  pub fn glyph_for_size(
    &self,
    size: Size,
    glyph_id: GlyphId,
  ) -> core::result::Result<Option<BitmapGlyph<'a>>, Never> {
    let size_2 = {
      let Ok(explicit_value) = size.ppem();

      match explicit_value {
        Some(option_value) => option_value,
        None => f32::MAX,
      }
    };

    Ok(
      ({
        let Ok(explicit_value) = self.iter();
        explicit_value
      })
      .fold(None, |best: Option<BitmapGlyph<'a>>, entry| {
        let Ok(entry_size) = entry.ppem();

        match best {
          Some(best_2) => {
            let best_size = best_2.ppem_y.0;

            match crate::explicit_answers::Alternatives::from(
              (entry_size >= size_2 && entry_size < best_size)
                || (best_size < size_2 && entry_size > best_size),
            ) {
              crate::explicit_answers::Alternatives::Any => ({
                let Ok(explicit_value) = entry.get(glyph_id);
                explicit_value
              })
              .or(Some(best_2)),
              crate::explicit_answers::Alternatives::None => Some(best_2),
            }
          }
          None => {
            let Ok(explicit_value) = entry.get(glyph_id);
            explicit_value
          }
        }
      }),
    )
  }

  #[doc = " Returns an iterator over all available strikes."]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn iter(
    &self,
  ) -> core::result::Result<impl Iterator<Item = BitmapStrike<'a>> + 'a + Clone, Never> {
    let this = self.clone();

    Ok(
      (0..(match this.len() {
        Ok(position) => position,
      }))
        .filter_map(move |ix| {
          let Ok(explicit_value) = this.get(ix);
          explicit_value
        }),
    )
  }
}

#[derive(Clone)]
#[allow(
  clippy::large_enum_variant,
  reason = "bitmap strikes borrow font tables and remain allocation free when cloned for iteration"
)]
enum StrikesKind<'a> {
  None,
  Sbix(sbix::Sbix<'a>, GlyphMetrics<'a>),
  Cbdt(CbdtTables<'a>),
  Ebdt(EbdtTables<'a>),
}

#[doc = " Set of embedded bitmap glyphs of a specific size."]
#[derive(Clone)]
pub struct BitmapStrike<'a>(StrikeKind<'a>);

impl<'a> BitmapStrike<'a> {
  #[doc = " Returns the pixels-per-em (size) of this strike."]
  #[must_use]
  pub fn ppem(&self) -> core::result::Result<f32, Never> {
    Ok(match &self.0 {
      StrikeKind::Sbix(sbix, _) => {
        let Ok(ppem) = sbix.ppem();

        f32::from(ppem)
      }

      StrikeKind::Cbdt(size, _) => {
        let Ok(ppem_y) = size.ppem_y();

        f32::from(ppem_y)
      }
      StrikeKind::Ebdt(size, _) => {
        let Ok(ppem_y) = size.ppem_y();

        f32::from(ppem_y)
      }
    })
  }

  #[doc = " Returns a bitmap glyph for the given identifier, if available."]
  #[must_use]
  pub fn get(&self, glyph_id: GlyphId) -> core::result::Result<Option<BitmapGlyph<'a>>, Never> {
    Ok(match &self.0 {
      StrikeKind::Sbix(sbix, metrics) => {
        let glyph = match match match sbix.glyph_data(glyph_id) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        let Ok(graphic_type) = glyph.graphic_type();

        match console_core_computer_concepts::Equality::from(
          graphic_type
            == ({
              let Ok(value) = Tag::new(b"png ");
              value
            }),
        ) {
          console_core_computer_concepts::Equality::Unequal => return Ok(None),
          console_core_computer_concepts::Equality::Equal => {}
        }

        let glyf_bb = match metrics.bounds(glyph_id) {
          Ok(Some(found_value)) => found_value,
          Ok(None) => Default::default(),
        };
        let lsb = {
          let Ok(explicit_value) = metrics.left_side_bearing(glyph_id);

          match explicit_value {
            Some(option_value) => option_value,
            None => 0.0,
          }
        };
        let Ok(sbix_ppem) = sbix.ppem();
        let ppem = f32::from(sbix_ppem);
        let Ok(png_data) = glyph.data();

        let Ok(reader) = FontData::new(png_data);
        let width = match match reader.read_at::<u32>(16) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        let height = match match reader.read_at::<u32>(20) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        let Ok(glyph_data) = glyph.data();

        Some(BitmapGlyph {
          data: BitmapData::Png(glyph_data),
          bearing_x: FontUnits(lsb),
          bearing_y: FontUnits(glyf_bb.y_min),
          inner_bearing_x: Pixels(f32::from({
            let Ok(explicit_value) = glyph.origin_offset_x();
            explicit_value
          })),
          inner_bearing_y: Pixels(f32::from({
            let Ok(explicit_value) = glyph.origin_offset_y();
            explicit_value
          })),
          ppem_x: PixelsPerEm(ppem),
          ppem_y: PixelsPerEm(ppem),
          width,
          height,
          advance: None,
          placement_origin: Origin::BottomLeft,
        })
      }
      StrikeKind::Cbdt(size, tables) => {
        let location = match match size.location(
          {
            let Ok(value) = tables.location.offset_data();
            value
          },
          glyph_id,
        ) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        let data = match match tables.data.data(&location) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };

        {
          let Ok(explicit_value) = BitmapGlyph::from_bdt(size, &data);
          explicit_value
        }
      }
      StrikeKind::Ebdt(size, tables) => {
        let location = match match size.location(
          {
            let Ok(value) = tables.location.offset_data();
            value
          },
          glyph_id,
        ) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };
        let data = match match tables.data.data(&location) {
          ::core::result::Result::Ok(value_) => Some(value_),
          ::core::result::Result::Err(_unreadable_font_data) => None,
        } {
          Some(explicit_value) => explicit_value,
          None => return Ok(None),
        };

        {
          let Ok(explicit_value) = BitmapGlyph::from_bdt(size, &data);
          explicit_value
        }
      }
    })
  }
}

#[derive(Clone)]
enum StrikeKind<'a> {
  Sbix(sbix::Strike<'a>, GlyphMetrics<'a>),
  Cbdt(bitmap::BitmapSize, CbdtTables<'a>),
  Ebdt(bitmap::BitmapSize, EbdtTables<'a>),
}

#[derive(Clone)]
struct BdtTables<L, D> {
  location: L,
  data: D,
}

impl<L, D> BdtTables<L, D> {
  #[must_use]
  fn new(location: L, data: D) -> core::result::Result<Self, Never> {
    Ok(Self { location, data })
  }
}

type CbdtTables<'a> = BdtTables<cblc::Cblc<'a>, cbdt::Cbdt<'a>>;
type EbdtTables<'a> = BdtTables<eblc::Eblc<'a>, ebdt::Ebdt<'a>>;

use crate::instance::{FontUnits, Pixels, PixelsPerEm};

#[doc = " An embedded bitmap glyph."]
#[derive(Clone)]
pub struct BitmapGlyph<'a> {
  #[doc = " The underlying data of the bitmap glyph."]
  pub data: BitmapData<'a>,
  #[doc = " Outer glyph bearings in the x direction, given in font units."]
  pub bearing_x: FontUnits,
  #[doc = " Outer glyph bearings in the y direction, given in font units."]
  pub bearing_y: FontUnits,
  #[doc = " Inner glyph bearings in the x direction, given in pixels. This value should be scaled"]
  #[doc = " by `ppem_*` and be applied as an offset when placing the image within the bounds rectangle."]
  pub inner_bearing_x: Pixels,
  #[doc = " Inner glyph bearings in the y direction, given in pixels. This value should be scaled"]
  #[doc = " by `ppem_*` and be applied as an offset when placing the image within the bounds rectangle."]
  pub inner_bearing_y: Pixels,
  #[doc = " The assumed pixels-per-em in the x direction."]
  pub ppem_x: PixelsPerEm,
  #[doc = " The assumed pixels-per-em in the y direction."]
  pub ppem_y: PixelsPerEm,
  #[doc = " The horizontal advance width of the bitmap glyph in pixels, if given."]
  pub advance: Option<Pixels>,
  #[doc = " The number of columns in the bitmap."]
  pub width: u32,
  #[doc = " The number of rows in the bitmap."]
  pub height: u32,
  #[doc = " The placement origin of the bitmap."]
  pub placement_origin: Origin,
}

impl<'a> BitmapGlyph<'a> {
  #[must_use]
  fn from_bdt(
    bitmap_size: &bitmap::BitmapSize,
    bitmap_data: &bitmap::BitmapData<'a>,
  ) -> core::result::Result<Option<Self>, Never> {
    let Ok(metrics) = BdtMetrics::new(bitmap_data);
    let Ok(bitmap_size_ppem_x) = bitmap_size.ppem_x();
    let (ppem_x, ppem_y) = (
      f32::from(bitmap_size_ppem_x),
      f32::from({
        let Ok(explicit_value) = bitmap_size.ppem_y();
        explicit_value
      }),
    );
    let Ok(bpp) = bitmap_size.bit_depth();
    let data = match bpp {
      32 => match &bitmap_data.content {
        bitmap::BitmapContent::Data(bitmap::BitmapDataFormat::Png, bytes) => {
          BitmapData::Png(bytes)
        }

        bitmap::BitmapContent::Data(bitmap::BitmapDataFormat::ByteAligned, bytes) => {
          BitmapData::Bgra(bytes)
        }
        bitmap::BitmapContent::Composite(_)
        | bitmap::BitmapContent::Data(bitmap::BitmapDataFormat::BitAligned, _) => {
          return Ok(None);
        }
      },
      1 | 2 | 4 | 8 => {
        let (data, is_packed) = match &bitmap_data.content {
          bitmap::BitmapContent::Data(bitmap::BitmapDataFormat::ByteAligned, bytes) => {
            (bytes, false)
          }
          bitmap::BitmapContent::Data(bitmap::BitmapDataFormat::BitAligned, bytes) => {
            (bytes, true)
          }
          bitmap::BitmapContent::Composite(_)
          | bitmap::BitmapContent::Data(bitmap::BitmapDataFormat::Png, _) => return Ok(None),
        };
        BitmapData::Mask(MaskData {
          bpp,
          is_packed,
          data,
        })
      }

      _ => return Ok(None),
    };

    Ok(Some(Self {
      data,
      bearing_x: FontUnits(0.0),
      bearing_y: FontUnits(0.0),
      inner_bearing_x: metrics.inner_bearing_x,
      inner_bearing_y: metrics.inner_bearing_y,
      ppem_x: PixelsPerEm(ppem_x),
      ppem_y: PixelsPerEm(ppem_y),
      width: metrics.width,
      height: metrics.height,
      advance: Some(metrics.advance),
      placement_origin: Origin::TopLeft,
    }))
  }
}

struct BdtMetrics {
  inner_bearing_x: Pixels,
  inner_bearing_y: Pixels,
  advance: Pixels,
  width: u32,
  height: u32,
}

impl BdtMetrics {
  #[must_use]
  fn new(data: &bitmap::BitmapData) -> core::result::Result<Self, Never> {
    Ok(match data.metrics {
      bitmap::BitmapMetrics::Small(metrics) => {
        let Ok(bearing_x) = metrics.bearing_x();

        Self {
          inner_bearing_x: Pixels(f32::from(bearing_x)),
          inner_bearing_y: Pixels(f32::from({
            let Ok(explicit_value) = metrics.bearing_y();
            explicit_value
          })),
          advance: Pixels(f32::from({
            let Ok(explicit_value) = metrics.advance();
            explicit_value
          })),
          width: ({
            let Ok(width) = metrics.width();
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(width);
            migrated_value
          }),
          height: ({
            let Ok(height) = metrics.height();
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(height);
            migrated_value
          }),
        }
      }
      bitmap::BitmapMetrics::Big(metrics) => {
        let Ok(hori_bearing_x) = metrics.hori_bearing_x();

        Self {
          inner_bearing_x: Pixels(f32::from(hori_bearing_x)),
          inner_bearing_y: Pixels(f32::from({
            let Ok(explicit_value) = metrics.hori_bearing_y();
            explicit_value
          })),
          advance: Pixels(f32::from({
            let Ok(explicit_value) = metrics.hori_advance();
            explicit_value
          })),
          width: ({
            let Ok(width) = metrics.width();
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(width);
            migrated_value
          }),
          height: ({
            let Ok(height) = metrics.height();
            let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(height);
            migrated_value
          }),
        }
      }
    })
  }
}

#[doc = "The origin point for drawing a bitmap glyph."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Origin {
  #[doc = " The origin is in the top-left."]
  TopLeft,
  #[doc = " The origin is in the bottom-left."]
  BottomLeft,
}

#[doc = " Data content of a bitmap."]
#[derive(Clone)]
pub enum BitmapData<'a> {
  #[doc = " Uncompressed 32-bit color bitmap data, pre-multiplied in BGRA order"]
  #[doc = " and encoded in the sRGB color space."]
  Bgra(&'a [u8]),
  #[doc = " Compressed PNG bitmap data."]
  Png(&'a [u8]),
  #[doc = " Data representing a single channel alpha mask."]
  Mask(MaskData<'a>),
}

#[doc = " A single channel alpha mask."]
#[derive(Clone)]
pub struct MaskData<'a> {
  #[doc = " Number of bits-per-pixel. Always 1, 2, 4 or 8."]
  pub bpp: u8,
  #[doc = " True if each row of the data is bit-aligned. Otherwise, each row"]
  #[doc = " is padded to the next byte."]
  pub is_packed: bool,
  #[doc = " Raw bitmap data."]
  pub data: &'a [u8],
}

#[doc = " Error type returned by [`MaskData::decode`] and [`MaskData::decode_to_slice`]."]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum MaskDataDecodeError {
  #[doc = " The width and height product overflows `u64`."]
  SizeOverflow,
  #[doc = " The data buffer is too small for the given dimensions and bit depth."]
  InvalidDimensions,
}

impl MaskData<'_> {
  #[doc = " Decodes the raw packed bitmap data into 8-bit-per-pixel values,"]
  #[doc = " writing the result into the provided buffer."]
  #[doc = ""]
  #[doc = " The buffer must be at least `width * height` bytes long. Each pixel"]
  #[doc = " value is scaled to the 0–255 range."]
  pub fn decode_to_slice(
    &self,
    dimensions: crate::arguments::BitmapDimensions,
    dst: &mut [u8],
  ) -> Result<(), MaskDataDecodeError> {
    let count = self.pixel_count(dimensions)?;
    let Ok(range) = console_core_number_conversion::indices_to(..count);
    let output = dst
      .get_mut(range)
      .ok_or(MaskDataDecodeError::InvalidDimensions)?;

    self.unpack(dimensions, output)
  }

  fn pixel_count(
    &self,
    dimensions: crate::arguments::BitmapDimensions,
  ) -> Result<u64, MaskDataDecodeError> {
    let width = u64::from(dimensions.width);
    let height = u64::from(dimensions.height);
    let count = width
      .checked_mul(height)
      .ok_or(MaskDataDecodeError::SizeOverflow)?;

    match count {
      0 => return Ok(0),
      _ => {}
    }

    let bits = match self.bpp {
      1 | 2 | 4 | 8 => u64::from(self.bpp),
      _ => return Err(MaskDataDecodeError::InvalidDimensions),
    };
    let required = match Flag::from(self.is_packed) {
      Flag::Set => count.checked_mul(bits).map(|total| total.div_ceil(8)),
      Flag::Clear => width
        .checked_mul(bits)
        .and_then(|row| row.div_ceil(8).checked_mul(height)),
    };
    let required_bytes = required.ok_or(MaskDataDecodeError::SizeOverflow)?;
    let Ok(available) = console_core_number_conversion::fixed_index(self.data.len());

    match available.cmp(&required_bytes) {
      core::cmp::Ordering::Less => Err(MaskDataDecodeError::InvalidDimensions),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => Ok(count),
    }
  }

  fn unpack(
    &self,
    dimensions: crate::arguments::BitmapDimensions,
    output: &mut [u8],
  ) -> Result<(), MaskDataDecodeError> {
    match output {
      [] => return Ok(()),
      [_, ..] => {}
    }

    let (mask, scale) = match self.bpp {
      1 => (1, 255),
      2 => (3, 85),
      4 => (15, 17),
      8 => {
        for (pixel, &byte) in output.iter_mut().zip(self.data) {
          *pixel = byte;
        }

        return Ok(());
      }
      _ => return Err(MaskDataDecodeError::InvalidDimensions),
    };
    let mut bytes = self.data.iter().copied();
    let mut remaining = 0u8;
    let mut byte = 0u8;
    let mut pixels = output.iter_mut();

    for _row in 0..dimensions.height {
      match Flag::from(self.is_packed) {
        Flag::Clear => remaining = 0,
        Flag::Set => {}
      }

      for _column in 0..dimensions.width {
        match remaining {
          0 => {
            let checked_value = bytes.next().ok_or(MaskDataDecodeError::InvalidDimensions)?;
            byte = checked_value;
            remaining = 8;
          }
          _ => {}
        }

        remaining = remaining.wrapping_sub(self.bpp);
        let sample = byte.wrapping_shr(u32::from(remaining)) & mask;
        let pixel = pixels
          .next()
          .ok_or(MaskDataDecodeError::InvalidDimensions)?;
        *pixel = sample.wrapping_mul(scale);
      }
    }

    Ok(())
  }

  #[doc = "Decodes a glyph mask to one byte per pixel in row order."]
  pub fn decode(
    &self,
    dimensions: crate::arguments::BitmapDimensions,
  ) -> Result<Vec<u8>, MaskDataDecodeError> {
    let count = self.pixel_count(dimensions)?;
    let length = console_core_number_conversion::checked_index(count)
      .map_err(|_too_large| MaskDataDecodeError::SizeOverflow)?;

    let mut dst = Vec::new();
    dst
      .try_reserve_exact(length.min(self.data.len().saturating_mul(8)))
      .map_err(|_capacity| MaskDataDecodeError::SizeOverflow)?;
    dst.resize(length.min(self.data.len().saturating_mul(8)), 0);
    self.unpack(dimensions, &mut dst)?;

    Ok(dst)
  }
}

#[doc = " The format (or table) containing the data backing a set of bitmap strikes."]
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum BitmapFormat {
  Sbix,
  Cbdt,
  Ebdt,
}

#[cfg(test)]
mod tests {
  use crate::bitmap::{BitmapData, MaskData, MaskDataDecodeError, StrikesKind};
  use crate::prelude::Size;
  use crate::{GlyphId, MetadataProvider};
  use console_core_font_reading::FontRef;

  #[test]
  fn cbdt_metadata() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::CBDT)?;
    let strikes = font.bitmap_strikes();

    assert!(matches!(strikes.0, StrikesKind::Cbdt(_)));
    assert!(matches!(
      match strikes.len() {
        Ok(position) => position,
      },
      3
    ));

    assert!(matches!(
      {
        let strike = ({
          let Ok(explicit_value) = strikes.get(0);
          explicit_value
        })
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing fixture entry",
        ))?;
        let Ok(explicit_value) = strike.ppem();
        explicit_value
      },
      16.0
    ));
    assert!(matches!(
      {
        let strike = ({
          let Ok(explicit_value) = strikes.get(1);
          explicit_value
        })
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing fixture entry",
        ))?;
        let Ok(explicit_value) = strike.ppem();
        explicit_value
      },
      64.0
    ));
    assert!(matches!(
      {
        let strike = ({
          let Ok(explicit_value) = strikes.get(2);
          explicit_value
        })
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing fixture entry",
        ))?;
        let Ok(explicit_value) = strike.ppem();
        explicit_value
      },
      128.0
    ));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cbdt_glyph_metrics() -> ::core::result::Result<(), &'static str> {
    let font = FontRef::new(console_core_font_fixtures::CBDT)
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let strike_0 = match font.bitmap_strikes().get(0) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };

    let zero = match strike_0.get({
      let Ok(value) = GlyphId::new(0);
      value
    }) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(zero.width, 11);
    assert_eq!(zero.height, 13);
    assert_eq!(zero.bearing_x.0, 0.0);
    assert_eq!(zero.bearing_y.0, 0.0);
    assert_eq!(zero.inner_bearing_x.0, 1.0);
    assert_eq!(zero.inner_bearing_y.0, 13.0);
    assert_eq!(zero.advance, Some(crate::instance::Pixels(12.0)));

    let strike_1 = match font.bitmap_strikes().get(1) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };

    let zero_2 = match strike_1.get({
      let Ok(value) = GlyphId::new(2);
      value
    }) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(zero_2.width, 39);
    assert_eq!(zero_2.height, 52);
    assert_eq!(zero_2.bearing_x.0, 0.0);
    assert_eq!(zero_2.bearing_y.0, 0.0);
    assert_eq!(zero_2.inner_bearing_x.0, 6.0);
    assert_eq!(zero_2.inner_bearing_y.0, 52.0);
    assert_eq!(zero_2.advance, Some(crate::instance::Pixels(51.0)));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cbdt_glyph_selection() -> ::core::result::Result<(), &'static str> {
    let font = FontRef::new(console_core_font_fixtures::CBDT)
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let strikes = font.bitmap_strikes();

    let g1 = match strikes.glyph_for_size(
      {
        let Ok(explicit_value) = Size::new(12.0);
        explicit_value
      },
      {
        let Ok(value) = GlyphId::new(2);
        value
      },
    ) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(g1.ppem_x.0, 16.0);

    let g2 = match strikes.glyph_for_size(
      {
        let Ok(explicit_value) = Size::new(17.0);
        explicit_value
      },
      {
        let Ok(value) = GlyphId::new(2);
        value
      },
    ) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(g2.ppem_x.0, 64.0);

    let g3 = match strikes.glyph_for_size(
      {
        let Ok(explicit_value) = Size::new(60.0);
        explicit_value
      },
      {
        let Ok(value) = GlyphId::new(2);
        value
      },
    ) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(g3.ppem_x.0, 64.0);

    let g4 = match strikes.glyph_for_size(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      {
        let Ok(value) = GlyphId::new(2);
        value
      },
    ) {
      Ok(Some(read_value)) => read_value,
      Ok(None) => {
        return ::core::result::Result::Err(::core::concat!(
          ::core::file!(),
          ":",
          ::core::line!(),
          ": expected Some, found None"
        ));
      }
    };
    assert_eq!(g4.ppem_x.0, 128.0);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn sbix_metadata() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::new(console_core_font_fixtures::NOTO_HANDWRITING_SBIX)?;
    let strikes = font.bitmap_strikes();

    assert!(matches!(strikes.0, StrikesKind::Sbix(_, _)));
    assert!(matches!(
      match strikes.len() {
        Ok(position) => position,
      },
      1
    ));

    assert!(matches!(
      {
        let strike = ({
          let Ok(explicit_value) = strikes.get(0);
          explicit_value
        })
        .ok_or(console_core_font_reading::ReadError::MalformedData(
          "missing fixture entry",
        ))?;
        let Ok(explicit_value) = strike.ppem();
        explicit_value
      },
      109.0
    ));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn sbix_glyph_metrics() -> Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::NOTO_HANDWRITING_SBIX)?;
    let strike_0 = ({
      let Ok(explicit_value) = font.bitmap_strikes().get(0);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;

    let g0 = ({
      let Ok(explicit_value) = strike_0.get({
        let Ok(value) = GlyphId::new(7);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;

    assert_eq!(g0.bearing_x.0, 0.0);

    assert_eq!(g0.bearing_y.0, 0.0);

    assert_eq!(g0.inner_bearing_x.0, 4.0);
    assert_eq!(g0.inner_bearing_y.0, -27.0);

    assert!(matches!(g0.data, BitmapData::Png(_)));

    Ok(())
  }

  #[test]
  fn decode_1bpp_non_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 1,
      is_packed: false,
      data: &[0xA0, 0x50],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 4,
      height: 2,
    })?;
    assert_eq!(decoded, [255, 0, 255, 0, 0, 255, 0, 255],);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_2bpp_non_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 2,
      is_packed: false,
      data: &[0xE4],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 4,
      height: 1,
    })?;
    assert_eq!(decoded, [255, 170, 85, 0]);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_4bpp_non_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 4,
      is_packed: false,
      data: &[0xF8, 0x40, 0x05, 0xA0],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 3,
      height: 2,
    })?;
    assert_eq!(decoded, [255, 136, 68, 0, 85, 170]);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_8bpp_non_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 8,
      is_packed: false,
      data: &[10, 20, 30, 40, 50, 60],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 3,
      height: 2,
    })?;
    assert_eq!(decoded, [10, 20, 30, 40, 50, 60]);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_1bpp_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 1,
      is_packed: true,
      data: &[0xAB, 0x00],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 3,
      height: 3,
    })?;
    assert_eq!(decoded, [255, 0, 255, 0, 255, 0, 255, 255, 0],);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_2bpp_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 2,
      is_packed: true,
      data: &[0xE4, 0xC6, 0xC0],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 5,
      height: 2,
    })?;
    assert_eq!(decoded, [255, 170, 85, 0, 255, 0, 85, 170, 255, 0]);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_4bpp_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 4,
      is_packed: true,
      data: &[0xF0, 0x84, 0xA5],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 3,
      height: 2,
    })?;
    assert_eq!(decoded, [255, 0, 136, 68, 170, 85]);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_8bpp_packed() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 8,
      is_packed: true,
      data: &[100, 200, 50, 0, 128, 255],
    };
    let decoded = mask.decode(crate::arguments::BitmapDimensions {
      width: 3,
      height: 2,
    })?;
    assert_eq!(decoded, [100, 200, 50, 0, 128, 255]);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn padded_rows_consume_only_the_requested_pixels() -> Result<(), MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 2,
      is_packed: false,
      data: &[0b01_10_11_11, 0b11_00_01_11, 255],
    };
    let mut dst = [99; 7];
    mask.decode_to_slice(
      crate::arguments::BitmapDimensions {
        width: 3,
        height: 2,
      },
      &mut dst,
    )?;

    assert_eq!(dst, [85, 170, 255, 255, 0, 85, 99]);
    Ok(())
  }

  #[test]
  fn invalid_mask_is_rejected_before_allocation() {
    let mask = MaskData {
      bpp: 0,
      is_packed: false,
      data: &[],
    };
    let dimensions = crate::arguments::BitmapDimensions {
      width: u32::MAX,
      height: u32::MAX,
    };

    assert_eq!(
      mask.decode(dimensions),
      Err(MaskDataDecodeError::InvalidDimensions)
    );
    let truncated = MaskData { bpp: 1, ..mask };
    assert_eq!(
      truncated.decode(dimensions),
      Err(MaskDataDecodeError::InvalidDimensions)
    );
  }

  #[test]
  fn decode_error_cases() -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 8,
      is_packed: false,
      data: &[],
    };
    let decode = mask.decode(crate::arguments::BitmapDimensions {
      width: 0,
      height: 0,
    })?;
    assert!(decode.is_empty());
    let mask_decode = mask.decode(crate::arguments::BitmapDimensions {
      width: 0,
      height: 5,
    })?;
    assert!(mask_decode.is_empty());
    let empty_mask = mask.decode(crate::arguments::BitmapDimensions {
      width: 5,
      height: 0,
    })?;
    assert!(empty_mask.is_empty());

    let mask_2 = MaskData {
      bpp: 8,
      is_packed: false,
      data: &[1, 2, 3],
    };
    assert_eq!(
      mask_2.decode(crate::arguments::BitmapDimensions {
        width: 4,
        height: 2
      }),
      Err(MaskDataDecodeError::InvalidDimensions)
    );

    let mask_3 = MaskData {
      bpp: 1,
      is_packed: true,
      data: &[0xFF],
    };
    assert_eq!(
      mask_3.decode(crate::arguments::BitmapDimensions {
        width: 3,
        height: 3
      }),
      Err(MaskDataDecodeError::InvalidDimensions)
    );
    ::core::result::Result::Ok(())
  }

  #[test]
  fn decode_to_slice_basic_and_errors()
  -> ::core::result::Result<(), crate::bitmap::MaskDataDecodeError> {
    let mask = MaskData {
      bpp: 8,
      is_packed: false,
      data: &[10, 20, 30, 40, 50, 60],
    };

    let mut buf = [0u8; 6];
    mask.decode_to_slice(
      crate::arguments::BitmapDimensions {
        width: 3,
        height: 2,
      },
      &mut buf,
    )?;
    assert_eq!(buf, [10, 20, 30, 40, 50, 60]);

    let mut small_buf = [0u8; 4];
    assert_eq!(
      mask.decode_to_slice(
        crate::arguments::BitmapDimensions {
          width: 3,
          height: 2
        },
        &mut small_buf
      ),
      Err(MaskDataDecodeError::InvalidDimensions)
    );

    let empty = MaskData {
      bpp: 8,
      is_packed: false,
      data: &[],
    };
    let mut empty_buf = [0u8; 0];
    empty.decode_to_slice(
      crate::arguments::BitmapDimensions {
        width: 0,
        height: 0,
      },
      &mut empty_buf,
    )?;
    ::core::result::Result::Ok(())
  }
}
