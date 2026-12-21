use std::collections::BTreeMap;
use std::fmt;

use serde::de::{Error as _, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::ThemeRuleFacetV1;
use crate::canonical_json::{CanonicalJsonError, canonical_json_bytes};

pub const THEME_SUPPORT_SCHEMA_VERSION_V1: u32 = 1;

pub const MAX_THEME_SUPPORT_REASON_IDS_V1: usize = 8;

const MAX_UNKNOWN_SUBJECT_FIELDS_V1: usize = 16;
const MAX_UNKNOWN_SUBJECT_KIND_BYTES_V1: usize = 64;
const MAX_UNKNOWN_SUBJECT_FIELD_KEY_BYTES_V1: usize = 64;
const MAX_UNKNOWN_SUBJECT_CONTAINER_ITEMS_V1: usize = 32;
const MAX_UNKNOWN_SUBJECT_VALUE_DEPTH_V1: usize = 4;
const MAX_UNKNOWN_SUBJECT_ENCODED_BYTES_V1: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeSupportQueryV1 {
    schema_version: u32,
    family: String,
    output: String,
    subject: ThemeSupportSubjectV1,
}

impl ThemeSupportQueryV1 {
    #[must_use]
    pub fn for_target<F: Into<ThemeSupportFacetV1>>(
        family: impl Into<String>,
        output: ThemeSupportOutputV1,
        target: impl Into<String>,
        facet: F,
    ) -> Self {
        match <_ as ::core::convert::Into<crate::support::ThemeSupportFacetV1>>::into(facet) {
            ThemeSupportFacetV1::Rule(facet_2) => Self::rule(family, output, target, facet_2),
            ThemeSupportFacetV1::OrdinalPalette => Self::ordinal_palette(family, output, target),
        }
    }

    #[must_use]
    pub fn rule(
        family: impl Into<String>,
        output: ThemeSupportOutputV1,
        target: impl Into<String>,
        facet: ThemeRuleFacetV1,
    ) -> Self {
        Self {
            schema_version: THEME_SUPPORT_SCHEMA_VERSION_V1,
            family: <_ as ::core::convert::Into<::std::string::String>>::into(family),
            output: output.id().to_owned(),
            subject: ThemeSupportSubjectV1::Rule {
                target: <_ as ::core::convert::Into<::std::string::String>>::into(target),
                facet: facet.id().to_owned(),
            },
        }
    }

    #[must_use]
    pub fn ordinal_palette(
        family: impl Into<String>,
        output: ThemeSupportOutputV1,
        target: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: THEME_SUPPORT_SCHEMA_VERSION_V1,
            family: <_ as ::core::convert::Into<::std::string::String>>::into(family),
            output: output.id().to_owned(),
            subject: ThemeSupportSubjectV1::OrdinalPalette {
                target: <_ as ::core::convert::Into<::std::string::String>>::into(target),
            },
        }
    }

    #[must_use]
    pub fn base_typography(
        family: impl Into<String>,
        output: ThemeSupportOutputV1,
        property: ThemeSupportBaseTypographyPropertyV1,
    ) -> Self {
        Self {
            schema_version: THEME_SUPPORT_SCHEMA_VERSION_V1,
            family: <_ as ::core::convert::Into<::std::string::String>>::into(family),
            output: output.id().to_owned(),
            subject: ThemeSupportSubjectV1::BaseTypography {
                property: property.id().to_owned(),
            },
        }
    }

    #[must_use]
    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }

    #[must_use]
    pub fn family_id(&self) -> &str {
        &self.family
    }

    #[must_use]
    pub fn output_id(&self) -> &str {
        &self.output
    }

    #[must_use]
    pub const fn subject(&self) -> &ThemeSupportSubjectV1 {
        &self.subject
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThemeSupportSubjectV1 {
    Rule {
        target: String,
        facet: String,
    },
    OrdinalPalette {
        target: String,
    },
    BaseTypography {
        property: String,
    },
    Unknown(ThemeSupportUnknownSubjectV1),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThemeSupportUnknownSubjectV1 {
    kind: String,
    fields: BTreeMap<String, String>,
}

impl ThemeSupportUnknownSubjectV1 {
    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }

    #[must_use]
    pub fn field_json(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    #[must_use]
    pub fn field_count(&self) -> usize {
        self.fields.len()
    }
}

impl Serialize for ThemeSupportSubjectV1 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let field_count = match self {
            Self::Rule { .. } => 3,
            Self::OrdinalPalette { .. } | Self::BaseTypography { .. } => 2,
            Self::Unknown(unknown) => unknown.fields.len().wrapping_add(1),
        };
        let mut map = serializer.serialize_map(Some(field_count))?;

        match self {
            Self::Rule { target, facet } => {
                map.serialize_entry("kind", "rule")?;
                map.serialize_entry("target", target)?;
                map.serialize_entry("facet", facet)?;
            }
            Self::OrdinalPalette { target } => {
                map.serialize_entry("kind", "ordinal-palette")?;
                map.serialize_entry("target", target)?;
            }
            Self::BaseTypography { property } => {
                map.serialize_entry("kind", "base-typography")?;
                map.serialize_entry("property", property)?;
            }
            Self::Unknown(unknown) => {
                map.serialize_entry("kind", &unknown.kind)?;

                for (key, encoded) in &unknown.fields {
                    let value = serde_json::from_str::<Value>(encoded).map_err(|error| {
                        serde::ser::Error::custom(format!(
                            "invalid preserved theme support subject field `{key}`: {error}"
                        ))
                    })?;
                    map.serialize_entry(key, &value)?;
                }
            }
        }

        map.end()
    }
}

