//! Support for scaling CFF outlines.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
mod hint;

use super::{GlyphHMetrics, OutlinePen};
use crate::explicit_answers::{Cff2Class, CompactFontVersion, Flag, Requirements};
use console_core_computer_concepts::Equality;
use console_core_font_reading::{
  FontData, FontRead, FontRef, ReadError, TableProvider,
  ps::{
    cff::{CffVersion, blend::BlendState, dict, fd_select::FdSelect, index::Index},
    cs::{self, CommandSink, NopFilterSink, TransformSink},
    error::Error,
    transform::{self, FontMatrix, ScaledFontMatrix, Transform},
  },
  tables::variations::ItemVariationStore,
  types::{F2Dot14, Fixed, GlyphId},
};
use console_core_never::Never;
use core::ops::Range;
use hint::{HintParams, HintState, HintingSink};

#[doc = " Type for loading, scaling and hinting outlines in CFF/CFF2 tables."]
#[doc = ""]
#[doc = " The console_core_font_metrics crate provides a higher level interface for this that handles"]
#[doc = " caching and abstracting over the different outline formats. Consider using"]
#[doc = " that if detailed control over resources is not required."]
#[doc = ""]
#[doc = " # Subfonts"]
#[doc = ""]
#[doc = " CFF tables can contain multiple logical \"subfonts\" which determine the"]
#[doc = " state required for processing some subset of glyphs. This state is"]
#[doc = " accessed using the [`FDArray and FDSelect`](https://adobe-type-tools.github.io/font-tech-notes/pdfs/5176.CFF.pdf#page=28)"]
#[doc = " operators to select an appropriate subfont for any given glyph identifier."]
#[doc = " This process is exposed on this type with the"]
#[doc = " [`subfont_index`](Self::subfont_index) method to retrieve the subfont"]
#[doc = " index for the requested glyph followed by using the"]
#[doc = " [`subfont`](Self::subfont) method to create an appropriately configured"]
#[doc = " subfont for that glyph."]
#[derive(Clone)]
pub(crate) struct Outlines<'a> {
  pub(crate) font: FontRef<'a>,
  pub(crate) glyph_metrics: GlyphHMetrics<'a>,
  offset_data: FontData<'a>,
  global_subrs: Index<'a>,
  top_dict: TopDict<'a>,
  version: u16,
  units_per_em: u16,
}

impl<'a> Outlines<'a> {
  #[doc = " Creates a new scaler for the given font."]
  #[doc = ""]
  #[doc = " This will choose an underlying CFF2 or CFF table from the font, in that"]
  #[doc = " order."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Option<Self>, Never> {
    let Ok(units_per_em) = (match match font.head() {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    })
    .units_per_em();

