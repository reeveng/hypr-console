use std::collections::BTreeMap;

use serde::ser::Error as _;
use serde::{Deserialize, Serialize, Serializer};

use crate::canonical_json::{CanonicalJsonError, canonical_json_bytes};
use crate::finite::ContainsNonFiniteNumber;
use crate::version::THEME_CONTRACT_V1;
use crate::wire::{
    ThemeCanvasPaintWireV1, ThemeInsetsWireV1, ThemeLineHeightWireV1, ThemeRuleSetWireV1,
    deserialize_optional_non_null,
};

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagramThemeSpecWireV1 {
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub mermaid: Option<MermaidThemeCompatibilityWireV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub typography: Option<ThemeTypographySpecWireV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub styles: Option<Vec<ThemeRuleSetWireV1>>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub canvas: Option<ThemeCanvasSpecWireV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub effects: Option<Vec<ThemeEffectEntryWireV1>>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub requirements: Option<ThemeRequirementsWireV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub assets: Option<ThemeAssetsWireV1>,
}

impl DiagramThemeSpecWireV1 {
    #[must_use]
    pub const fn spec_schema_version() -> u32 {
        THEME_CONTRACT_V1.spec_schema_version()
    }

    pub fn canonical_json_bytes(&self) -> Result<Vec<u8>, CanonicalJsonError> {
        match {
            ::core::primitive::bool::then_some(self.contains_non_finite_number(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(CanonicalJsonError::invalid_input(
                    "complete theme spec contains a non-finite number",
                ));
            },
            ::core::option::Option::None => {},
        }

        canonical_json_bytes(&self.encode())
    }

    #[must_use]
    const fn encode(&self) -> DiagramThemeSpecWireV1Encode<'_> {
        DiagramThemeSpecWireV1Encode {
            mermaid: &self.mermaid,
            typography: &self.typography,
            styles: &self.styles,
            canvas: &self.canvas,
            effects: &self.effects,
            requirements: &self.requirements,
            assets: &self.assets,
        }
    }
}

#[derive(Serialize)]
struct DiagramThemeSpecWireV1Encode<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    mermaid: &'a Option<MermaidThemeCompatibilityWireV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    typography: &'a Option<ThemeTypographySpecWireV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    styles: &'a Option<Vec<ThemeRuleSetWireV1>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canvas: &'a Option<ThemeCanvasSpecWireV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effects: &'a Option<Vec<ThemeEffectEntryWireV1>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requirements: &'a Option<ThemeRequirementsWireV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assets: &'a Option<ThemeAssetsWireV1>,
}

impl Serialize for DiagramThemeSpecWireV1 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match {
            ::core::primitive::bool::then_some(self.contains_non_finite_number(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(S::Error::custom(
                    "complete theme spec contains a non-finite number",
                ));
            },
            ::core::option::Option::None => {},
        }