impl<'de> Deserialize<'de> for ThemeSupportSubjectV1 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let mut fields = deserializer.deserialize_map(UniqueSubjectFieldsVisitor)?;
        let kind = fields
            .remove("kind")
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or_else(|| D::Error::custom("theme support subject requires string `kind`"))?;

        match kind.as_str() {
            "rule" => {
                let target = take_required_string::<D>(&mut fields, "target", &kind)?;
                let facet = take_required_string::<D>(&mut fields, "facet", &kind)?;
                reject_known_subject_extra::<D>(&kind, &fields)?;
                Ok(Self::Rule { target, facet })
            }
            "ordinal-palette" => {
                let target = take_required_string::<D>(&mut fields, "target", &kind)?;
                reject_known_subject_extra::<D>(&kind, &fields)?;
                Ok(Self::OrdinalPalette { target })
            }
            "base-typography" => {
                let property = take_required_string::<D>(&mut fields, "property", &kind)?;
                reject_known_subject_extra::<D>(&kind, &fields)?;
                Ok(Self::BaseTypography { property })
            }
            _ => {
                let fields_2 = preserve_unknown_subject_fields::<D>(&kind, fields)?;
                Ok(Self::Unknown(ThemeSupportUnknownSubjectV1 { kind, fields: fields_2 }))
            }
        }
    }
}

struct UniqueSubjectFieldsVisitor;

impl<'de> Visitor<'de> for UniqueSubjectFieldsVisitor {
    type Value = BTreeMap<String, Value>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a theme support subject object with unique field names")
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut fields = BTreeMap::new();

        while let Some(key) = { let checked_value = map.next_key::<String>()?; checked_value } {
            match {
                ::core::primitive::bool::then_some(fields.contains_key(&key), ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(A::Error::custom(format!(
                        "theme support subject contains duplicate field `{key}`"
                    )));
                },
                ::core::option::Option::None => {},
            }

            fields.insert(key, { let checked_value_2 = map.next_value::<Value>()?; checked_value_2 });
        }

        Ok(fields)
    }
}