    Ok(
      ({
        let Ok(explicit_value) = Self::from_cff2(font, units_per_em);
        explicit_value
      })
      .or_else(|| {
        let Ok(explicit_value) = Self::from_cff(font, units_per_em);
        explicit_value
      }),
    )
  }

  #[must_use]
  pub fn from_cff(
    font: &FontRef<'a>,
    units_per_em: u16,
  ) -> core::result::Result<Option<Self>, Never> {
    let cff1 = match match font.cff() {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let glyph_metrics = {
      let Ok(explicit_value) = GlyphHMetrics::new(font);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };

    let top_dict_data = match match cff1.top_dicts().get(0) {
      Ok(value) => Some(value),
      Err(_invalid_font_dictionary) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let top_dict = match match TopDict::new(
      {
        let Ok(value) = cff1.offset_data().as_bytes();
        value
      },
      top_dict_data,
      CompactFontVersion::First,
    ) {
      Ok(value) => Some(value),
      Err(_invalid_font_dictionary) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(Self {
      font: font.clone(),
      glyph_metrics,
      offset_data: cff1.offset_data(),
      global_subrs:
        <::console_core_font_reading::ps::cff::index::Index<'_> as ::core::convert::From<
          ::console_core_font_reading::ps::cff::v1::Index<'_>,
        >>::from(cff1.global_subrs()),
      top_dict,
      version: 1,
      units_per_em,
    }))
  }

  #[must_use]
  pub fn from_cff2(
    font: &FontRef<'a>,
    units_per_em: u16,
  ) -> core::result::Result<Option<Self>, Never> {
    let cff2 = match match font.cff2() {
      ::core::result::Result::Ok(value_) => Some(value_),
      ::core::result::Result::Err(_unreadable_font_data) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };
    let glyph_metrics = {
      let Ok(explicit_value) = GlyphHMetrics::new(font);

      match explicit_value {
        Some(explicit_value_2) => explicit_value_2,
        None => return Ok(None),
      }
    };
    let table_data = cff2.offset_data().as_bytes();
    let top_dict = match match TopDict::new(
      {
        let Ok(value) = table_data;
        value
      },
      cff2.top_dict_data(),
      CompactFontVersion::Second,
    ) {
      Ok(value) => Some(value),
      Err(_invalid_font_dictionary) => None,
    } {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(Self {
      font: font.clone(),
      glyph_metrics,
      offset_data: cff2.offset_data(),
      global_subrs:
        <::console_core_font_reading::ps::cff::index::Index<'_> as ::core::convert::From<
          ::console_core_font_reading::ps::cff::v2::Index<'_>,
        >>::from(cff2.global_subrs()),
      top_dict,
      version: 2,
      units_per_em,
    }))
  }

  #[must_use]
  pub fn is_cff2(&self) -> core::result::Result<Cff2Class, Never> {
    Ok(Cff2Class::from(self.version == 2))
  }

  #[must_use]
  pub fn units_per_em(&self) -> core::result::Result<u16, Never> {
    Ok(self.units_per_em)
  }

  #[doc = " Returns the number of available glyphs."]
  #[must_use]
  pub fn glyph_count(&self) -> core::result::Result<u64, Never> {
    let Ok(migrated_value) =
      console_core_number_conversion::wrapped::<_, u64>(self.top_dict.charstrings.count());

    Ok(migrated_value)
  }

  #[doc = " Returns the number of available subfonts."]
  #[must_use]
  pub fn subfont_count(&self) -> core::result::Result<u32, Never> {
    Ok(self.top_dict.font_dicts.count().max(1))
  }

  #[doc = " Returns the subfont (or Font DICT) index for the given glyph"]
  #[doc = " identifier."]
  #[must_use]
  pub fn subfont_index(&self, glyph_id: GlyphId) -> core::result::Result<u32, Never> {
    let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u32>(
      match self
        .top_dict
        .fd_select
        .as_ref()
        .and_then(|select| select.font_index(glyph_id))
      {
        Some(present) => present,
        None => 0,
      },
    );

    Ok(migrated_value)
  }

  #[doc = " Creates a new subfont for the given index, size, normalized"]
  #[doc = " variation coordinates and hinting state."]
  #[doc = ""]
  #[doc = " The index of a subfont for a particular glyph can be retrieved with"]
  #[doc = " the [`subfont_index`](Self::subfont_index) method."]
  pub fn subfont(
    &self,
    index: u32,
    size: Option<f32>,
    coords: &[F2Dot14],
  ) -> Result<Subfont, Error> {
    let font_dict = self.parse_font_dict(index)?;
    let blend_state = self
      .top_dict
      .var_store
      .clone()
      .map(|store| BlendState::new(store, coords, 0))
      .transpose()?;
    let private_dict =
      PrivateDict::new(self.offset_data, font_dict.private_dict_range, blend_state)?;
    let Ok(upem) = console_core_number_conversion::wrapped::<_, i32>(self.units_per_em);
    let mut scale = size.reject(|_| upem == 0).map(|ppem| {
          let Ok(value) = Fixed::from_bits({
            let Ok(migrated_value) =
              console_core_number_conversion::toward_zero_i32(f64::from(ppem * 64.));
            migrated_value
          });
          value
        } / {
          let Ok(value) = Fixed::from_bits(upem);
          value
        });
    let scale_requested = size.is_some();

    let font_matrix = match self.top_dict.font_matrix {
      Some(top_matrix) => match font_dict.font_matrix {
        Some(sub_matrix) => {
          let scaling = match Requirements::from(top_matrix.scale > 1 && sub_matrix.scale > 1) {
            Requirements::Met => top_matrix.scale.min(sub_matrix.scale),
            Requirements::Unmet => 1,
          };

          let matrix = transform::combine_scaled(&top_matrix.matrix, &sub_matrix.matrix, scaling);
          let Ok(fixed_value) = Fixed::from_bits(sub_matrix.scale);
          let Ok(fixed_value_2) = Fixed::from_bits(top_matrix.scale);
          let Ok(fixed_value_3) = Fixed::from_bits(scaling);
          let upem_2 = fixed_value.mul_div(fixed_value_2, fixed_value_3);

          Some(
            ScaledFontMatrix {
              matrix,
              scale: ({
                let Ok(upem_2_2) = upem_2;
                let Ok(value) = upem_2_2.to_bits();
                value
              }),
            }
            .normalize(),
          )
        }
        None => Some(top_matrix),
      },
      None => font_dict.font_matrix.map(|matrix| matrix.normalize()),
    };

    let mut font_matrix_2 = match font_matrix {
      Some(matrix) => {
        match Equality::from(matrix.scale == upem) {
          Equality::Unequal => {
            let Ok(default_scale) = Fixed::from_i32(64);
            let original_scale = match scale {
              Some(found) => found,
              None => default_scale,
            };
            let Ok(em) = Fixed::from_bits(upem);
            let Ok(divisor) = Fixed::from_bits(matrix.scale);
            let Ok(combined) = original_scale.mul_div(em, divisor);
            scale = Some(combined);
          }
          Equality::Equal => {}
        }

        Some(matrix.matrix)
      }
      None => None,
    };

    match Equality::from(font_matrix_2 == Some(FontMatrix::IDENTITY)) {
      Equality::Equal => {
        font_matrix_2 = None;
      }
      Equality::Unequal => {}
    }

    let Ok(hint_scale) = scale_for_hinting(scale);
    let Ok(hint_state) = HintState::new(&private_dict.hint_params, hint_scale);
    let Ok(is_cff2) = self.is_cff2();

    Ok(Subfont {
      is_cff2: matches!(is_cff2, Cff2Class::Cff2),
      scale,
      scale_requested,
      subrs_offset: private_dict.subrs_offset,
      hint_state,
      store_index: private_dict.store_index,
      font_matrix: font_matrix_2,
      default_width: private_dict.default_width,
      nominal_width: private_dict.nominal_width,
    })
  }

  #[doc = " Loads and scales an outline for the given subfont instance, glyph"]
  #[doc = " identifier and normalized variation coordinates."]
  #[doc = ""]
  #[doc = " Before calling this method, use [`subfont_index`](Self::subfont_index)"]
  #[doc = " to retrieve the subfont index for the desired glyph and then"]
  #[doc = " [`subfont`](Self::subfont) to create an instance of the subfont for a"]
  #[doc = " particular size and location in variation space."]
  #[doc = " Creating subfont instances is not free, so this process is exposed in"]
  #[doc = " discrete steps to allow for caching."]
  #[doc = ""]
  #[doc = " The result is emitted to the specified pen."]
  pub fn draw(
    &self,
    subfont: &Subfont,
    glyph_id: GlyphId,
    coords: &[F2Dot14],
    outline_hinting: crate::explicit_answers::OutlineHinting,
    pen: &mut impl OutlinePen,
  ) -> Result<Option<f32>, Error> {
    let hint = matches!(
      outline_hinting,
      crate::explicit_answers::OutlineHinting::Hinted
    );

    let Ok(cff_data) = self.offset_data.as_bytes();
    let charstrings = self.top_dict.charstrings.clone();
    let charstring_data = (charstrings.get({
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>({
        let Ok(value) = glyph_id.to_u32();
        value
      });
      migrated_value
    }))?;
    let subrs = subfont.subrs(self)?;
    let blend_state = subfont.blend_state(self, coords)?;
    let cs_eval = CharstringEvaluator {
      cff_data,
      charstrings,
      global_subrs: self.global_subrs.clone(),
      subrs,
      blend_state,
      charstring_data,
    };

    let apply_hinting = hint && subfont.scale_requested;
    let Ok(mut pen_sink) = PenSink::new(pen);
    let mut simplifying_adapter = NopFilterSink::new(&mut pen_sink);
    let mut transform = Transform {
      matrix: FontMatrix::IDENTITY,
      scale: subfont.scale,
    };
    let maybe_width = match subfont.font_matrix {
      Some(matrix) => {
        transform.matrix = matrix;

        match Flag::from(apply_hinting) {
          Flag::Set => {
            let Ok(mut transform_sink) =
              HintedTransformingSink::new(&mut simplifying_adapter, matrix);
            let Ok(mut hinting_adapter) =
              HintingSink::new(&subfont.hint_state, &mut transform_sink);
            cs_eval.evaluate(&mut hinting_adapter)
          }
          Flag::Clear => {
            let mut transform_sink =
              TransformSink::from_matrix_scale(&mut simplifying_adapter, matrix, subfont.scale);
            cs_eval.evaluate(&mut transform_sink)
          }
        }
      }
      None => match Flag::from(apply_hinting) {
        Flag::Set => {
          let Ok(mut hinting_adapter) =
            HintingSink::new(&subfont.hint_state, &mut simplifying_adapter);
          cs_eval.evaluate(&mut hinting_adapter)
        }
        Flag::Clear => {
          let mut scaling_adapter = TransformSink::from_matrix_scale(
            &mut simplifying_adapter,
            FontMatrix::IDENTITY,
            subfont.scale,
          );
          cs_eval.evaluate(&mut scaling_adapter)
        }
      },
    }?;
    Ok(
      maybe_width
        .map(|w| w + subfont.nominal_width)
        .or(subfont.default_width)
        .or_else(|| {
          Some({
            let Ok(value) = Fixed::from_i32({
              let Ok(explicit_value) = self.glyph_metrics.advance_width(glyph_id, coords);
              explicit_value
            });
            value
          })
        })
        .map(|w| {
          let w_2 = transform.transform_h_metric(w);

          match Flag::from(hint) {
            Flag::Set => {
              let Ok(value) = ({
                let Ok(value) = w_2.round();
                value
              })
              .to_f32();
              value
            }
            Flag::Clear => {
              let Ok(value) = w_2.to_f32();
              value
            }
          }
        })
        .reject(|w| !((*w) >= 0.0)),
    )
  }

  fn parse_font_dict(&self, subfont_index: u32) -> Result<FontDict, Error> {
    match Equality::from(self.top_dict.font_dicts.count() == 0) {
      Equality::Unequal => {
        let font_dict_data = (self.top_dict.font_dicts.get({
          let Ok(migrated_value) =
            console_core_number_conversion::wrapped::<_, u64>(subfont_index);
          migrated_value
        }))?;
        FontDict::new(font_dict_data)
      }
      Equality::Equal => {
        let range = self.top_dict.private_dict_range.clone();
        Ok(FontDict {
          private_dict_range: u64::from(range.start)..u64::from(range.end),
          font_matrix: None,
        })
      }
    }
  }
}

#[doc = " When hinting, use a modified scale factor."]
#[doc = ""]
#[doc = " See <https://gitlab.freedesktop.org/freetype/freetype/-/blob/80a507a6b8e3d2906ad2c8ba69329bd2fb2a85ef/src/psaux/psft.c#L279>"]
#[must_use]
fn scale_for_hinting(scale: Option<Fixed>) -> core::result::Result<Fixed, Never> {
  let Ok(value) = Fixed::from_bits(i32::wrapping_div(
    {
      let Ok(value) = match scale {
        Some(option_value) => option_value,
        None => Fixed::ONE,
      }
      .to_bits();
      value
    }
    .within_limits_add(32),
    64,
  ));

  Ok(value)
}

struct CharstringEvaluator<'a> {
  cff_data: &'a [u8],
  charstrings: Index<'a>,
  global_subrs: Index<'a>,
  subrs: Option<Index<'a>>,
  blend_state: Option<BlendState<'a>>,
  charstring_data: &'a [u8],
}

