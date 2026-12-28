use crate::object::dict::keys::{BLACK_IS_1, COLUMNS, ENCODED_BYTE_ALIGN, END_OF_BLOCK, K, ROWS};
use crate::object::stream::{
  FilterResult, ImageColorSpace, ImageData, ImageDecodeParams, ImageSamples,
};
use crate::object::{Dict, PdfBoolean};
use alloc::borrow::Cow;
use alloc::vec::Vec;
use console_core_facsimile_images::{
  Color, DecodeSettings, Decoder, DecoderContext, EncodingMode, EndOfBlock, RowAlignment,
};
use console_core_never::Never;
use core::iter;

enum FaxPolarity {
  BlackIsOne,
  WhiteIsOne,
}

#[cfg_attr(
  dylint_lib = "explicit049_no_recursion",
  expect(
    explicit049_no_recursion,
    reason = "The fax dictionary's indirect values resolve with the existing object ancestry and depth limit"
  )
)]
pub(crate) fn decode(
  data: &[u8],
  params: &Dict<'_>,
  image_params: &ImageDecodeParams,
) -> core::result::Result<Option<FilterResult<'static>>, console_core_never::Never> {
  let Ok(k) = params.get::<i32>(K);
  let Ok(row_count) = params.get::<u32>(ROWS);
  let Ok(end) = params.get::<PdfBoolean>(END_OF_BLOCK);
  let Ok(black) = params.get::<PdfBoolean>(BLACK_IS_1);
  let Ok(alignment) = params.get::<PdfBoolean>(ENCODED_BYTE_ALIGN);
  let Ok(column_count) = params.get::<u64>(COLUMNS);
  let Ok(encoding) = fax_encoding(k);
  let Ok((columns, rows)) = fax_dimensions(column_count, row_count, image_params.height);
  let Ok((end_of_block, row_alignment)) = row_settings(end, alignment);
  let settings = DecodeSettings {
    columns,
    rows,
    end_of_block,
    row_alignment,
    encoding,
  };
  let polarity = match black {
    Some(PdfBoolean::True) => FaxPolarity::BlackIsOne,
    Some(PdfBoolean::False) | None => FaxPolarity::WhiteIsOne,
  };

  let Ok(size) = super::ccitt_size_ok(settings.columns, settings.rows);

  match size {
    crate::CcittSizeOkAnswer::No => Ok(None),
    crate::CcittSizeOkAnswer::Yes => decode_samples(data, settings, image_params, polarity),
  }
}

fn fax_encoding(k: Option<i32>) -> Result<EncodingMode, Never> {
  Ok(match k {
    Some(..0) => EncodingMode::Group4,
    Some(0) | None => EncodingMode::Group3OneDimensional,
    Some(1..) => EncodingMode::Group3TwoDimensional,
  })
}

fn fax_dimensions(
  column_count: Option<u64>,
  row_count: Option<u32>,
  height: u32,
) -> Result<(u32, u32), Never> {
  let declared = match column_count {
    Some(count) => count,
    None => 1728,
  };
  let Ok(columns) = console_core_number_conversion::wrapped::<_, u32>(declared);
  let rows = match row_count {
    Some(count) => count,
    None => height,
  };
  Ok((columns, rows))
}

fn row_settings(
  end: Option<PdfBoolean>,
  alignment: Option<PdfBoolean>,
) -> Result<(EndOfBlock, RowAlignment), Never> {
  let expected = match end {
    Some(PdfBoolean::False) => EndOfBlock::NotExpected,
    Some(PdfBoolean::True) | None => EndOfBlock::Expected,
  };
  let aligned = match alignment {
    Some(PdfBoolean::True) => RowAlignment::Byte,
    Some(PdfBoolean::False) | None => RowAlignment::Bit,
  };
  Ok((expected, aligned))
}

fn decode_samples(
  data: &[u8],
  settings: DecodeSettings,
  image_params: &ImageDecodeParams,
  polarity: FaxPolarity,
) -> Result<Option<FilterResult<'static>>, Never> {
  let Ok(mut decoder) = FaxDecoder::new(image_params.samples, polarity);
  let Ok(mut context) = DecoderContext::new(settings);
  let result = console_core_facsimile_images::decode(data, &mut decoder, &mut context);

  match (result, decoder.decoded_rows) {
    (Err(error), 0) => {
      warn!("couldn't decode the first CCITT row {:?}", error);
      return Ok(None);
    }
    (Err(error), recovered) => warn!("fax decoding ended after {} rows {:?}", recovered, error),
    (Ok(_decoded_bits), _) => {}
  }

  let bits_per_component = match decoder.samples {
    FaxSamples::Packed { .. } => 1,
    FaxSamples::Luma => 8,
  };
  Ok(Some(FilterResult {
    data: Cow::Owned(decoder.output),
    image_data: Some(ImageData {
      alpha: None,
      color_space: Some(ImageColorSpace::Gray),
      bits_per_component,
      width: settings.columns,
      height: image_params.height,
    }),
  }))
}