fn take_required_string<'de, D>(
    fields: &mut BTreeMap<String, Value>,
    key: &str,
    kind: &str,
) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let remove = fields
        .remove(key)
        .ok_or_else(|| {
            D::Error::custom(format!("theme support subject `{kind}` requires `{key}`"))
        })?;

    remove
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            D::Error::custom(format!(
                "theme support subject `{kind}` field `{key}` must be a string"
            ))
        })
}

fn reject_known_subject_extra<'de, D>(
    kind: &str,
    fields: &BTreeMap<String, Value>,
) -> Result<(), D::Error>
where
    D: Deserializer<'de>,
{
    match {
        ::core::primitive::bool::then_some(fields.is_empty(), ())
    } {
        ::core::option::Option::Some(()) => {
            Ok(())
        },
        ::core::option::Option::None => {
            Err(D::Error::custom(format!(
                "unexpected fields for theme support subject `{kind}`"
            )))
        },
    }
}

fn preserve_unknown_subject_fields<'de, D>(
    kind: &str,
    fields: BTreeMap<String, Value>,
) -> Result<BTreeMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    match {
        ::core::primitive::bool::then_some(kind.is_empty() || kind.len() > MAX_UNKNOWN_SUBJECT_KIND_BYTES_V1, ())
    } {
        ::core::option::Option::Some(()) => {
            return Err(D::Error::custom(
                "theme support subject has an invalid opaque kind",
            ));
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(fields.len() > MAX_UNKNOWN_SUBJECT_FIELDS_V1, ())
    } {
        ::core::option::Option::Some(()) => {
            return Err(D::Error::custom(format!(
                "theme support subject `{kind}` exceeds the opaque field limit"
            )));
        },
        ::core::option::Option::None => {},
    }

    let mut encoded_bytes = kind.len();
    let mut preserved = BTreeMap::new();

    for (key, value) in fields {
        match {
            ::core::primitive::bool::then_some(key.len() > MAX_UNKNOWN_SUBJECT_FIELD_KEY_BYTES_V1, ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(D::Error::custom(format!(
                    "theme support subject `{kind}` has an oversized opaque field key"
                )));
            },
            ::core::option::Option::None => {},
        }

        validate_unknown_subject_value::<D>(kind, &value, 0)?;
        let encoded = lossless_opaque_json_bytes(&value).map_err(|error| {
            D::Error::custom(format!(
                "theme support subject `{kind}` has a non-canonical opaque field: {error}"
            ))
        })?;
        encoded_bytes = encoded_bytes
            .checked_add(key.len())
            .and_then(|bytes| bytes.checked_add(encoded.len()))
            .ok_or_else(|| D::Error::custom("theme support subject opaque payload overflow"))?;

        match {
            ::core::primitive::bool::then_some(encoded_bytes > MAX_UNKNOWN_SUBJECT_ENCODED_BYTES_V1, ())
        } {
            ::core::option::Option::Some(()) => {
                return Err(D::Error::custom(format!(
                    "theme support subject `{kind}` exceeds the opaque byte limit"
                )));
            },
            ::core::option::Option::None => {},
        }

        let encoded_2 = String::from_utf8(encoded)
            .map_err(|_| D::Error::custom("canonical theme support JSON was not UTF-8"))?;
        preserved.insert(key, encoded_2);
    }

    Ok(preserved)
}