impl CharstringEvaluator<'_> {
  fn evaluate(self, sink: &mut impl CommandSink) -> Result<Option<Fixed>, Error> {
    let subrs = match self.subrs {
      Some(found_value) => found_value,
      None => Default::default(),
    };
    let ctx = (self.cff_data, &self.charstrings, &self.global_subrs, &subrs);
    cs::evaluate(&ctx, self.blend_state, self.charstring_data, sink)
  }
}

#[doc = " Specifies local subroutines and hinting parameters for some subset of"]
#[doc = " glyphs in a CFF or CFF2 table."]
#[doc = ""]
#[doc = " This type is designed to be cacheable to avoid re-evaluating the private"]
#[doc = " dict every time a charstring is processed."]
#[doc = ""]
#[doc = " For variable fonts, this is dependent on a location in variation space."]
#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit048_no_unreal_state",
  expect(
    explicit048_no_unreal_state,
    reason = "The CFF version and requested size are independent of the optional subroutine data, transform and computed scale"
  )
)]
pub(crate) struct Subfont {
  is_cff2: bool,
  scale: Option<Fixed>,
  #[doc = " When we have a font matrix, we might force a scale even if the user"]
  #[doc = " requested unscaled output. In this case, we shouldn't apply hinting"]
  #[doc = " and this keeps track of that."]
  scale_requested: bool,
  subrs_offset: Option<u64>,
  pub(crate) hint_state: HintState,
  store_index: u16,
  font_matrix: Option<FontMatrix>,
  default_width: Option<Fixed>,
  nominal_width: Fixed,
}

impl Subfont {
  #[doc = " Returns the local subroutine index."]
  pub fn subrs<'a>(&self, scaler: &Outlines<'a>) -> Result<Option<Index<'a>>, Error> {
    match self.subrs_offset {
      Some(subrs_offset) => {
        let Ok(offset_data) = scaler.offset_data.as_bytes();
        let Ok(indices_from) = console_core_number_conversion::indices_from({
          let Ok(range) = console_core_number_conversion::indices_from(subrs_offset..);
          range
        });
        let index_data = match offset_data.get(indices_from) {
          Some(present) => present,
          None => &[],
        };
        let index = Index::new(index_data, CffVersion::from(self.is_cff2))?;

        Ok(Some(index))
      }
      None => Ok(None),
    }
  }

  #[doc = " Creates a new blend state for the given normalized variation"]
  #[doc = " coordinates."]
  pub fn blend_state<'a>(
    &self,
    scaler: &Outlines<'a>,
    coords: &'a [F2Dot14],
  ) -> Result<Option<BlendState<'a>>, Error> {
    match scaler.top_dict.var_store.clone() {
      Some(var_store) => {
        let blend_state = BlendState::new(var_store, coords, self.store_index)?;

        Ok(Some(blend_state))
      }
      None => Ok(None),
    }
  }
}

#[doc = " Entries that we parse from the Private DICT to support charstring"]
#[doc = " evaluation."]
struct PrivateDict {
  hint_params: HintParams,
  subrs_offset: Option<u64>,
  store_index: u16,
  default_width: Option<Fixed>,
  nominal_width: Fixed,
}

