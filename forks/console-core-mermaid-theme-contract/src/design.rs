use std::collections::BTreeMap;

use serde::ser::{Error as _, SerializeStruct};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::canonical_json::{CanonicalJsonError, canonical_json_bytes};
use crate::finite::ContainsNonFiniteNumber;
use crate::spec::{
    MermaidThemeCompatibilityWireV1, ThemeAssetsWireV1, ThemeEffectPrimitiveWireV1,
    ThemeRequirementsWireV1,
};
use crate::wire::{
    SpecifiedWireV1, ThemeInsetsWireV1, ThemeLengthWireV1, ThemeLineHeightWireV1,
    ThemeLinearGradientRepetitionWireV1, ThemeOrdinalSelectorWireV1,
    ThemeRadialGradientRepetitionWireV1, deserialize_optional_non_null,
};



macro_rules! object_deserialize {
    ($($ty:ty),+ $(,)?) => {$ (
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct ObjectVisitor;
                impl<'de> serde::de::Visitor<'de> for ObjectVisitor {
                    type Value = $ty;
                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        formatter.write_str("a theme object")
                    }
                    fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                        <$ty>::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    }
                }
                deserializer.deserialize_map(ObjectVisitor)
            }
        }
    )+};
}

macro_rules! object_serialize {
    ($($ty:ty),+ $(,)?) => {$ (
        impl Serialize for $ty {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                <$ty>::serialize(self, serializer)
            }
        }
    )+};
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ThemeValueV1<T> {
    Ref(ThemeReferenceV1),
    Literal(T),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeReferenceV1 {
    pub r#ref: String,
}

impl<'de> Deserialize<'de> for ThemeReferenceV1 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {


        struct ReferenceVisitor;

        impl<'de> serde::de::Visitor<'de> for ReferenceVisitor {
            type Value = ThemeReferenceV1;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object containing exactly one ref string")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct ReferenceObject {
                    r#ref: String,
                }

                let value = ReferenceObject::deserialize(
                    serde::de::value::MapAccessDeserializer::new(map),
                )?;
                Ok(ThemeReferenceV1 { r#ref: value.r#ref })
            }
        }

        deserializer.deserialize_map(ReferenceVisitor)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignV1 {
    #[serde(default)]
    pub tokens: BTreeMap<String, ThemeDesignTokenV1>,
    #[serde(default)]
    pub styles: BTreeMap<String, ThemeDesignStyleV1>,
    #[serde(default)]
    pub rules: Vec<ThemeDesignRuleV1>,
    #[serde(default)]
    pub palettes: BTreeMap<String, ThemeValueV1<Vec<ThemeValueV1<String>>>>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub canvas: Option<ThemeDesignCanvasV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub typography: Option<ThemeDesignTypographyV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub mermaid: Option<MermaidThemeCompatibilityWireV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub assets: Option<ThemeAssetsWireV1>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    pub requirements: Option<ThemeRequirementsWireV1>,
}

impl ThemeDesignV1 {
    pub fn canonical_json_bytes(&self) -> Result<Vec<u8>, CanonicalJsonError> {
        match {
            ::core::primitive::bool::then_some(self.contains_non_finite_number(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(CanonicalJsonError::invalid_input(
                    "theme design contains a non-finite number",
                ));
            },
            ::core::option::Option::None => {},
        }

        canonical_json_bytes(self)
    }
}

impl Serialize for ThemeDesignV1 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match {
            ::core::primitive::bool::then_some(self.contains_non_finite_number(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(S::Error::custom(
                    "theme design contains a non-finite number",
                ));
            },
            ::core::option::Option::None => {},
        }

        let field_count = ::core::primitive::usize::wrapping_add(usize::from(!self.tokens.is_empty()), usize::from(!self.styles.is_empty())).wrapping_add(usize::from(!self.rules.is_empty())).wrapping_add(usize::from(!self.palettes.is_empty())).wrapping_add(usize::from(self.canvas.is_some())).wrapping_add(usize::from(self.typography.is_some())).wrapping_add(usize::from(self.mermaid.is_some())).wrapping_add(usize::from(self.assets.is_some())).wrapping_add(usize::from(self.requirements.is_some()));
        let mut state = serializer.serialize_struct("ThemeDesignV1", field_count)?;

        match {
            ::core::primitive::bool::then_some(!self.tokens.is_empty(), ())
        } {
            ::core::option::Option::Some(()) => {
                state.serialize_field("tokens", &self.tokens)?;
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(!self.styles.is_empty(), ())
        } {
            ::core::option::Option::Some(()) => {
                state.serialize_field("styles", &self.styles)?;
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(!self.rules.is_empty(), ())
        } {
            ::core::option::Option::Some(()) => {
                state.serialize_field("rules", &self.rules)?;
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(!self.palettes.is_empty(), ())
        } {
            ::core::option::Option::Some(()) => {
                state.serialize_field("palettes", &self.palettes)?;
            },
            ::core::option::Option::None => {},
        }

        match &self.canvas {
            Some(canvas) => {
                state.serialize_field("canvas", canvas)?;
            },
            ::core::option::Option::None => {},
        }

        match &self.typography {
            Some(typography) => {
                state.serialize_field("typography", typography)?;
            },
            ::core::option::Option::None => {},
        }

        match &self.mermaid {
            Some(mermaid) => {
                state.serialize_field("mermaid", mermaid)?;
            },
            ::core::option::Option::None => {},
        }

        match &self.assets {
            Some(assets) => {
                state.serialize_field("assets", assets)?;
            },
            ::core::option::Option::None => {},
        }

        match &self.requirements {
            Some(requirements) => {
                state.serialize_field("requirements", requirements)?;
            },
            ::core::option::Option::None => {},
        }

        state.end()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeDesignTokenV1 {
    pub label: Option<String>,
    pub description: Option<String>,
    pub group: Option<String>,
    pub value: ThemeDesignTokenValueV1,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ThemeDesignTokenValueV1 {
    Color(ThemeValueV1<String>),
    Number(ThemeValueV1<f32>),
    String(ThemeValueV1<String>),
    Length(ThemeValueV1<ThemeLengthWireV1>),
    Insets(ThemeValueV1<ThemeInsetsWireV1>),
    LineHeight(ThemeValueV1<ThemeLineHeightWireV1>),
    FontStack(ThemeValueV1<Vec<String>>),
    Palette(ThemeValueV1<Vec<ThemeValueV1<String>>>),
    Paint(ThemeValueV1<ThemeDesignPaintV1>),
    Stroke(ThemeValueV1<ThemeDesignStrokeV1>),
    TextStyle(ThemeValueV1<ThemeDesignTextStyleV1>),
    Effect(ThemeValueV1<ThemeDesignEffectV1>),
}

impl Serialize for ThemeDesignTokenV1 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match {
            ::core::primitive::bool::then_some(self.value.contains_non_finite_number(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(S::Error::custom("theme token contains a non-finite number"));
            },
            ::core::option::Option::None => {},
        }

        let field_count = ::core::primitive::usize::wrapping_add(2, usize::from(self.label.is_some())).wrapping_add(usize::from(self.description.is_some())).wrapping_add(usize::from(self.group.is_some()));
        let mut state = serializer.serialize_struct("ThemeDesignTokenV1", field_count)?;

        match &self.label {
            Some(label) => {
                state.serialize_field("label", label)?;
            },
            ::core::option::Option::None => {},
        }

        match &self.description {
            Some(description) => {
                state.serialize_field("description", description)?;
            },
            ::core::option::Option::None => {},
        }

        match &self.group {
            Some(group) => {
                state.serialize_field("group", group)?;
            },
            ::core::option::Option::None => {},
        }

        macro_rules! serialize_value {
            ($kind:literal, $value:expr) => {{
                state.serialize_field("type", $kind)?;
                state.serialize_field("value", $value)?;
            }};
        }

        match &self.value {
            ThemeDesignTokenValueV1::Color(value) => serialize_value!("color", value),
            ThemeDesignTokenValueV1::Number(value) => serialize_value!("number", value),
            ThemeDesignTokenValueV1::String(value) => serialize_value!("string", value),
            ThemeDesignTokenValueV1::Length(value) => serialize_value!("length", value),
            ThemeDesignTokenValueV1::Insets(value) => serialize_value!("insets", value),
            ThemeDesignTokenValueV1::LineHeight(value) => serialize_value!("line-height", value),
            ThemeDesignTokenValueV1::FontStack(value) => serialize_value!("font-stack", value),
            ThemeDesignTokenValueV1::Palette(value) => serialize_value!("palette", value),
            ThemeDesignTokenValueV1::Paint(value) => serialize_value!("paint", value),
            ThemeDesignTokenValueV1::Stroke(value) => serialize_value!("stroke", value),
            ThemeDesignTokenValueV1::TextStyle(value) => serialize_value!("text-style", value),
            ThemeDesignTokenValueV1::Effect(value) => serialize_value!("effect", value),
        }

        state.end()
    }
}



#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
enum ThemeDesignTokenDecodeV1 {
    Color(ThemeDesignTokenFieldsV1<String>),
    Number(ThemeDesignTokenFieldsV1<f32>),
    String(ThemeDesignTokenFieldsV1<String>),
    Length(ThemeDesignTokenFieldsV1<ThemeLengthWireV1>),
    Insets(ThemeDesignTokenFieldsV1<ThemeInsetsWireV1>),
    LineHeight(ThemeDesignTokenFieldsV1<ThemeLineHeightWireV1>),
    FontStack(ThemeDesignTokenFieldsV1<Vec<String>>),
    Palette(ThemeDesignTokenFieldsV1<Vec<ThemeValueV1<String>>>),
    Paint(ThemeDesignTokenFieldsV1<ThemeDesignPaintV1>),
    Stroke(ThemeDesignTokenFieldsV1<ThemeDesignStrokeV1>),
    TextStyle(ThemeDesignTokenFieldsV1<ThemeDesignTextStyleV1>),
    Effect(ThemeDesignTokenFieldsV1<ThemeDesignEffectV1>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeDesignTokenFieldsV1<T> {
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    label: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_non_null")]
    group: Option<String>,
    value: ThemeValueV1<T>,
}

impl<'de> Deserialize<'de> for ThemeDesignTokenV1 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        macro_rules! token {
            ($fields:expr, $variant:ident) => {{
                let fields = $fields;
                Self {
                    label: fields.label,
                    description: fields.description,
                    group: fields.group,
                    value: ThemeDesignTokenValueV1::$variant(fields.value),
                }
            }};
        }
        Ok(match { let checked_value = ThemeDesignTokenDecodeV1::deserialize(deserializer)?; checked_value } {
            ThemeDesignTokenDecodeV1::Color(fields) => token!(fields, Color),
            ThemeDesignTokenDecodeV1::Number(fields) => token!(fields, Number),
            ThemeDesignTokenDecodeV1::String(fields) => token!(fields, String),
            ThemeDesignTokenDecodeV1::Length(fields) => token!(fields, Length),
            ThemeDesignTokenDecodeV1::Insets(fields) => token!(fields, Insets),
            ThemeDesignTokenDecodeV1::LineHeight(fields) => token!(fields, LineHeight),
            ThemeDesignTokenDecodeV1::FontStack(fields) => token!(fields, FontStack),
            ThemeDesignTokenDecodeV1::Palette(fields) => token!(fields, Palette),
            ThemeDesignTokenDecodeV1::Paint(fields) => token!(fields, Paint),
            ThemeDesignTokenDecodeV1::Stroke(fields) => token!(fields, Stroke),
            ThemeDesignTokenDecodeV1::TextStyle(fields) => token!(fields, TextStyle),
            ThemeDesignTokenDecodeV1::Effect(fields) => token!(fields, Effect),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignRuleV1 {
    pub target: String,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub family: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub variant: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub ordinal: Option<ThemeOrdinalSelectorWireV1>,
    pub style: ThemeDesignStyleV1,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignStyleV1 {
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub fill: SpecifiedWireV1<ThemeValueV1<ThemeDesignPaintV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub opacity: SpecifiedWireV1<ThemeValueV1<f32>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub fill_opacity: SpecifiedWireV1<ThemeValueV1<f32>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub stroke: Option<ThemeValueV1<ThemeDesignStrokeV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub radius: SpecifiedWireV1<ThemeValueV1<ThemeLengthWireV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub padding: SpecifiedWireV1<ThemeValueV1<ThemeInsetsWireV1>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub typography: Option<ThemeValueV1<ThemeDesignTextStyleV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub effect: SpecifiedWireV1<ThemeValueV1<ThemeDesignEffectV1>>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignStrokeV1 {
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub paint: SpecifiedWireV1<ThemeValueV1<ThemeDesignPaintV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub width: SpecifiedWireV1<ThemeValueV1<ThemeLengthWireV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub dasharray: SpecifiedWireV1<Vec<ThemeValueV1<f32>>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub linecap: SpecifiedWireV1<ThemeValueV1<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub linejoin: SpecifiedWireV1<ThemeValueV1<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub opacity: SpecifiedWireV1<ThemeValueV1<f32>>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignTextStyleV1 {
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_stack: SpecifiedWireV1<ThemeValueV1<Vec<String>>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_size_px: SpecifiedWireV1<ThemeValueV1<ThemeLengthWireV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_weight: SpecifiedWireV1<ThemeValueV1<f32>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub font_style: SpecifiedWireV1<ThemeValueV1<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub line_height: SpecifiedWireV1<ThemeValueV1<ThemeLineHeightWireV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub letter_spacing_px: SpecifiedWireV1<ThemeValueV1<ThemeLengthWireV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub word_spacing_px: SpecifiedWireV1<ThemeValueV1<ThemeLengthWireV1>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub transform: SpecifiedWireV1<ThemeValueV1<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub decoration: SpecifiedWireV1<ThemeValueV1<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub text_align: SpecifiedWireV1<ThemeValueV1<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub white_space: SpecifiedWireV1<ThemeValueV1<String>>,
    #[serde(default, skip_serializing_if = "SpecifiedWireV1::is_unspecified")]
    pub wrap: SpecifiedWireV1<ThemeValueV1<String>>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignTypographyV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub default: Option<ThemeValueV1<ThemeDesignTextStyleV1>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub families: BTreeMap<String, ThemeValueV1<ThemeDesignTextStyleV1>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ThemeDesignPaintV1 {
    Color(String),
    Structured(ThemeDesignPaintObjectV1),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ThemeDesignPaintObjectV1 {
    Transparent,
    Solid {
        color: ThemeValueV1<String>,
    },
    LinearGradient {
        angle_degrees: ThemeValueV1<f32>,
        stops: Vec<ThemeDesignGradientStopV1>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        repetition: Option<ThemeLinearGradientRepetitionWireV1>,
    },
    RadialGradient {
        center_x: ThemeValueV1<ThemeLengthWireV1>,
        center_y: ThemeValueV1<ThemeLengthWireV1>,
        radius: ThemeValueV1<ThemeLengthWireV1>,
        stops: Vec<ThemeDesignGradientStopV1>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        repetition: Option<ThemeRadialGradientRepetitionWireV1>,
    },
    Pattern {
        pattern: String,
        cell_width: ThemeValueV1<ThemeLengthWireV1>,
        cell_height: ThemeValueV1<ThemeLengthWireV1>,
        foreground: ThemeValueV1<String>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        background: Option<ThemeValueV1<String>>,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        angle_degrees: Option<ThemeValueV1<f32>>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignGradientStopV1 {
    pub offset: ThemeValueV1<f32>,
    pub color: ThemeValueV1<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub opacity: Option<ThemeValueV1<f32>>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignCanvasV1 {
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub base: Option<ThemeValueV1<ThemeDesignPaintV1>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<ThemeDesignCanvasLayerV1>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub bleed: Option<ThemeValueV1<ThemeInsetsWireV1>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignCanvasLayerV1 {
    pub paint: ThemeValueV1<ThemeDesignPaintV1>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub opacity: Option<ThemeValueV1<f32>>,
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
    pub offset_x: Option<ThemeValueV1<ThemeLengthWireV1>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub offset_y: Option<ThemeValueV1<ThemeLengthWireV1>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeShadowCompositionV1 {
    Independent,
    Cascade,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ThemeDesignEffectV1 {
    ShadowStack {
        composition: ThemeShadowCompositionV1,
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        color_space: Option<String>,
        shadows: Vec<ThemeDesignShadowV1>,
    },
    Graph {
        #[serde(
            default,
            deserialize_with = "deserialize_optional_non_null",
            skip_serializing_if = "Option::is_none"
        )]
        color_space: Option<String>,
        primitives: Vec<ThemeEffectPrimitiveWireV1>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(remote = "Self")]
pub struct ThemeDesignShadowV1 {
    pub offset_x: ThemeValueV1<ThemeLengthWireV1>,
    pub offset_y: ThemeValueV1<ThemeLengthWireV1>,
    pub std_deviation: ThemeValueV1<ThemeLengthWireV1>,
    pub color: ThemeValueV1<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_non_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub opacity: Option<ThemeValueV1<f32>>,
}

impl ContainsNonFiniteNumber for String {
    fn contains_non_finite_number(&self) -> bool {
        false
    }
}

impl<T: ContainsNonFiniteNumber> ContainsNonFiniteNumber for ThemeValueV1<T> {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Ref(_) => false,
            Self::Literal(value) => value.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeDesignV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.tokens.contains_non_finite_number()
            || self.styles.contains_non_finite_number()
            || self.rules.contains_non_finite_number()
            || self.palettes.contains_non_finite_number()
            || self.canvas.contains_non_finite_number()
            || self.typography.contains_non_finite_number()
            || self.mermaid.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignTokenV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.value.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignTokenValueV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Color(_) | Self::String(_) | Self::FontStack(_) | Self::Palette(_) => false,
            Self::Number(value) => value.contains_non_finite_number(),
            Self::Length(value) => value.contains_non_finite_number(),
            Self::Insets(value) => value.contains_non_finite_number(),
            Self::LineHeight(value) => value.contains_non_finite_number(),
            Self::Paint(value) => value.contains_non_finite_number(),
            Self::Stroke(value) => value.contains_non_finite_number(),
            Self::TextStyle(value) => value.contains_non_finite_number(),
            Self::Effect(value) => value.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeDesignRuleV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.style.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignStyleV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.fill.contains_non_finite_number()
            || self.opacity.contains_non_finite_number()
            || self.fill_opacity.contains_non_finite_number()
            || self.stroke.contains_non_finite_number()
            || self.radius.contains_non_finite_number()
            || self.padding.contains_non_finite_number()
            || self.typography.contains_non_finite_number()
            || self.effect.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignStrokeV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.paint.contains_non_finite_number()
            || self.width.contains_non_finite_number()
            || self.dasharray.contains_non_finite_number()
            || self.opacity.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignTextStyleV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.font_size_px.contains_non_finite_number()
            || self.font_weight.contains_non_finite_number()
            || self.line_height.contains_non_finite_number()
            || self.letter_spacing_px.contains_non_finite_number()
            || self.word_spacing_px.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignTypographyV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.default.contains_non_finite_number() || self.families.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignPaintV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Color(_) => false,
            Self::Structured(paint) => paint.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeDesignPaintObjectV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::Transparent | Self::Solid { .. } => false,
            Self::LinearGradient {
                angle_degrees,
                stops,
                repetition,
            } => {
                angle_degrees.contains_non_finite_number()
                    || stops.contains_non_finite_number()
                    || repetition.contains_non_finite_number()
            }
            Self::RadialGradient {
                center_x,
                center_y,
                radius,
                stops,
                repetition,
            } => {
                center_x.contains_non_finite_number()
                    || center_y.contains_non_finite_number()
                    || radius.contains_non_finite_number()
                    || stops.contains_non_finite_number()
                    || repetition.contains_non_finite_number()
            }
            Self::Pattern {
                cell_width,
                cell_height,
                angle_degrees,
                ..
            } => {
                cell_width.contains_non_finite_number()
                    || cell_height.contains_non_finite_number()
                    || angle_degrees.contains_non_finite_number()
            }
        }
    }
}

impl ContainsNonFiniteNumber for ThemeDesignGradientStopV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.offset.contains_non_finite_number() || self.opacity.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignCanvasV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.base.contains_non_finite_number()
            || self.layers.contains_non_finite_number()
            || self.bleed.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignCanvasLayerV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.paint.contains_non_finite_number()
            || self.opacity.contains_non_finite_number()
            || self.offset_x.contains_non_finite_number()
            || self.offset_y.contains_non_finite_number()
    }
}

impl ContainsNonFiniteNumber for ThemeDesignEffectV1 {
    fn contains_non_finite_number(&self) -> bool {
        match self {
            Self::ShadowStack { shadows, .. } => shadows.contains_non_finite_number(),
            Self::Graph { primitives, .. } => primitives.contains_non_finite_number(),
        }
    }
}

impl ContainsNonFiniteNumber for ThemeDesignShadowV1 {
    fn contains_non_finite_number(&self) -> bool {
        self.offset_x.contains_non_finite_number()
            || self.offset_y.contains_non_finite_number()
            || self.std_deviation.contains_non_finite_number()
            || self.opacity.contains_non_finite_number()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(remote = "Self")]
pub struct ThemeDesignValueDomain {
    pub value_type: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub units: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
#[serde(remote = "Self")]
pub struct ThemeDesignReferenceUse {
    pub token: String,
    pub path: String,
    pub domain: ThemeDesignValueDomain,
}

#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
#[serde(remote = "Self")]
pub struct ThemeDesignInspection {
    pub references: Vec<ThemeDesignReferenceUse>,
}

object_deserialize!(
    ThemeDesignV1,
    ThemeDesignRuleV1,
    ThemeDesignStyleV1,
    ThemeDesignStrokeV1,
    ThemeDesignTextStyleV1,
    ThemeDesignTypographyV1,
    ThemeDesignGradientStopV1,
    ThemeDesignCanvasV1,
    ThemeDesignCanvasLayerV1,
    ThemeDesignShadowV1,
    ThemeDesignValueDomain,
    ThemeDesignReferenceUse,
    ThemeDesignInspection
);
object_serialize!(
    ThemeDesignRuleV1,
    ThemeDesignStyleV1,
    ThemeDesignStrokeV1,
    ThemeDesignTextStyleV1,
    ThemeDesignTypographyV1,
    ThemeDesignGradientStopV1,
    ThemeDesignCanvasV1,
    ThemeDesignCanvasLayerV1,
    ThemeDesignShadowV1,
    ThemeDesignValueDomain,
    ThemeDesignReferenceUse,
    ThemeDesignInspection
);