fn lossless_opaque_json_bytes(value: &Value) -> Result<Vec<u8>, CanonicalJsonError> {
    fn append(value: &Value, output: &mut Vec<u8>) -> Result<(), CanonicalJsonError> {
        match value {
            Value::Array(values) => {
                output.push(b'[');

                for (index, value) in values.iter().enumerate() {
                    match index {
                        0 => {},
                        _ => {
                            output.push(b',');
                        },
                    }

                    append(value, output)?;
                }

                output.push(b']');
            }
            Value::Object(values) => {
                let mut fields = values.iter().collect::<Vec<_>>();
                fields.sort_unstable_by(|(left, _), (right, _)| {
                    left.encode_utf16().cmp(right.encode_utf16())
                });
                output.push(b'{');

                for (index, (key, value)) in fields.into_iter().enumerate() {
                    match index {
                        0 => {},
                        _ => {
                            output.push(b',');
                        },
                    }

                    output.extend({ let checked_value = canonical_json_bytes(key)?; checked_value });
                    output.push(b':');
                    append(value, output)?;
                }

                output.push(b'}');
            }
            Value::Number(number) if number.is_i64() || number.is_u64() => {
                let canonical = canonical_json_bytes(number)?;
                let decoded: serde_json::Number = serde_json::from_slice(&canonical)
                    .map_err(|error| CanonicalJsonError::invalid_input(error.to_string()))?;
                let exact = match number.as_i64() {
                    Some(signed) => {
                        decoded.as_i64() == Some(signed)
                    },
                    ::core::option::Option::None => {
                        decoded.as_u64() == number.as_u64()
                    },
                };

                match ::core::primitive::bool::then_some(exact, ()) {
                    ::core::option::Option::Some(()) => {
                        output.extend(canonical);
                    },
                    ::core::option::Option::None => {
                        output.extend(number.to_string().as_bytes());
                    },
                }
            }
            _ => output.extend({ let checked_value_2 = canonical_json_bytes(value)?; checked_value_2 }),
        }

        Ok(())
    }

    let mut output = Vec::new();
    append(value, &mut output)?;
    Ok(output)
}