        self.encode().serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MermaidThemeValueWireV1 {
    String(String),
    Number(f64),
    Boolean(bool),
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MermaidThemeCompatibilityWireV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub theme: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub dark_mode: Option<bool>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub variables: Option<BTreeMap<String, MermaidThemeValueWireV1>>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeTypographySpecWireV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub default: Option<ThemeTextStyleWireV1>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub families: Option<BTreeMap<String, ThemeTextStyleWireV1>>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeTextStyleWireV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub font_stack: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub font_size_px: Option<f32>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub font_weight: Option<u16>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub font_style: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub line_height: Option<ThemeLineHeightWireV1>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub letter_spacing_px: Option<f32>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub word_spacing_px: Option<f32>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub transform: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub decoration: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub text_align: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub white_space: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub wrap: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeCanvasSpecWireV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub base: Option<ThemeCanvasPaintWireV1>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub layers: Option<Vec<ThemeCanvasLayerWireV1>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub bleed: Option<ThemeInsetsWireV1>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeCanvasLayerWireV1 {
    pub paint: ThemeCanvasPaintWireV1,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub opacity: Option<f32>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub blend_mode: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub offset_x: Option<f32>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub offset_y: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ThemeEffectEntryWireV1 {
    Graph {
        id: String,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        color_space: Option<String>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        composition: Option<String>,
        primitives: Vec<ThemeEffectPrimitiveWireV1>,
    },
    Binding {
        target: String,
        effect_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ThemeEffectPrimitiveWireV1 {
    DropShadow {
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        input: Option<String>,
        offset_x: f32,
        offset_y: f32,
        blur_radius: f32,
        spread: f32,
        color: String,
    },
    GaussianBlur {
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        input: Option<String>,
        std_deviation: f32,
    },
    ColorMatrix {
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        input: Option<String>,
        values: Vec<f32>,
    },
    Turbulence {
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        input: Option<String>,
        base_frequency_x: f32,
        base_frequency_y: f32,
        octaves: u8,
        seed: i32,
    },
    Displacement {
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        input: Option<String>,
        map_input: String,
        scale: f32,
    },
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeRequirementsWireV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub capabilities: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub text_capabilities: Option<Vec<String>>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeAssetsWireV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub fonts: Option<Vec<ThemeFontAssetWireV1>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub aliases: Option<Vec<ThemeFontAliasWireV1>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub generic_families: Option<Vec<ThemeGenericFamilyWireV1>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub available_sources: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub embedding: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeFontAssetWireV1 {
    pub id: String,
    pub format: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeFontAliasWireV1 {
    pub alias: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeGenericFamilyWireV1 {
    pub generic: String,
    pub target: String,
}

impl ContainsNonFiniteNumber for DiagramThemeSpecWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            mermaid,
            typography,
            styles,
            canvas,
            effects,
            requirements: _,
            assets: _,
        } = self;

        mermaid.contains_non_finite_number()
            || typography.contains_non_finite_number()
            || styles.contains_non_finite_number()
            || canvas.contains_non_finite_number()
            || effects.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for MermaidThemeCompatibilityWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            theme: _,
            dark_mode: _,
            variables,
        } = self;

        variables.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for MermaidThemeValueWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::String(_) | Self::Boolean(_) => false,
            Self::Number(value) => value.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeTypographySpecWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self { default, families } = self;

        default.contains_non_finite_number() || families.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeTextStyleWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            font_stack: _,
            font_size_px,
            font_weight: _,
            font_style: _,
            line_height,
            letter_spacing_px,
            word_spacing_px,
            transform: _,
            decoration: _,
            text_align: _,
            white_space: _,
            wrap: _,
        } = self;

        font_size_px.contains_non_finite_number()
            || line_height.contains_non_finite_number()
            || letter_spacing_px.contains_non_finite_number()
            || word_spacing_px.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeCanvasSpecWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            base,
            layers,
            bleed,
        } = self;

        base.contains_non_finite_number()
            || layers.contains_non_finite_number()
            || bleed.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeCanvasLayerWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        let Self {
            paint,
            opacity,
            blend_mode: _,
            offset_x,
            offset_y,
        } = self;

        paint.contains_non_finite_number()
            || opacity.contains_non_finite_number()
            || offset_x.contains_non_finite_number()
            || offset_y.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeEffectEntryWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Graph { primitives, .. } => primitives.contains_non_finite_number(),
            Self::Binding {
                target: _,
                effect_id: _,
            } => false,
        }
    }
}

impl ContainsNonFiniteNumber for ThemeEffectPrimitiveWireV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::DropShadow {
                input: _,
                offset_x,
                offset_y,
                blur_radius,
                spread,
                color: _,
            } => {
                offset_x.contains_non_finite_number()
                    || offset_y.contains_non_finite_number()
                    || blur_radius.contains_non_finite_number()
                    || spread.contains_non_finite_number()
            }
            Self::GaussianBlur {
                input: _,
                std_deviation,
            } => std_deviation.contains_non_finite_number(),
            Self::ColorMatrix { input: _, values } => values.contains_non_finite_number(),
            Self::Turbulence {
                input: _,
                base_frequency_x,
                base_frequency_y,
                octaves: _,
                seed: _,
            } => {
                base_frequency_x.contains_non_finite_number()
                    || base_frequency_y.contains_non_finite_number()
            }
            Self::Displacement {
                input: _,
                map_input: _,
                scale,
            } => scale.contains_non_finite_number(),
        }
    }
}