impl PrivateDict {
  fn new(
    data: FontData,
    range: Range<u64>,
    blend_state: Option<BlendState<'_>>,
  ) -> Result<Self, Error> {
    let private_dict_data = data.read_array(range.clone())?;
    let mut dict = Self {
      hint_params: HintParams::default(),
      subrs_offset: None,
      store_index: 0,
      default_width: None,
      nominal_width: Fixed::ZERO,
    };

    for entry in dict::entries(private_dict_data, blend_state) {
      use dict::Entry::*;

      {
        let match_value = { entry? };

        match match_value {
          DefaultWidthX(width) => {
            dict.default_width = Some({
              let Ok(value) = width.floor();
              value
            })
          }
          NominalWidthX(width) => {
            dict.nominal_width = {
              let Ok(value) = width.floor();
              value
            }
          }
          BlueValues(values) => dict.hint_params.blues = values,
          FamilyBlues(values) => dict.hint_params.family_blues = values,
          OtherBlues(values) => dict.hint_params.other_blues = values,
          FamilyOtherBlues(values) => dict.hint_params.family_other_blues = values,
          BlueScale(value) => dict.hint_params.blue_scale = value,
          BlueShift(value) => dict.hint_params.blue_shift = value,
          BlueFuzz(value) => dict.hint_params.blue_fuzz = value,
          LanguageGroup(group) => dict.hint_params.language_group = group,

          SubrsOffset(offset) => {
            let checked_value_2 = range
              .start
              .checked_add(offset)
              .ok_or(ReadError::OutOfBounds)?;
            dict.subrs_offset = Some(checked_value_2)
          }
          VariationStoreIndex(index) => dict.store_index = index,
          dict::Entry::Version(..)
          | dict::Entry::Notice(..)
          | dict::Entry::FullName(..)
          | dict::Entry::FamilyName(..)
          | dict::Entry::Weight(..)
          | dict::Entry::FontBbox(..)
          | dict::Entry::CharstringsOffset(..)
          | dict::Entry::PrivateDictRange(..)
          | dict::Entry::VariationStoreOffset(..)
          | dict::Entry::Copyright(..)
          | dict::Entry::IsFixedPitch(..)
          | dict::Entry::ItalicAngle(..)
          | dict::Entry::UnderlinePosition(..)
          | dict::Entry::UnderlineThickness(..)
          | dict::Entry::PaintType(..)
          | dict::Entry::CharstringType(..)
          | dict::Entry::FontMatrix(..)
          | dict::Entry::StrokeWidth(..)
          | dict::Entry::FdArrayOffset(..)
          | dict::Entry::FdSelectOffset(..)
          | dict::Entry::ExpansionFactor(..)
          | dict::Entry::Encoding(..)
          | dict::Entry::Charset(..)
          | dict::Entry::UniqueId(..)
          | dict::Entry::Xuid
          | dict::Entry::SyntheticBase(..)
          | dict::Entry::PostScript(..)
          | dict::Entry::BaseFontName(..)
          | dict::Entry::BaseFontBlend
          | dict::Entry::Ros { .. }
          | dict::Entry::CidFontVersion(..)
          | dict::Entry::CidFontRevision(..)
          | dict::Entry::CidFontType(..)
          | dict::Entry::CidCount(..)
          | dict::Entry::UidBase(..)
          | dict::Entry::FontName(..)
          | dict::Entry::StdHw(..)
          | dict::Entry::StdVw(..)
          | dict::Entry::StemSnapH(..)
          | dict::Entry::StemSnapV(..)
          | dict::Entry::ForceBold(..)
          | dict::Entry::InitialRandomSeed(..) => {}
        }
      }
    }

    Ok(dict)
  }
}

#[doc = " Entries that we parse from a Font DICT."]
#[derive(Clone)]
struct FontDict {
  private_dict_range: Range<u64>,
  font_matrix: Option<ScaledFontMatrix>,
}

impl FontDict {
  fn new(font_dict_data: &[u8]) -> Result<Self, Error> {
    let mut range = None;
    let mut font_matrix = None;

    for entry in dict::entries(font_dict_data, None) {
      {
        let match_value = { entry? };

        match match_value {
          dict::Entry::PrivateDictRange(r) => {
            range = Some(r);
          }

          dict::Entry::FontMatrix(matrix) => font_matrix = Some(matrix),
          dict::Entry::Version(..)
          | dict::Entry::Notice(..)
          | dict::Entry::FullName(..)
          | dict::Entry::FamilyName(..)
          | dict::Entry::Weight(..)
          | dict::Entry::FontBbox(..)
          | dict::Entry::CharstringsOffset(..)
          | dict::Entry::VariationStoreOffset(..)
          | dict::Entry::Copyright(..)
          | dict::Entry::IsFixedPitch(..)
          | dict::Entry::ItalicAngle(..)
          | dict::Entry::UnderlinePosition(..)
          | dict::Entry::UnderlineThickness(..)
          | dict::Entry::PaintType(..)
          | dict::Entry::CharstringType(..)
          | dict::Entry::StrokeWidth(..)
          | dict::Entry::FdArrayOffset(..)
          | dict::Entry::FdSelectOffset(..)
          | dict::Entry::BlueValues(..)
          | dict::Entry::OtherBlues(..)
          | dict::Entry::FamilyBlues(..)
          | dict::Entry::FamilyOtherBlues(..)
          | dict::Entry::SubrsOffset(..)
          | dict::Entry::VariationStoreIndex(..)
          | dict::Entry::BlueScale(..)
          | dict::Entry::BlueShift(..)
          | dict::Entry::BlueFuzz(..)
          | dict::Entry::LanguageGroup(..)
          | dict::Entry::ExpansionFactor(..)
          | dict::Entry::Encoding(..)
          | dict::Entry::Charset(..)
          | dict::Entry::UniqueId(..)
          | dict::Entry::Xuid
          | dict::Entry::SyntheticBase(..)
          | dict::Entry::PostScript(..)
          | dict::Entry::BaseFontName(..)
          | dict::Entry::BaseFontBlend
          | dict::Entry::Ros { .. }
          | dict::Entry::CidFontVersion(..)
          | dict::Entry::CidFontRevision(..)
          | dict::Entry::CidFontType(..)
          | dict::Entry::CidCount(..)
          | dict::Entry::UidBase(..)
          | dict::Entry::FontName(..)
          | dict::Entry::StdHw(..)
          | dict::Entry::StdVw(..)
          | dict::Entry::DefaultWidthX(..)
          | dict::Entry::NominalWidthX(..)
          | dict::Entry::StemSnapH(..)
          | dict::Entry::StemSnapV(..)
          | dict::Entry::ForceBold(..)
          | dict::Entry::InitialRandomSeed(..) => {}
        }
      }
    }

    Ok(Self {
      private_dict_range: { range.ok_or(Error::MissingPrivateDict)? },
      font_matrix,
    })
  }
}

#[doc = " Entries that we parse from the Top DICT that are required to support"]
#[doc = " charstring evaluation."]
#[derive(Clone)]
struct TopDict<'a> {
  charstrings: Index<'a>,
  font_dicts: Index<'a>,
  fd_select: Option<FdSelect<'a>>,
  private_dict_range: Range<u32>,
  font_matrix: Option<ScaledFontMatrix>,
  var_store: Option<ItemVariationStore<'a>>,
}