fn validate_unknown_subject_value<'de, D>(
    kind: &str,
    value: &Value,
    depth: usize,
) -> Result<(), D::Error>
where
    D: Deserializer<'de>,
{
    match {
        ::core::primitive::bool::then_some(depth > MAX_UNKNOWN_SUBJECT_VALUE_DEPTH_V1, ())
    } {
        ::core::option::Option::Some(()) => {
            return Err(D::Error::custom(format!(
                "theme support subject `{kind}` exceeds the opaque nesting limit"
            )));
        },
        ::core::option::Option::None => {},
    }

    match value {
        Value::Array(values) => {
            match {
                ::core::primitive::bool::then_some(values.len() > MAX_UNKNOWN_SUBJECT_CONTAINER_ITEMS_V1, ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(D::Error::custom(format!(
                        "theme support subject `{kind}` exceeds the opaque array item limit"
                    )));
                },
                ::core::option::Option::None => {},
            }

            for value_2 in values {
                validate_unknown_subject_value::<D>(kind, value_2, (::core::num::Wrapping(depth) + ::core::num::Wrapping(1)).0)?;
            }
        }
        Value::Object(values) => {
            match {
                ::core::primitive::bool::then_some(values.len() > MAX_UNKNOWN_SUBJECT_CONTAINER_ITEMS_V1, ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(D::Error::custom(format!(
                        "theme support subject `{kind}` exceeds the opaque object field limit"
                    )));
                },
                ::core::option::Option::None => {},
            }

            for (key, value_3) in values {
                match {
                    ::core::primitive::bool::then_some(key.len() > MAX_UNKNOWN_SUBJECT_FIELD_KEY_BYTES_V1, ())
                } {
                    ::core::option::Option::Some(()) => {
                        return Err(D::Error::custom(format!(
                            "theme support subject `{kind}` has an oversized nested field key"
                        )));
                    },
                    ::core::option::Option::None => {},
                }

                validate_unknown_subject_value::<D>(kind, value_3, (::core::num::Wrapping(depth) + ::core::num::Wrapping(1)).0)?;
            }
        }
        _ => {}
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ThemeSupportBaseTypographyPropertyV1 {
    FontStack,
    FontSize,
    FontWeight,
    FontStyle,
    LineHeight,
    LetterSpacing,
    WordSpacing,
    Transform,
    Decoration,
    TextAlign,
    WhiteSpace,
    Wrap,
}

impl ThemeSupportBaseTypographyPropertyV1 {
    pub const ALL: &'static [Self] = &[
        Self::FontStack,
        Self::FontSize,
        Self::FontWeight,
        Self::FontStyle,
        Self::LineHeight,
        Self::LetterSpacing,
        Self::WordSpacing,
        Self::Transform,
        Self::Decoration,
        Self::TextAlign,
        Self::WhiteSpace,
        Self::Wrap,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::FontStack => "font-stack",
            Self::FontSize => "font-size",
            Self::FontWeight => "font-weight",
            Self::FontStyle => "font-style",
            Self::LineHeight => "line-height",
            Self::LetterSpacing => "letter-spacing",
            Self::WordSpacing => "word-spacing",
            Self::Transform => "transform",
            Self::Decoration => "decoration",
            Self::TextAlign => "text-align",
            Self::WhiteSpace => "white-space",
            Self::Wrap => "wrap",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|property| property.id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ThemeSupportStateV1 {
    Unconditional,
    Conditional,
    NotApplicable,
    Unsupported,
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThemeCapabilityDescriptorV1 {
    schema_version: u32,
    claim_revision: u32,
    query: ThemeSupportQueryV1,
    state: ThemeSupportStateV1,
    reason_ids: Vec<String>,
}

impl ThemeCapabilityDescriptorV1 {
    #[doc(hidden)]
    #[must_use]
    pub fn from_renderer_claim<const N: usize>(
        claim_revision: u32,
        query: ThemeSupportQueryV1,
        state: ThemeSupportStateV1,
        reason_ids: [&'static str; N],
    ) -> Self {
        assert!(
            N <= MAX_THEME_SUPPORT_REASON_IDS_V1,
            "renderer theme-support reasons must remain bounded"
        );
        Self {
            schema_version: THEME_SUPPORT_SCHEMA_VERSION_V1,
            claim_revision,
            query,
            state,
            reason_ids: reason_ids.into_iter().map(str::to_owned).collect(),
        }
    }

    #[must_use]
    pub const fn schema_version(&self) -> u32 {
        self.schema_version
    }

    #[must_use]
    pub const fn claim_revision(&self) -> u32 {
        self.claim_revision
    }

    #[must_use]
    pub const fn query(&self) -> &ThemeSupportQueryV1 {
        &self.query
    }

    #[must_use]
    pub const fn state(&self) -> ThemeSupportStateV1 {
        self.state
    }

    #[must_use]
    pub fn reason_ids(&self) -> &[String] {
        &self.reason_ids
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum ThemeSupportOutputV1 {
    StandaloneSvg,
    BrowserSvg,
    Png,
    Jpeg,
    Pdf,
    Ascii,
}

impl ThemeSupportOutputV1 {
    pub const ALL: &'static [Self] = &[
        Self::StandaloneSvg,
        Self::BrowserSvg,
        Self::Png,
        Self::Jpeg,
        Self::Pdf,
        Self::Ascii,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::StandaloneSvg => "standalone-svg",
            Self::BrowserSvg => "browser-svg",
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Pdf => "pdf",
            Self::Ascii => "ascii",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|output| output.id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ThemeSupportFacetV1 {
    Rule(ThemeRuleFacetV1),
    OrdinalPalette,
}

impl ThemeSupportFacetV1 {
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Rule(facet) => facet.id(),
            Self::OrdinalPalette => "ordinal-palette",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match {
            ::core::primitive::bool::then_some(id == "ordinal-palette", ())
        } {
            ::core::option::Option::Some(()) => {
                Some(Self::OrdinalPalette)
            },
            ::core::option::Option::None => {
                ThemeRuleFacetV1::from_id(id).map(Self::from)
            },
        }
    }
}

impl From<ThemeRuleFacetV1> for ThemeSupportFacetV1 {
    fn from(facet: ThemeRuleFacetV1) -> Self {
        Self::Rule(facet)
    }
}