enum FaxSamples {
  Packed { buffer: u8, bit_count: u8 },
  Luma,
}

struct FaxDecoder {
  samples: FaxSamples,
  polarity: FaxPolarity,
  output: Vec<u8>,
  decoded_rows: u32,
}

impl FaxDecoder {
  fn new(format: ImageSamples, polarity: FaxPolarity) -> Result<Self, Never> {
    let samples = match format {
      ImageSamples::PaletteIndices => FaxSamples::Packed {
        buffer: 0,
        bit_count: 0,
      },
      ImageSamples::Direct => FaxSamples::Luma,
    };

    Ok(Self {
      samples,
      polarity,
      output: Vec::new(),
      decoded_rows: 0,
    })
  }
}

impl Decoder for FaxDecoder {
  fn push_pixel(&mut self, color: Color) -> Result<(), Never> {
    let Ok(byte) = sample_byte(color, &self.polarity);

    match &mut self.samples {
      FaxSamples::Luma => self.output.push(byte),
      FaxSamples::Packed { buffer, bit_count } => {
        *buffer = buffer.wrapping_shl(1) | (byte & 1);
        *bit_count = bit_count.wrapping_add(1);
        match *bit_count {
          8 => {
            self.output.push(*buffer);
            *buffer = 0;
            *bit_count = 0;
          }
          _ => {}
        }
      }
    }

    Ok(())
  }

  fn push_pixel_chunk(&mut self, color: Color, chunk_count: u32) -> Result<(), Never> {
    let Ok(byte) = sample_byte(color, &self.polarity);
    let chunks = u64::from(chunk_count);
    let bytes = match self.samples {
      FaxSamples::Luma => chunks.wrapping_mul(8),
      FaxSamples::Packed { .. } => chunks,
    };
    let Ok(count) = console_core_number_conversion::wrapped_index(bytes);
    self.output.extend(iter::repeat_n(byte, count));
    Ok(())
  }

  fn next_line(&mut self) -> Result<(), Never> {
    self.decoded_rows = self.decoded_rows.wrapping_add(1);

    match &mut self.samples {
      FaxSamples::Luma | FaxSamples::Packed { bit_count: 0, .. } => {}
      FaxSamples::Packed { buffer, bit_count } => {
        let padding = 8_u32.wrapping_sub(u32::from(*bit_count));
        self.output.push(buffer.wrapping_shl(padding));
        *buffer = 0;
        *bit_count = 0;
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn packed_rows_preserve_full_chunks_and_pad_only_partial_bytes() {
    let Ok(mut decoder) = FaxDecoder::new(ImageSamples::PaletteIndices, FaxPolarity::BlackIsOne);
    let Ok(()) = decoder.push_pixel_chunk(Color::Black, 2);
    let Ok(()) = decoder.next_line();

    for color in [Color::Black, Color::White, Color::Black] {
      let Ok(()) = decoder.push_pixel(color);
    }

    let Ok(()) = decoder.next_line();

    for _pixel in 0..8 {
      let Ok(()) = decoder.push_pixel(Color::White);
    }

    let Ok(()) = decoder.next_line();
    assert_eq!(decoder.output, [0xff, 0xff, 0xa0, 0]);
    assert_eq!(decoder.decoded_rows, 3);
  }

  #[test]
  fn luma_chunks_emit_eight_samples_per_byte_with_the_requested_polarity() {
    let Ok(mut decoder) = FaxDecoder::new(ImageSamples::Direct, FaxPolarity::WhiteIsOne);
    let Ok(()) = decoder.push_pixel_chunk(Color::Black, 1);
    let Ok(()) = decoder.push_pixel(Color::White);
    let Ok(()) = decoder.next_line();
    assert_eq!(decoder.output, [0, 0, 0, 0, 0, 0, 0, 0, 0xff]);
    assert_eq!(decoder.decoded_rows, 1);
  }
}

fn is_one(
  color: Color,
  polarity: &FaxPolarity,
) -> core::result::Result<crate::IsOneAnswer, console_core_never::Never> {
  Ok(match (color, polarity) {
    (Color::White, FaxPolarity::WhiteIsOne) | (Color::Black, FaxPolarity::BlackIsOne) => {
      crate::IsOneAnswer::Yes
    }
    (Color::White, FaxPolarity::BlackIsOne) | (Color::Black, FaxPolarity::WhiteIsOne) => {
      crate::IsOneAnswer::No
    }
  })
}

fn sample_byte(color: Color, polarity: &FaxPolarity) -> Result<u8, Never> {
  let Ok(sample) = is_one(color, polarity);

  Ok(match sample {
    crate::IsOneAnswer::Yes => 0xff,
    crate::IsOneAnswer::No => 0x00,
  })
}