impl<'a> TopDict<'a> {
  fn new(
    table_data: &'a [u8],
    top_dict_data: &'a [u8],
    compact_font_version: CompactFontVersion,
  ) -> Result<Self, Error> {
    let is_cff2 = matches!(compact_font_version, CompactFontVersion::Second);

    let mut items = Self {
      charstrings: Index::default(),
      font_dicts: Index::default(),
      fd_select: None,
      private_dict_range: 0..0,
      font_matrix: None,
      var_store: None,
    };

    for entry in dict::entries(top_dict_data, None) {
      let match_value = { entry? };

      match match_value {
        dict::Entry::CharstringsOffset(offset) => {
          let Ok(offset_suffix) = console_core_number_conversion::indices_from(offset..);
          let Ok(indices_from) = console_core_number_conversion::indices_from(offset_suffix);
          let index = Index::new(
            match table_data.get(indices_from) {
              Some(present) => present,
              None => &[],
            },
            CffVersion::from(is_cff2),
          )?;
          items.charstrings = index;
        }
        dict::Entry::FdArrayOffset(offset) => {
          let Ok(offset_suffix_2) = console_core_number_conversion::indices_from(offset..);
          let Ok(indices_from) = console_core_number_conversion::indices_from(offset_suffix_2);
          let index = Index::new(
            match table_data.get(indices_from) {
              Some(present) => present,
              None => &[],
            },
            CffVersion::from(is_cff2),
          )?;
          items.font_dicts = index;
        }
        dict::Entry::FdSelectOffset(offset) => {
          let read = FdSelect::read({
            let Ok(offset_suffix_3) = console_core_number_conversion::indices_from(offset..);
            let Ok(indices_from) = console_core_number_conversion::indices_from(offset_suffix_3);
            let Ok(value) = FontData::new(match table_data.get(indices_from) {
              Some(present) => present,
              None => &[],
            });
            value
          })?;
          items.fd_select = Some(read);
        }
        dict::Entry::PrivateDictRange(range) => {
          let Ok(start_u32) = console_core_number_conversion::wrapped::<_, u32>(range.start);
          let Ok(end_u32) = console_core_number_conversion::wrapped::<_, u32>(range.end);
          items.private_dict_range = start_u32..(end_u32);
        }
        dict::Entry::FontMatrix(matrix) => {
          items.font_matrix = Some(matrix.normalize());
        }
        dict::Entry::VariationStoreOffset(offset) => {
          match Flag::from(is_cff2) {
            Flag::Clear => continue,
            Flag::Set => {}
          }

          let offset_2 = offset.checked_add(2).ok_or(ReadError::OutOfBounds)?;
          let read = ItemVariationStore::read({
            let Ok(offset_2_suffix) = console_core_number_conversion::indices_from(offset_2..);
            let Ok(indices_from) = console_core_number_conversion::indices_from(offset_2_suffix);
            let Ok(value) = FontData::new(match table_data.get(indices_from) {
              Some(option_value) => option_value,
              None => &[],
            });
            value
          })?;
          items.var_store = Some(read);
        }
        dict::Entry::Version(..)
        | dict::Entry::Notice(..)
        | dict::Entry::FullName(..)
        | dict::Entry::FamilyName(..)
        | dict::Entry::Weight(..)
        | dict::Entry::FontBbox(..)
        | dict::Entry::Copyright(..)
        | dict::Entry::IsFixedPitch(..)
        | dict::Entry::ItalicAngle(..)
        | dict::Entry::UnderlinePosition(..)
        | dict::Entry::UnderlineThickness(..)
        | dict::Entry::PaintType(..)
        | dict::Entry::CharstringType(..)
        | dict::Entry::StrokeWidth(..)
        | dict::Entry::BlueValues(..)
        | dict::Entry::OtherBlues(..)
        | dict::Entry::FamilyBlues(..)
        | dict::Entry::FamilyOtherBlues(..)
        | dict::Entry::SubrsOffset(..)
        | dict::Entry::VariationStoreIndex(..)
        | dict::Entry::BlueScale(..)
        | dict::Entry::BlueShift(..)
        | dict::Entry::BlueFuzz(..)
        | dict::Entry::LanguageGroup(..)
        | dict::Entry::ExpansionFactor(..)
        | dict::Entry::Encoding(..)
        | dict::Entry::Charset(..)
        | dict::Entry::UniqueId(..)
        | dict::Entry::Xuid
        | dict::Entry::SyntheticBase(..)
        | dict::Entry::PostScript(..)
        | dict::Entry::BaseFontName(..)
        | dict::Entry::BaseFontBlend
        | dict::Entry::Ros { .. }
        | dict::Entry::CidFontVersion(..)
        | dict::Entry::CidFontRevision(..)
        | dict::Entry::CidFontType(..)
        | dict::Entry::CidCount(..)
        | dict::Entry::UidBase(..)
        | dict::Entry::FontName(..)
        | dict::Entry::StdHw(..)
        | dict::Entry::StdVw(..)
        | dict::Entry::DefaultWidthX(..)
        | dict::Entry::NominalWidthX(..)
        | dict::Entry::StemSnapH(..)
        | dict::Entry::StemSnapV(..)
        | dict::Entry::ForceBold(..)
        | dict::Entry::InitialRandomSeed(..) => {}
      }
    }

    Ok(items)
  }
}

#[doc = " Command sink that sends the results of charstring evaluation to"]
#[doc = " an [OutlinePen]."]
struct PenSink<'a, P>(&'a mut P);

impl<'a, P> PenSink<'a, P> {
  fn new(pen: &'a mut P) -> core::result::Result<Self, Never> {
    Ok(Self(pen))
  }
}

impl<P> CommandSink for PenSink<'_, P>
where
  P: OutlinePen,
{
  fn move_to(&mut self, x: Fixed, y: Fixed) {
    self.0.move_to(
      {
        let Ok(value) = x.to_f32();
        value
      },
      {
        let Ok(value) = y.to_f32();
        value
      },
    );
  }

  fn line_to(&mut self, x: Fixed, y: Fixed) {
    self.0.line_to(
      {
        let Ok(value) = x.to_f32();
        value
      },
      {
        let Ok(value) = y.to_f32();
        value
      },
    );
  }

  fn curve_to(&mut self, cx0: Fixed, cy0: Fixed, cx1: Fixed, cy1: Fixed, x: Fixed, y: Fixed) {
    self.0.curve_to(
      {
        let Ok(value) = cx0.to_f32();
        value
      },
      {
        let Ok(value) = cy0.to_f32();
        value
      },
      {
        let Ok(value) = cx1.to_f32();
        value
      },
      {
        let Ok(value) = cy1.to_f32();
        value
      },
      {
        let Ok(value) = x.to_f32();
        value
      },
      {
        let Ok(value) = y.to_f32();
        value
      },
    );
  }

  fn close(&mut self) {
    self.0.close();
  }
}

#[doc = " Command sink adapter that applies a transform to hinted coordinates."]
struct HintedTransformingSink<'a, S> {
  inner: &'a mut S,
  matrix: FontMatrix,
}

impl<'a, S> HintedTransformingSink<'a, S> {
  fn new(sink: &'a mut S, matrix: FontMatrix) -> core::result::Result<Self, Never> {
    Ok(Self {
      inner: sink,
      matrix,
    })
  }

  #[must_use]
  fn transform(&self, x: Fixed, y: Fixed) -> core::result::Result<(Fixed, Fixed), Never> {
    let Ok((x_2, y_2)) = self.matrix.transform(
      {
        let Ok(value) = Fixed::from_bits(i32::wrapping_shr(
          {
            let Ok(value) = x.to_bits();
            value
          },
          10_u32,
        ));
        value
      },
      {
        let Ok(value) = Fixed::from_bits(i32::wrapping_shr(
          {
            let Ok(value) = y.to_bits();
            value
          },
          10_u32,
        ));
        value
      },
    );

    Ok((
      ({
        let Ok(value) = Fixed::from_bits(i32::wrapping_shl(
          {
            let Ok(value) = x_2.to_bits();
            value
          },
          10_u32,
        ));
        value
      }),
      ({
        let Ok(value) = Fixed::from_bits(i32::wrapping_shl(
          {
            let Ok(value) = y_2.to_bits();
            value
          },
          10_u32,
        ));
        value
      }),
    ))
  }
}

impl<S: CommandSink> CommandSink for HintedTransformingSink<'_, S> {
  fn hstem(&mut self, y: Fixed, dy: Fixed) {
    self.inner.hstem(y, dy);
  }

  fn vstem(&mut self, x: Fixed, dx: Fixed) {
    self.inner.vstem(x, dx);
  }

  fn hint_mask(&mut self, mask: &[u8]) {
    self.inner.hint_mask(mask);
  }

  fn counter_mask(&mut self, mask: &[u8]) {
    self.inner.counter_mask(mask);
  }

  fn clear_hints(&mut self) {
    self.inner.clear_hints();
  }

  fn move_to(&mut self, x: Fixed, y: Fixed) {
    let (x_2, y_2) = {
      let Ok(explicit_value) = self.transform(x, y);
      explicit_value
    };
    self.inner.move_to(x_2, y_2);
  }

  fn line_to(&mut self, x: Fixed, y: Fixed) {
    let (x_2, y_2) = {
      let Ok(explicit_value) = self.transform(x, y);
      explicit_value
    };
    self.inner.line_to(x_2, y_2);
  }

  fn curve_to(&mut self, cx1: Fixed, cy1: Fixed, cx2: Fixed, cy2: Fixed, x: Fixed, y: Fixed) {
    let (cx1_2, cy1_2) = {
      let Ok(explicit_value) = self.transform(cx1, cy1);
      explicit_value
    };
    let (cx2_2, cy2_2) = {
      let Ok(explicit_value) = self.transform(cx2, cy2);
      explicit_value
    };
    let (x_2, y_2) = {
      let Ok(explicit_value) = self.transform(x, y);
      explicit_value
    };
    self.inner.curve_to(cx1_2, cy1_2, cx2_2, cy2_2, x_2, y_2);
  }

  fn close(&mut self) {
    self.inner.close();
  }

  fn finish(&mut self) {
    self.inner.finish();
  }
}

#[cfg(test)]
mod tests {
  use console_core_iteration::reject::*;
  use super::{super::pen::SvgPen, *};
  use crate::{
    MetadataProvider,
    outline::{HintingInstance, HintingOptions},
    prelude::{LocationRef, Size},
  };

  use console_core_font_reading::FontRef;
  use console_core_font_reading::ps::hinting::Blues;
  use console_core_font_reading::tables::cff2::Cff2;

  #[test]
  fn read_cff_static() -> Result<(), console_core_font_reading::ps::error::Error> {
    let font = FontRef::new(console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED)?;
    let cff = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let Ok(is_cff2) = cff.is_cff2();
    assert!(!matches!(is_cff2, Cff2Class::Cff2));
    assert!(cff.top_dict.var_store.is_none());
    assert!(cff.top_dict.font_dicts.count() == 0);
    assert!(!cff.top_dict.private_dict_range.is_empty());
    assert!(cff.top_dict.fd_select.is_none());
    assert_eq!(
      ({
        let Ok(explicit_value) = cff.subfont_count();
        explicit_value
      }),
      1
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = cff.subfont_index({
          let Ok(value) = GlyphId::new(1);
          value
        });
        explicit_value
      }),
      0
    );
    assert_eq!(cff.global_subrs.count(), 17);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn read_cff2_static() -> Result<(), console_core_font_reading::ps::error::Error> {
    let font = FontRef::new(console_core_font_fixtures::CANTARELL_VF_TRIMMED)?;
    let cff = ({
      let Ok(explicit_value) = Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let Ok(is_cff2) = cff.is_cff2();
    assert!(matches!(is_cff2, Cff2Class::Cff2));
    assert!(cff.top_dict.var_store.is_some());
    assert!(cff.top_dict.font_dicts.count() != 0);
    assert!(cff.top_dict.private_dict_range.is_empty());
    assert!(cff.top_dict.fd_select.is_none());
    assert_eq!(
      ({
        let Ok(explicit_value) = cff.subfont_count();
        explicit_value
      }),
      1
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = cff.subfont_index({
          let Ok(value) = GlyphId::new(1);
          value
        });
        explicit_value
      }),
      0
    );
    assert_eq!(cff.global_subrs.count(), 0);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn read_example_cff2_table() -> Result<(), console_core_font_reading::ps::error::Error> {
    let cff2 = Cff2::read({
      let Ok(value) = FontData::new(console_core_font_fixtures::cff2::EXAMPLE);
      value
    })?;
    let top_dict = TopDict::new(
      {
        let Ok(value) = cff2.offset_data().as_bytes();
        value
      },
      cff2.top_dict_data(),
      CompactFontVersion::Second,
    )?;
    assert!(top_dict.var_store.is_some());
    assert!(top_dict.font_dicts.count() != 0);
    assert!(top_dict.private_dict_range.is_empty());
    assert!(top_dict.fd_select.is_none());
    let Ok(count) = cff2.global_subrs().count();
    assert_eq!(count, 0);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn cff2_variable_outlines_match_freetype() -> Result<(), crate::outline::error::DrawError> {
    compare_glyphs(
      console_core_font_fixtures::CANTARELL_VF_TRIMMED,
      console_core_font_fixtures::CANTARELL_VF_TRIMMED_GLYPHS,
    )
  }

  #[test]
  fn cff_static_outlines_match_freetype() -> Result<(), crate::outline::error::DrawError> {
    compare_glyphs(
      console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED,
      console_core_font_fixtures::NOTO_SERIF_DISPLAY_TRIMMED_GLYPHS,
    )
  }

  #[test]
  fn unhinted_ends_with_close() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CANTARELL_VF_TRIMMED)?;
    let glyph = ({
      let Ok(explicit_value) = font.outline_glyphs().get({
        let Ok(value) = GlyphId::new(1);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "fixture has no outline for the glyph",
    ))?;
    let mut svg = SvgPen::default();
    glyph.draw(
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      &mut svg,
    )?;
    assert!(svg.to_string().ends_with('Z'));
    ::core::result::Result::Ok(())
  }

  #[test]
  fn hinted_ends_with_close() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CANTARELL_VF_TRIMMED)?;
    let glyphs = font.outline_glyphs();
    let hinter = HintingInstance::new(
      &glyphs,
      {
        let Ok(explicit_value) = Size::unscaled();
        explicit_value
      },
      LocationRef::default(),
      HintingOptions::default(),
    )?;
    let glyph = ({
      let Ok(explicit_value) = glyphs.get({
        let Ok(value) = GlyphId::new(1);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    let mut svg = SvgPen::default();
    glyph.draw(&hinter, &mut svg)?;
    assert!(svg.to_string().ends_with('Z'));
    ::core::result::Result::Ok(())
  }

  #[doc = " Ensure we don't reject an empty Private DICT"]
  #[test]
  fn empty_private_dict() -> Result<(), console_core_font_reading::ps::error::Error> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_ICONS_SUBSET)?;
    let outlines = ({
      let Ok(explicit_value) = super::Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    assert!(outlines.top_dict.private_dict_range.is_empty());
    let font_dict = outlines.parse_font_dict(0)?;
    assert!(font_dict.private_dict_range.is_empty());
    ::core::result::Result::Ok(())
  }

  #[doc = " Fuzzer caught add with overflow when computing subrs offset."]
  #[doc = " See <https://issues.oss-fuzz.com/issues/377965575>"]
  #[test]
  fn subrs_offset_overflow() {
    let private_dict =
      console_core_font_fixtures::be_buffer! { (0u32), (29u8), (-1i32), (19u8) }.to_vec();

    assert!(matches!(
      PrivateDict::new(
        {
          let Ok(value) = FontData::new(&private_dict);
          value
        },
        4..({
          let Ok(fixed_index) = console_core_number_conversion::fixed_index(private_dict.len());

          fixed_index
        }),
        None
      ),
      Err(Error::Read(ReadError::OutOfBounds))
    ));
  }

  #[test]
  fn top_dict_ivs_offset_overflow() {
    let top_dict = console_core_font_fixtures::be_buffer! { (29u8), (-1i32), (24u8) }.to_vec();

    assert!(matches!(
      TopDict::new(&[], &top_dict, CompactFontVersion::Second),
      Err(Error::Read(ReadError::OutOfBounds))
    ));
  }

  #[doc = " Actually apply a scale when the computed scale factor is"]
  #[doc = " equal to Fixed::ONE."]
  #[doc = ""]
  #[doc = " Specifically, when upem = 512 and ppem = 8, this results in"]
  #[doc = " a scale factor of 65536 which was being interpreted as an"]
  #[doc = " unscaled draw request."]
  #[test]
  fn proper_scaling_when_factor_equals_fixed_one()
  -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_ICONS_SUBSET)?;
    assert_eq!(
      ({
        let head = font.head()?;
        let Ok(value) = head.units_per_em();
        value
      }),
      512
    );
    let glyphs = font.outline_glyphs();
    let glyph = ({
      let Ok(explicit_value) = glyphs.get({
        let Ok(value) = GlyphId::new(1);
        value
      });
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    let mut svg = SvgPen::with_precision(6);
    glyph.draw(
      (
        ({
          let Ok(explicit_value) = Size::new(8.0);
          explicit_value
        }),
        LocationRef::default(),
      ),
      &mut svg,
    )?;

    assert!(svg.starts_with("M6.328125,7.000000 L1.671875,7.000000"));
    ::core::result::Result::Ok(())
  }

  #[doc = " For the given font data and extracted outlines, parse the extracted"]
  #[doc = " outline data into a set of expected values and compare these with the"]
  #[doc = " results generated by the scaler."]
  #[doc = ""]
  #[doc = " This will compare all outlines at various sizes and (for variable"]
  #[doc = " fonts), locations in variation space."]
  fn compare_glyphs(
    font_data: &[u8],
    expected_outlines: &str,
  ) -> Result<(), crate::outline::error::DrawError> {
    use super::super::testing;
    let font = FontRef::new(font_data)?;
    let expected_outlines_2 = testing::parse_glyph_outlines(expected_outlines)?;
    let outlines = ({
      let Ok(explicit_value) = super::Outlines::new(&font);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let mut path = testing::Path::default();

    for expected_outline in &expected_outlines_2 {
      match Requirements::from(
        ::core::matches!(
          f32::classify(expected_outline.size.0),
          ::core::num::FpCategory::Zero
        ) && !expected_outline.coords.is_empty(),
      ) {
        Requirements::Met => continue,
        Requirements::Unmet => {}
      }

      let size = (!::core::matches!(
        f32::classify(expected_outline.size.0),
        ::core::num::FpCategory::Zero
      ))
      .then_some(expected_outline.size.0);
      path.elements.clear();
      let subfont = outlines.subfont(
        {
          let Ok(explicit_value) = outlines.subfont_index(expected_outline.glyph_id);
          explicit_value
        },
        size,
        &expected_outline.coords,
      )?;
      outlines.draw(
        &subfont,
        expected_outline.glyph_id,
        &expected_outline.coords,
        crate::explicit_answers::OutlineHinting::Unhinted,
        &mut path,
      )?;

      assert_eq!(
        path.elements, expected_outline.path,
        "path for glyph {} at size {} with coordinates {:?}",
        expected_outline.glyph_id, expected_outline.size.0, expected_outline.coords,
      );
    }

    Ok(())
  }

  #[test]
  fn capture_family_other_blues() -> Result<(), crate::outline::error::DrawError> {
    let private_dict_data = console_core_font_fixtures::cff2::EXAMPLE
      .get(0x4f..=0xc0)
      .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
    let store = ItemVariationStore::read({
      let checked_value = console_core_font_fixtures::cff2::EXAMPLE
        .get(18..)
        .ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
      let Ok(value) = FontData::new(checked_value);
      value
    })?;
    let coords = &[({
      let Ok(value) = F2Dot14::from_f32(0.0);
      value
    })];
    let blend_state = BlendState::new(store, coords, 0)?;
    let private_dict = PrivateDict::new(
      {
        let Ok(value) = FontData::new(private_dict_data);
        value
      },
      0..({
        let Ok(fixed_index) =
          console_core_number_conversion::fixed_index(private_dict_data.len());

        fixed_index
      }),
      Some(blend_state),
    )?;

    assert_eq!(
      private_dict.hint_params.family_other_blues,
      Blues::new(
        [-249.0, -239.0]
          .map(|input| {
            let Ok(value) = Fixed::from_f64(input);
            value
          })
          .into_iter()
      )
    );

    Ok(())
  }

  #[test]
  fn implied_seac() -> ::core::result::Result<(), crate::outline::error::DrawError> {
    let font = FontRef::new(console_core_font_fixtures::CHARSTRING_PATH_OPS)?;
    let glyphs = font.outline_glyphs();
    let Ok(gid) = GlyphId::new(3);
    let glyph_name = ({
      let Ok(explicit_value) = font.glyph_names().get(gid);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    assert_eq!(glyph_name, "Scaron");
    let glyph = ({
      let Ok(explicit_value) = glyphs.get(gid);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing fixture entry",
    ))?;
    let mut pen = SvgPen::new();
    glyph.draw(
      (
        ({
          let Ok(explicit_value) = Size::unscaled();
          explicit_value
        }),
        LocationRef::default(),
      ),
      &mut pen,
    )?;

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(
      pen.to_string().chars().reject(|ch| *ch != 'Z').count(),
    );
    assert_eq!(fixed_index, 2);
    ::core::result::Result::Ok(())
  }

  #[test]
  fn implied_seac_clears_hints() -> Result<(), console_core_font_reading::ps::error::Error> {
    let font = FontRef::new(console_core_font_fixtures::CHARSTRING_PATH_OPS)?;
    let outlines = ({
      let Ok(explicit_value) = Outlines::from_cff(&font, 1000);
      explicit_value
    })
    .ok_or(console_core_font_reading::ReadError::MalformedData(
      "missing glyph fixture data",
    ))?;
    let subfont = outlines.subfont(0, Some(16.0), &[])?;
    let Ok(cff_data) = outlines.offset_data.as_bytes();
    let charstrings = outlines.top_dict.charstrings.clone();
    let charstring_data = charstrings.get(3)?;
    let subrs = subfont.subrs(&outlines)?;
    let blend_state = None;
    let cs_eval = CharstringEvaluator {
      cff_data,
      charstrings,
      global_subrs: outlines.global_subrs.clone(),
      subrs,
      blend_state,
      charstring_data,
    };

    struct ClearHintsCountingSink(u32);

    impl CommandSink for ClearHintsCountingSink {
      fn move_to(&mut self, _: Fixed, _: Fixed) {}

      fn line_to(&mut self, _: Fixed, _: Fixed) {}

      fn curve_to(&mut self, _: Fixed, _: Fixed, _: Fixed, _: Fixed, _: Fixed, _: Fixed) {}

      fn close(&mut self) {}

      fn clear_hints(&mut self) {
        self.0 = u32::wrapping_add(self.0, 1);
      }
    }

    let mut sink = ClearHintsCountingSink(0);
    cs_eval.evaluate(&mut sink)?;

    assert_eq!(sink.0, 2);
    ::core::result::Result::Ok(())
  }

  const TRANSFORM: FontMatrix = {
    let Ok(value) = FontMatrix::from_elements([
      Fixed::ONE,
      Fixed::ZERO,
      ({
        let Ok(value) = Fixed::from_bits(10945);
        value
      }),
      Fixed::ONE,
      Fixed::ZERO,
      Fixed::ZERO,
    ]);
    value
  };

  #[test]
  fn hinted_transform_sink() {
    let input = [(383i32, 117i32), (450, 20), (555, -34), (683, -34)].map(|(x, y)| {
      (
        ({
          let Ok(value) = Fixed::from_bits(i32::wrapping_shl(x, 10_u32));
          value
        }),
        ({
          let Ok(value) = Fixed::from_bits(i32::wrapping_shl(y, 10_u32));
          value
        }),
      )
    });
    let expected = [(403, 117i32), (453, 20), (549, -34), (677, -34)].map(|(x, y)| {
      (
        ({
          let Ok(value) = Fixed::from_bits(i32::wrapping_shl(x, 10_u32));
          value
        }),
        ({
          let Ok(value) = Fixed::from_bits(i32::wrapping_shl(y, 10_u32));
          value
        }),
      )
    });
    let mut dummy = ();
    let Ok(sink) = HintedTransformingSink::new(&mut dummy, TRANSFORM);
    let transformed = input.map(|(x, y)| {
      let Ok(explicit_value) = sink.transform(x, y);
      explicit_value
    });
    assert_eq!(transformed, expected);
  }

  #[doc = " See <https://github.com/googlefonts/fontations/issues/1638>"]
  #[test]
  fn nested_font_matrices() -> ::core::result::Result<(), &'static str> {
    let font = FontRef::new(console_core_font_fixtures::MATERIAL_ICONS_SUBSET_MATRIX)
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let outlines = match Outlines::from_cff(&font, 512) {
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

    let top_matrix = outlines
      .top_dict
      .font_matrix
      .ok_or("missing top dictionary matrix")?;
    let expected_top_matrix = [65536, 0, 5604, 65536, 0, 0].map(|input| {
      let Ok(value) = Fixed::from_bits(input);
      value
    });
    assert_eq!(
      ({
        let Ok(value) = top_matrix.matrix.elements();
        value
      }),
      expected_top_matrix
    );
    assert_eq!(top_matrix.scale, 512);

    let map_err = outlines
      .parse_font_dict(0)
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let sub_matrix = map_err
      .font_matrix
      .ok_or("missing subfont dictionary matrix")?;
    let expected_sub_matrix = [327680, 0, 0, 327680, 0, 0].map(|input| {
      let Ok(value) = Fixed::from_bits(input);
      value
    });
    assert_eq!(
      ({
        let Ok(value) = sub_matrix.matrix.elements();
        value
      }),
      expected_sub_matrix
    );
    assert_eq!(sub_matrix.scale, 10);

    let subfont = outlines
      .subfont(0, Some(24.0), &[])
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let expected_combined_matrix = [65536, 0, 5604, 65536, 0, 0].map(|input| {
      let Ok(value) = Fixed::from_bits(input);
      value
    });
    let matrix = subfont.font_matrix.ok_or("missing combined matrix")?;
    let Ok(elements) = matrix.elements();
    assert_eq!(elements, expected_combined_matrix);
    let scale = subfont.scale.ok_or("missing combined scale")?;
    let Ok(bits) = scale.to_bits();
    assert_eq!(bits, 98304);
    ::core::result::Result::Ok(())
  }

  #[doc = " OSS fuzz caught add with overflow for hint scale computation."]
  #[doc = " See <https://oss-fuzz.com/testcase-detail/6498790355042304>"]
  #[doc = " and <https://issues.oss-fuzz.com/issues/444024349>"]
  #[test]
  fn subfont_hint_scale_overflow() {
    let _ = {
      let Ok(explicit_value) = scale_for_hinting(Some({
        let Ok(value) = Fixed::from_bits(i32::MAX);
        value
      }));
      explicit_value
    };
  }
}
