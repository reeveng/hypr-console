//! Typed, bounded authoring resolution. Rendering continues to consume concrete specifications.

use console_core_arithmetic::WithinLimitsAdd;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use merman_theme_contract::*;

use super::{ThemeColorValue, ThemeResourcePolicy};

type Result<T> = std::result::Result<T, ThemeMaterializationErrorV1>;
const MAX_TOKENS: usize = 256;
const MAX_REFERENCE_DEPTH: usize = 32;
const MAX_REFERENCE_USES: usize = 4096;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ThemeDesignCompileError {
    #[error("theme design materialization failed: {0}")]
    Materialization(#[from] ThemeMaterializationErrorV1),

    #[error("theme design compilation failed: {0}")]
    Compilation(#[from] super::ThemeCompileError),
}

pub fn materialize_theme_design(design: &ThemeDesignV1) -> Result<DiagramThemeSpecWireV1> {
    materialize_theme_design_with_resource_policy(design, &ThemeResourcePolicy::interactive())
}

pub fn materialize_theme_design_with_resource_policy(
    design: &ThemeDesignV1,
    resources: &ThemeResourcePolicy,
) -> Result<DiagramThemeSpecWireV1> {
    materialize(design, resources, false).map(|(spec, _)| spec)
}

pub fn check_design_json_input(resources: &ThemeResourcePolicy, bytes: &[u8]) -> Result<()> {
    resources
        .check_theme_encoded_bytes(bytes.len())
        .map_err(|error| {
            encoding_error(
                super::definition_admission::ThemeInputEncodingError::ResourceLimit(error),
            )
        })?;
    super::definition_admission::preflight_json(bytes)
}

pub fn materialize_theme_design_json_with_resource_policy(
    bytes: &[u8],
    resources: &ThemeResourcePolicy,
) -> Result<DiagramThemeSpecWireV1> {
    check_design_json_input(resources, bytes)?;
    let design = serde_json::from_slice(bytes).map_err(invalid_design_json)?;
    materialize_theme_design_with_resource_policy(&design, resources)
}

pub fn materialize_theme_design_json_with_bindings(
    bytes: &[u8],
    resources: &ThemeResourcePolicy,
) -> Result<MaterializedThemeWireV1> {
    check_design_json_input(resources, bytes)?;
    let design = serde_json::from_slice(bytes).map_err(invalid_design_json)?;
    let (spec, references) = materialize(&design, resources, true)?;
    MaterializedThemeWireV1::try_new(spec)
        .map(|value| value.with_references(references))
        .map_err(|error| failure("", "finite-theme-design", error.to_string()))
}

#[must_use]
fn invalid_design_json(_: serde_json::Error) -> ThemeMaterializationErrorV1 {
    ThemeMaterializationErrorV1::from_diagnostic(
        ThemeMaterializationDiagnosticV1::invalid_definition_json(
            "contract-shape",
            "theme design does not match the closed authoring contract",
        ),
    )
}

#[must_use]
fn encoding_error(
    error: super::definition_admission::ThemeInputEncodingError,
) -> ThemeMaterializationErrorV1 {
    match error {
        super::definition_admission::ThemeInputEncodingError::ResourceLimit(error_2) => {
            super::definition_admission::encoded_bytes_contract_error(error_2)
        }
        super::definition_admission::ThemeInputEncodingError::InvalidEncoding => failure(
            "",
            "finite-theme-design",
            "theme design cannot be serialized as finite JSON",
        ),
    }
}

pub fn inspect_theme_design(design: &ThemeDesignV1) -> Result<ThemeDesignInspection> {
    materialize(design, &ThemeResourcePolicy::interactive(), true)
        .map(|(_, references)| ThemeDesignInspection { references })
}

#[must_use]
fn failure(path: &str, domain: &str, message: impl Into<String>) -> ThemeMaterializationErrorV1 {
    #[must_use]
    fn bounded(value: &str, max: usize) -> &str {
        let mut end = value.len().min(max);

        while !value.is_char_boundary(end) {
            end = ::core::primitive::usize::wrapping_sub(end, 1);
        }

        &value[..end]
    }

    let message_2 = format!("{} at {path}", <_ as ::core::convert::Into<::std::string::String>>::into(message));

    let mut pointer = path;

    while pointer.len() > ThemeMaterializationDiagnosticV1::MAX_PATH_BYTES {
        pointer = pointer.rsplit_once('/').map_or("", |(parent, _)| parent);
    }

    ThemeMaterializationErrorV1::from_diagnostic(
        ThemeMaterializationDiagnosticV1::invalid_token_value(
            pointer,
            domain,
            bounded(&message_2, 512),
        ),
    )
}

#[must_use]
fn child(path: &str, key: impl std::fmt::Display) -> String {
    format!(
        "{path}/{}",
        key.to_string().replace('~', "~0").replace('/', "~1")
    )
}

#[must_use]
fn domain(value_type: &'static str) -> ThemeDesignValueDomain {
    ThemeDesignValueDomain {
        value_type: value_type.to_owned(),
        ..Default::default()
    }
}

fn materialize(
    design: &ThemeDesignV1,
    resources: &ThemeResourcePolicy,
    inspect: bool,
) -> Result<(DiagramThemeSpecWireV1, Vec<ThemeDesignReferenceUse>)> {
    super::definition_admission::check_typed_input_encoded_bytes(resources, design)
        .map_err(encoding_error)?;

    if design.tokens.len() > MAX_TOKENS {
        return Err(failure(
            "/tokens",
            "bounded-design-tokens",
            "too many reusable theme values",
        ));
    }

    for (path, id) in design
        .tokens
        .keys()
        .map(|id| ("/tokens", id))
        .chain(design.styles.keys().map(|id| ("/styles", id)))
        .chain(design.palettes.keys().map(|id| ("/palettes", id)))
    {
        if id.is_empty() || id.len() > 128 {
            return Err(failure(
                path,
                "bounded-theme-identifier",
                "theme identifiers must contain 1 to 128 bytes",
            ));
        }
    }

    if design.styles.len().wrapping_add(design.rules.len()).wrapping_add(design.palettes.len())
        > super::semantic::MAX_THEME_RULES
    {
        return Err(failure(
            "/rules",
            "bounded-design-rules",
            "too many authored theme rules",
        ));
    }

    let mut resolver = Resolver {
        design,
        resources,
        cache_bytes: 0,
        cache: BTreeMap::new(),
        visiting: BTreeSet::new(),
        effects: Vec::new(),
        references: Vec::new(),
        reference_uses: 0,
        inspect,
    };

    for id in design.tokens.keys() {
        resolver.token(id, &child("/tokens", id))?;
    }

    let mut styles = Vec::new();
    let mut output_bytes = 0;

    for (target, style) in &design.styles {
        let entry = ThemeRuleSetWireV1::Rule {
            target: target.clone(),
            family: None,
            variant: None,
            ordinal: None,
            style: resolver.style(style, &child("/styles", target))?,
        };
        charge_encoded(resources, &mut output_bytes, &entry)?;
        styles.push(entry);
    }

    for (index, rule) in design.rules.iter().enumerate() {
        let entry = ThemeRuleSetWireV1::Rule {
            target: rule.target.clone(),
            family: rule.family.clone(),
            variant: rule.variant.clone(),
            ordinal: rule.ordinal.clone(),
            style: resolver.style(&rule.style, &format!("/rules/{index}/style"))?,
        };
        charge_encoded(resources, &mut output_bytes, &entry)?;
        styles.push(entry);
    }

    for (target, palette) in &design.palettes {
        let colors = resolver.palette(palette, &child("/palettes", target))?;
        let entry = ThemeRuleSetWireV1::OrdinalPalette {
            target: target.clone(),
            colors,
        };
        charge_encoded(resources, &mut output_bytes, &entry)?;
        styles.push(entry);
    }

    let canvas = design
        .canvas
        .as_ref()
        .map(|canvas| resolver.canvas(canvas, "/canvas"))
        .transpose()?;
    let typography = design
        .typography
        .as_ref()
        .map(|typography| resolver.typography(typography))
        .transpose()?;
    let used_effects = styles
        .iter()
        .flat_map(|entry| match entry {
            ThemeRuleSetWireV1::Rule {
                style:
                    ThemeStylePatchWireV1 {
                        effect: SpecifiedWireV1::Value(id),
                        ..
                    },
                ..
            } => Some(id.as_str()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    resolver.effects.retain(|entry| matches!(entry, ThemeEffectEntryWireV1::Graph { id, .. } if used_effects.contains(id.as_str())));

    if resolver.effects.len() > super::resources::MAX_EFFECT_GRAPHS_HARD_CAP {
        return Err(failure(
            "/tokens",
            "bounded-effects",
            "too many consumed theme effects",
        ));
    }

    let spec = DiagramThemeSpecWireV1 {
        mermaid: design.mermaid.clone(),
        typography,
        styles: (!styles.is_empty()).then_some(styles),
        canvas,
        effects: (!resolver.effects.is_empty()).then_some(resolver.effects),
        assets: design.assets.clone(),
        requirements: design.requirements.clone(),
    };
    super::definition_admission::check_typed_input_encoded_bytes(resources, &spec)
        .map_err(encoding_error)?;

    if inspect {
        propagate_alias_domains(design, &mut resolver.references);
    }

    Ok((spec, resolver.references))
}



fn charge_encoded(
    resources: &ThemeResourcePolicy,
    total: &mut usize,
    value: &impl serde::Serialize,
) -> Result<()> {
    let bytes = super::definition_admission::measure_typed_input_encoded_bytes(resources, value)
        .map_err(encoding_error)?;
    let next = total.within_limits_add(bytes);
    resources
        .check_theme_encoded_bytes(next)
        .map_err(super::definition_admission::encoded_bytes_contract_error)?;
    *total = next;
    Ok(())
}

#[must_use]
fn token_alias(value: &ThemeDesignTokenValueV1) -> Option<(&'static str, &ThemeReferenceV1)> {
    use ThemeDesignTokenValueV1 as T;

    match value {
        T::Color(ThemeValueV1::Ref(value_2)) => Some(("color", value_2)),
        T::Number(ThemeValueV1::Ref(value_3)) => Some(("number", value_3)),
        T::String(ThemeValueV1::Ref(value_4)) => Some(("string", value_4)),
        T::Length(ThemeValueV1::Ref(value_5)) => Some(("length", value_5)),
        T::FontStack(ThemeValueV1::Ref(value_6)) => Some(("font-stack", value_6)),
        T::Palette(ThemeValueV1::Ref(value_7)) => Some(("palette", value_7)),
        T::Paint(ThemeValueV1::Ref(value_8)) => Some(("paint", value_8)),
        T::Stroke(ThemeValueV1::Ref(value_9)) => Some(("stroke", value_9)),
        T::TextStyle(ThemeValueV1::Ref(value_10)) => Some(("text-style", value_10)),
        T::Effect(ThemeValueV1::Ref(value_11)) => Some(("effect", value_11)),
        T::LineHeight(ThemeValueV1::Ref(value_12)) => Some(("line-height", value_12)),
        T::Insets(ThemeValueV1::Ref(value_13)) => Some(("insets", value_13)),
        _ => None,
    }
}

fn propagate_alias_domains(design: &ThemeDesignV1, references: &mut [ThemeDesignReferenceUse]) {
    let indices = references
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.path.clone(), index))
        .collect::<BTreeMap<_, _>>();
    let consumers = references.to_vec();

    for consumer in consumers {
        let mut id = consumer.token.as_str();


        'inner_for_2: for _ in 0..design.tokens.len() {
            let token = {
                let optional_token = design.tokens.get(id);

                match optional_token {
                    Some(matched_token) => matched_token,
                    ::core::option::Option::None => break 'inner_for_2,
                }
            };

            let reference = {
                let optional_reference = token_alias(&token.value);

                match optional_reference {
                    Some((_, matched_reference)) => matched_reference,
                    ::core::option::Option::None => break 'inner_for_2,
                }
            };

            match indices.get(&format!("{}/value", child("/tokens", id))) {
                Some(index) => {
                    let domain = &mut references[*index].domain;
                    let source = &consumer.domain;

                    match source.min {
                        Some(min) => {
                            domain.min = Some(domain.min.map_or(min, |value| value.max(min)));
                        },
                        ::core::option::Option::None => {},
                    }

                    match source.max {
                        Some(max) => {
                            domain.max = Some(domain.max.map_or(max, |value| value.min(max)));
                        },
                        ::core::option::Option::None => {},
                    }

                    for (target, incoming) in [
                        (&mut domain.choices, &source.choices),
                        (&mut domain.units, &source.units),
                    ] {
                        if !incoming.is_empty() {
                            if target.is_empty() {
                                target.clone_from(incoming);
                            } else {
                                target.retain(|value| incoming.contains(value));
                            }
                        }
                    }
                },
                ::core::option::Option::None => {},
            }

            id = &reference.r#ref;
        }
    }
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum Value {
    Color(String),
    Number(f32),
    String(String),
    Length(ThemeLengthWireV1),
    FontStack(Vec<String>),
    Palette(Vec<String>),
    Paint(ThemeCanvasPaintWireV1),
    Stroke(ThemeStrokePatchWireV1),
    TextStyle(ThemeTextStylePatchWireV1),
    Effect(String),
    LineHeight(ThemeLineHeightWireV1),
    Insets(ThemeInsetsWireV1),
}

impl Value {
    #[must_use]
    fn kind(&self) -> &'static str {
        match self {
            Self::Color(_) => "color",
            Self::Number(_) => "number",
            Self::String(_) => "string",
            Self::Length(_) => "length",
            Self::FontStack(_) => "font-stack",
            Self::Palette(_) => "palette",
            Self::Paint(_) => "paint",
            Self::Stroke(_) => "stroke",
            Self::TextStyle(_) => "text-style",
            Self::Effect(_) => "effect",
            Self::LineHeight(_) => "line-height",
            Self::Insets(_) => "insets",
        }
    }
}

struct Resolver<'a> {
    design: &'a ThemeDesignV1,
    resources: &'a ThemeResourcePolicy,
    cache_bytes: usize,
    cache: BTreeMap<String, Arc<Value>>,
    visiting: BTreeSet<String>,
    effects: Vec<ThemeEffectEntryWireV1>,
    references: Vec<ThemeDesignReferenceUse>,
    reference_uses: usize,
    inspect: bool,
}

macro_rules! scalar_resolver {
    ($name:ident, $input:ty, $output:ty, $variant:ident, $kind:literal, $lower:ident) => {
        fn $name(&mut self, value: &ThemeValueV1<$input>, path: &str) -> Result<$output> {
            match value {
                ThemeValueV1::Literal(value) => self.$lower(value, path),
                ThemeValueV1::Ref(reference) => {
                    self.reference(reference, path, domain($kind))?;
                    match self.token(&reference.r#ref, path)?.as_ref() {
                        Value::$variant(value) => Ok(value.clone()),
                        _ => Err(failure(
                            path,
                            $kind,
                            "reference has an incompatible declared type",
                        )),
                    }
                }
            }
        }
    };
}

impl Resolver<'_> {
    fn reference(
        &mut self,
        reference: &ThemeReferenceV1,
        path: &str,
        domain: ThemeDesignValueDomain,
    ) -> Result<()> {
        if reference.r#ref.is_empty() || reference.r#ref.len() > 128 {
            return Err(failure(
                path,
                "bounded-theme-identifier",
                "reference identifiers must contain 1 to 128 bytes",
            ));
        }

        match (1, &mut self.reference_uses) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        if self.reference_uses > MAX_REFERENCE_USES {
            return Err(failure(
                path,
                "bounded-design-references",
                "too many theme reference uses",
            ));
        }

        if self.inspect {
            self.references.push(ThemeDesignReferenceUse {
                token: reference.r#ref.clone(),
                path: path.to_owned(),
                domain,
            });
        }

        Ok(())
    }

    fn token(&mut self, id: &str, path: &str) -> Result<Arc<Value>> {
        match self.cache.get(id) {
            Some(value) => {
                return Ok(value.clone());
            },
            ::core::option::Option::None => {},
        }

        if self.visiting.len() >= MAX_REFERENCE_DEPTH {
            return Err(failure(
                path,
                "bounded-reference-depth",
                "theme reference chain is too deep",
            ));
        }

        if !self.visiting.insert(id.to_owned()) {
            return Err(failure(
                path,
                "acyclic-theme-reference",
                "theme reference cycle",
            ));
        }

        let document = self.design;
        let token = document.tokens.get(id).ok_or_else(|| {
            failure(
                path,
                "existing-theme-reference",
                format!("missing theme value `{id}`"),
            )
        })?;
        let location = format!("{}/value", child("/tokens", id));
        use ThemeDesignTokenValueV1 as T;

        match token_alias(&token.value) {
            Some((kind, reference)) => {
                self.reference(reference, &location, domain(kind))?;
                let value = self.token(&reference.r#ref, &location)?;

                if value.kind() != kind {
                    return Err(failure(
                        &location,
                        kind,
                        "reference has an incompatible declared type",
                    ));
                }

                self.visiting.remove(id);
                self.cache.insert(id.to_owned(), value.clone());
                return Ok(value);
            },
            ::core::option::Option::None => {},
        }

        let value = match &token.value {
            T::Color(value) => {
                let color = self.color(value, &location)?;

                Value::Color(color)
            }
            T::Number(value) => {
                let number = self.number(value, &location)?;

                Value::Number(number)
            }
            T::String(value) => {
                let string = self.string(value, &location)?;

                Value::String(string)
            }
            T::Length(value) => {
                let length = self.length(value, &location)?;

                Value::Length(length)
            }
            T::FontStack(value) => {
                let font_stack = self.font_stack(value, &location)?;

                Value::FontStack(font_stack)
            }
            T::Palette(value) => {
                let palette = self.palette(value, &location)?;

                Value::Palette(palette)
            }
            T::Paint(value) => {
                let paint = self.paint(value, &location)?;

                Value::Paint(paint)
            }
            T::Stroke(value) => {
                let stroke = self.stroke(value, &location)?;

                Value::Stroke(stroke)
            }
            T::TextStyle(value) => {
                let text_style = self.text_style(value, &location)?;

                Value::TextStyle(text_style)
            }
            T::Effect(value) => {
                let effect = self.effect(value, &location)?;

                Value::Effect(effect)
            }
            T::LineHeight(value) => {
                let line_height = self.line_height(value, &location)?;

                Value::LineHeight(line_height)
            }
            T::Insets(value) => {
                let insets = self.insets(value, &location)?;

                Value::Insets(insets)
            }
        };
        self.visiting.remove(id);
        charge_encoded(self.resources, &mut self.cache_bytes, &value)?;
        let value_2 = Arc::new(value);
        self.cache.insert(id.to_owned(), value_2.clone());
        Ok(value_2)
    }

    scalar_resolver!(color, String, String, Color, "color", color_literal);
    scalar_resolver!(number, f32, f32, Number, "number", number_literal);
    scalar_resolver!(string, String, String, String, "string", string_literal);
    scalar_resolver!(
        length,
        ThemeLengthWireV1,
        ThemeLengthWireV1,
        Length,
        "length",
        length_literal
    );
    scalar_resolver!(
        font_stack,
        Vec<String>,
        Vec<String>,
        FontStack,
        "font-stack",
        font_stack_literal
    );
    scalar_resolver!(
        palette,
        Vec<ThemeValueV1<String>>,
        Vec<String>,
        Palette,
        "palette",
        palette_literal
    );
    scalar_resolver!(
        paint,
        ThemeDesignPaintV1,
        ThemeCanvasPaintWireV1,
        Paint,
        "paint",
        paint_literal
    );
    scalar_resolver!(
        stroke,
        ThemeDesignStrokeV1,
        ThemeStrokePatchWireV1,
        Stroke,
        "stroke",
        stroke_literal
    );
    scalar_resolver!(
        text_style,
        ThemeDesignTextStyleV1,
        ThemeTextStylePatchWireV1,
        TextStyle,
        "text-style",
        text_style_literal
    );
    scalar_resolver!(
        effect,
        ThemeDesignEffectV1,
        String,
        Effect,
        "effect",
        effect_literal
    );
    scalar_resolver!(
        line_height,
        ThemeLineHeightWireV1,
        ThemeLineHeightWireV1,
        LineHeight,
        "line-height",
        line_height_literal
    );
    scalar_resolver!(
        insets,
        ThemeInsetsWireV1,
        ThemeInsetsWireV1,
        Insets,
        "insets",
        insets_literal
    );

    fn color_literal(&mut self, value: &str, path: &str) -> Result<String> {
        if value.len() > 4096 {
            return Err(failure(path, "bounded-color", "color value is too long"));
        }

        ThemeColorValue::parse(value).map_err(|error| failure(path, "color", error.to_string()))?;
        Ok(value.to_owned())
    }

    fn number_literal(&mut self, value: &f32, path: &str) -> Result<f32> {
        if !value.is_finite() {
            return Err(failure(path, "finite-number", "number must be finite"));
        }

        Ok(*value)
    }

    fn string_literal(&mut self, value: &str, _: &str) -> Result<String> {
        Ok(value.to_owned())
    }

    fn length_literal(
        &mut self,
        value: &ThemeLengthWireV1,
        path: &str,
    ) -> Result<ThemeLengthWireV1> {
        let number = match value {
            ThemeLengthWireV1::PxValue(value_2)
            | ThemeLengthWireV1::Px { px: value_2 }
            | ThemeLengthWireV1::Percent { percent: value_2 } => value_2,
        };
        self.number_literal(number, path)?;
        Ok(value.clone())
    }

    fn font_stack_literal(&mut self, value: &[String], path: &str) -> Result<Vec<String>> {
        super::FontStack::new(value.iter().cloned())
            .map_err(|error| failure(path, "font-stack", error.to_string()))?;
        Ok(value.to_owned())
    }

    fn palette_literal(
        &mut self,
        value: &[ThemeValueV1<String>],
        path: &str,
    ) -> Result<Vec<String>> {
        if value.is_empty() || value.len() > 256 {
            return Err(failure(
                path,
                "bounded-palette",
                "palette must contain 1 to 256 colors",
            ));
        }

        value
            .iter()
            .enumerate()
            .map(|(index, color)| self.color(color, &child(path, index)))
            .collect()
    }

    fn line_height_literal(
        &mut self,
        value: &ThemeLineHeightWireV1,
        path: &str,
    ) -> Result<ThemeLineHeightWireV1> {
        let height = match value {
            ThemeLineHeightWireV1::Keyword(value_2) if value_2 == "normal" => super::LineHeight::Normal,
            ThemeLineHeightWireV1::Keyword(_) => {
                return Err(failure(
                    path,
                    "line-height",
                    "expected normal, a positive multiplier, or positive pixels",
                ));
            }
            ThemeLineHeightWireV1::Multiplier(value_3) => super::LineHeight::Multiplier(*value_3),
            ThemeLineHeightWireV1::Px { px } => super::LineHeight::Px(*px),
        };
        height
            .validate()
            .map_err(|error| failure(path, "line-height", error.to_string()))?;
        Ok(value.clone())
    }

    fn insets_literal(
        &mut self,
        value: &ThemeInsetsWireV1,
        path: &str,
    ) -> Result<ThemeInsetsWireV1> {
        let insets = match value {
            ThemeInsetsWireV1::All(value_2) => super::InsetsPx::all(*value_2),
            ThemeInsetsWireV1::Sides {
                top,
                right,
                bottom,
                left,
            } => super::InsetsPx {
                top: *top,
                right: *right,
                bottom: *bottom,
                left: *left,
            },
        };
        insets
            .validate("insets")
            .map_err(|error| failure(path, "insets", error.to_string()))?;
        Ok(value.clone())
    }

    fn bounded_number(
        &mut self,
        value: &ThemeValueV1<f32>,
        path: &str,
        min: Option<f32>,
        max: Option<f32>,
    ) -> Result<f32> {
        let number = self.number(value, path)?;

        if min.is_some_and(|min_2| number < min_2) || max.is_some_and(|max_2| number > max_2) {
            return Err(failure(
                path,
                "bounded-number",
                "number is outside the consumer's bounds",
            ));
        }

        self.constrain_last(path, |domain| {
            domain.min = min;
            domain.max = max;
        });
        Ok(number)
    }

    fn pixels(
        &mut self,
        value: &ThemeValueV1<ThemeLengthWireV1>,
        path: &str,
        min: Option<f32>,
    ) -> Result<f32> {
        let length = self.length(value, path)?;
        let number = match length {
            ThemeLengthWireV1::PxValue(value_2) | ThemeLengthWireV1::Px { px: value_2 } => value_2,
            ThemeLengthWireV1::Percent { .. } => {
                return Err(failure(
                    path,
                    "pixel-length",
                    "this property requires pixels",
                ));
            }
        };

        if min.is_some_and(|min_2| number < min_2) {
            return Err(failure(
                path,
                "bounded-pixel-length",
                "pixel length is below the consumer's minimum",
            ));
        }

        self.constrain_last(path, |domain| {
            domain.units = vec!["px".to_owned()];
            domain.min = min;
        });
        Ok(number)
    }

    fn choice(
        &mut self,
        value: &ThemeValueV1<String>,
        path: &str,
        choices: &'static [&'static str],
    ) -> Result<String> {
        let value_2 = self.string(value, path)?;

        if !choices.contains(&value_2.as_str()) {
            return Err(failure(
                path,
                "enum-choice",
                format!("expected one of: {}", choices.join(", ")),
            ));
        }

        self.constrain_last(path, |domain| {
            domain.choices = choices.iter().map(|value_3| (*value_3).to_owned()).collect()
        });
        Ok(value_2)
    }

    fn constrain_last(&mut self, path: &str, change: impl FnOnce(&mut ThemeDesignValueDomain)) {
        {
            match self
                .references
                .iter_mut()
                .rev()
                .find(|reference| reference.path == path) {
                Some(reference) => {
                    change(&mut reference.domain);
                },
                ::core::option::Option::None => {},
            };
        }
    }

    fn style(&mut self, value: &ThemeDesignStyleV1, path: &str) -> Result<ThemeStylePatchWireV1> {
        let fill = self.patch(&value.fill, &child(path, "fill"), Self::paint)?;
        let opacity = self.patch(&value.opacity, &child(path, "opacity"), Self::opacity)?;
        let fill_opacity = self.patch(
            &value.fill_opacity,
            &child(path, "fill_opacity"),
            Self::opacity,
        )?;
        let stroke = value
            .stroke
            .as_ref()
            .map(|value_2| self.stroke(value_2, &child(path, "stroke")))
            .transpose()?;
        let radius = self.patch(
            &value.radius,
            &child(path, "radius"),
            Self::nonnegative_pixels,
        )?;
        let padding = self.patch(&value.padding, &child(path, "padding"), Self::insets)?;
        let typography = value
            .typography
            .as_ref()
            .map(|value_3| self.text_style(value_3, &child(path, "typography")))
            .transpose()?;
        let effect = self.patch(&value.effect, &child(path, "effect"), Self::effect)?;

        Ok(ThemeStylePatchWireV1 {
            fill,
            opacity,
            fill_opacity,
            stroke,
            radius,
            padding,
            typography,
            effect,
        })
    }

    fn patch<T, U>(
        &mut self,
        value: &SpecifiedWireV1<T>,
        path: &str,
        lower: fn(&mut Self, &T, &str) -> Result<U>,
    ) -> Result<SpecifiedWireV1<U>> {
        Ok(match value {
            SpecifiedWireV1::Unspecified => SpecifiedWireV1::Unspecified,
            SpecifiedWireV1::Clear => SpecifiedWireV1::Clear,
            SpecifiedWireV1::Value(value_2) => SpecifiedWireV1::Value(lower(self, value_2, path)?),
        })
    }

    fn opacity(&mut self, value: &ThemeValueV1<f32>, path: &str) -> Result<f32> {
        self.bounded_number(value, path, Some(0.0), Some(1.0))
    }

    fn nonnegative_pixels(
        &mut self,
        value: &ThemeValueV1<ThemeLengthWireV1>,
        path: &str,
    ) -> Result<f32> {
        self.pixels(value, path, Some(0.0))
    }

    fn signed_pixels(
        &mut self,
        value: &ThemeValueV1<ThemeLengthWireV1>,
        path: &str,
    ) -> Result<f32> {
        self.pixels(value, path, None)
    }

    fn cap(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(value, path, &["butt", "round", "square"])
    }

    fn join(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(value, path, &["miter", "round", "bevel"])
    }

    fn stroke_literal(
        &mut self,
        value: &ThemeDesignStrokeV1,
        path: &str,
    ) -> Result<ThemeStrokePatchWireV1> {
        let dasharray = match &value.dasharray {
            SpecifiedWireV1::Value(values) => {
                if values.len() > 64 {
                    return Err(failure(path, "bounded-dashes", "too many dash lengths"));
                }

                SpecifiedWireV1::Value(
                    { let checked_value = values
                        .iter()
                        .enumerate()
                        .map(|(index, value_2)| {
                            self.bounded_number(
                                value_2,
                                &format!("{path}/dasharray/{index}"),
                                Some(0.0),
                                None,
                            )
                        })
                        .collect::<Result<_>>()?; checked_value },
                )
            }
            SpecifiedWireV1::Clear => SpecifiedWireV1::Clear,
            SpecifiedWireV1::Unspecified => SpecifiedWireV1::Unspecified,
        };
        let paint = self.patch(&value.paint, &child(path, "paint"), Self::paint)?;
        let width = self.patch(
            &value.width,
            &child(path, "width"),
            Self::nonnegative_pixels,
        )?;
        let linecap = self.patch(&value.linecap, &child(path, "linecap"), Self::cap)?;
        let linejoin = self.patch(&value.linejoin, &child(path, "linejoin"), Self::join)?;
        let opacity = self.patch(&value.opacity, &child(path, "opacity"), Self::opacity)?;

        Ok(ThemeStrokePatchWireV1 {
            paint,
            width,
            dasharray,
            linecap,
            linejoin,
            opacity,
        })
    }

    fn text_style_literal(
        &mut self,
        value: &ThemeDesignTextStyleV1,
        path: &str,
    ) -> Result<ThemeTextStylePatchWireV1> {
        let font_stack = self.patch(
            &value.font_stack,
            &child(path, "font_stack"),
            Self::font_stack,
        )?;
        let font_size_px = self.patch(
            &value.font_size_px,
            &child(path, "font_size_px"),
            Self::positive_pixels,
        )?;
        let font_weight = self.patch(
            &value.font_weight,
            &child(path, "font_weight"),
            Self::font_weight,
        )?;
        let font_style = self.patch(
            &value.font_style,
            &child(path, "font_style"),
            Self::font_style,
        )?;
        let line_height = self.patch(
            &value.line_height,
            &child(path, "line_height"),
            Self::line_height,
        )?;
        let letter_spacing_px = self.patch(
            &value.letter_spacing_px,
            &child(path, "letter_spacing_px"),
            Self::signed_pixels,
        )?;
        let word_spacing_px = self.patch(
            &value.word_spacing_px,
            &child(path, "word_spacing_px"),
            Self::signed_pixels,
        )?;
        let transform = self.patch(&value.transform, &child(path, "transform"), Self::transform)?;
        let decoration = self.patch(
            &value.decoration,
            &child(path, "decoration"),
            Self::decoration,
        )?;
        let text_align = self.patch(
            &value.text_align,
            &child(path, "text_align"),
            Self::text_align,
        )?;
        let white_space = self.patch(
            &value.white_space,
            &child(path, "white_space"),
            Self::white_space,
        )?;
        let wrap = self.patch(&value.wrap, &child(path, "wrap"), Self::wrap)?;

        Ok(ThemeTextStylePatchWireV1 {
            font_stack,
            font_size_px,
            font_weight,
            font_style,
            line_height,
            letter_spacing_px,
            word_spacing_px,
            transform,
            decoration,
            text_align,
            white_space,
            wrap,
        })
    }

    fn positive_pixels(
        &mut self,
        value: &ThemeValueV1<ThemeLengthWireV1>,
        path: &str,
    ) -> Result<f32> {
        self.pixels(value, path, Some(f32::MIN_POSITIVE))
    }

    fn font_weight(&mut self, value: &ThemeValueV1<f32>, path: &str) -> Result<u16> {
        let value_2 = self.bounded_number(value, path, Some(1.0), Some(1000.0))?;

        if !::core::matches!(::core::primitive::f32::classify(value_2.fract()), ::core::num::FpCategory::Zero) {
            return Err(failure(
                path,
                "integer-font-weight",
                "font weight must be an integer",
            ));
        }

        Ok(value_2 as u16)
    }

    fn font_style(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(value, path, &["normal", "italic", "oblique"])
    }

    fn transform(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(
            value,
            path,
            &["none", "uppercase", "lowercase", "capitalize"],
        )
    }

    fn decoration(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(
            value,
            path,
            &["none", "underline", "overline", "line-through"],
        )
    }

    fn text_align(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(value, path, &["start", "center", "end"])
    }

    fn white_space(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(
            value,
            path,
            &["normal", "pre", "no-wrap", "pre-wrap", "pre-line"],
        )
    }

    fn wrap(&mut self, value: &ThemeValueV1<String>, path: &str) -> Result<String> {
        self.choice(value, path, &["normal", "break-word", "anywhere"])
    }

    fn typography(&mut self, value: &ThemeDesignTypographyV1) -> Result<ThemeTypographySpecWireV1> {
        let default = value
            .default
            .as_ref()
            .map(|value_2| {
                self.text_style(value_2, "/typography/default")
                    .map(complete_text_style)
            })
            .transpose()?;
        let families = value
            .families
            .iter()
            .map(|(family, value_3)| {
                self.text_style(value_3, &child("/typography/families", family))
                    .map(complete_text_style)
                    .map(|value_4| (family.clone(), value_4))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        Ok(ThemeTypographySpecWireV1 {
            default,
            families: (!families.is_empty()).then_some(families),
        })
    }

    fn paint_literal(
        &mut self,
        value: &ThemeDesignPaintV1,
        path: &str,
    ) -> Result<ThemeCanvasPaintWireV1> {
        use ThemeCanvasPaintObjectWireV1 as W;
        use ThemeDesignPaintObjectV1 as D;
        let paint = match value {
            ThemeDesignPaintV1::Color(color) => {
                return Ok(ThemeCanvasPaintWireV1::Color(
                    { let checked_value = self.color_literal(color, path)?; checked_value },
                ));
            }
            ThemeDesignPaintV1::Structured(paint) => paint,
        };
        Ok(ThemeCanvasPaintWireV1::Structured(match paint {
            D::Transparent => W::Transparent,
            D::Solid { color } => {
                let own_color = self.color(color, &child(path, "color"))?;

                W::Solid {
                    color: own_color,
                }
            }
            D::LinearGradient {
                angle_degrees,
                stops,
                repetition,
            } => {
                let number = self.number(angle_degrees, &child(path, "angle_degrees"))?;
                let own_stops = self.stops(stops, &child(path, "stops"))?;

                W::LinearGradient {
                    angle_degrees: number,
                    stops: own_stops,
                    repetition: repetition.clone(),
                }
            }
            D::RadialGradient {
                center_x,
                center_y,
                radius,
                stops,
                repetition,
            } => {
                let length = self.length(center_x, &child(path, "center_x"))?;
                let own_length = self.length(center_y, &child(path, "center_y"))?;

                W::RadialGradient {
                    center_x: length,
                    center_y: own_length,
                    radius: self.length(radius, &child(path, "radius"))?,
                    stops: self.stops(stops, &child(path, "stops"))?,
                    repetition: repetition.clone(),
                }
            }
            D::Pattern {
                pattern,
                cell_width,
                cell_height,
                foreground,
                background,
                angle_degrees,
            } => {
                if !["grid", "dots", "stripes"].contains(&pattern.as_str()) {
                    return Err(failure(path, "pattern-kind", "unknown pattern kind"));
                }

                W::Pattern {
                    pattern: pattern.clone(),
                    cell_width: self.positive_pixels(cell_width, &child(path, "cell_width"))?,
                    cell_height: self.positive_pixels(cell_height, &child(path, "cell_height"))?,
                    foreground: self.color(foreground, &child(path, "foreground"))?,
                    background: background
                        .as_ref()
                        .map(|value_2| self.color(value_2, &child(path, "background")))
                        .transpose()?,
                    angle_degrees: angle_degrees
                        .as_ref()
                        .map(|value_3| self.number(value_3, &child(path, "angle_degrees")))
                        .transpose()?,
                }
            }
        }))
    }

    fn stops(
        &mut self,
        values: &[ThemeDesignGradientStopV1],
        path: &str,
    ) -> Result<Vec<ThemeGradientStopWireV1>> {
        if !(2..=64).contains(&values.len()) {
            return Err(failure(
                path,
                "gradient-stops",
                "a gradient requires 2 to 64 stops",
            ));
        }

        let mut previous = 0.0;
        values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let path_2 = child(path, index);
                let offset = self.bounded_number(
                    &value.offset,
                    &child(&path_2, "offset"),
                    Some(previous),
                    Some(1.0),
                )?;
                previous = offset;
                let color = self.color_alpha(&value.color, value.opacity.as_ref(), &path_2)?;

                Ok(ThemeGradientStopWireV1 {
                    offset,
                    color,
                })
            })
            .collect()
    }

    fn color_alpha(
        &mut self,
        color: &ThemeValueV1<String>,
        opacity: Option<&ThemeValueV1<f32>>,
        path: &str,
    ) -> Result<String> {
        let color_2 = self.color(color, &child(path, "color"))?;

        let opacity_2 = match opacity {
            Some(matched_opacity_2) => matched_opacity_2,
            ::core::option::Option::None => return Ok(color_2),
        };

        let opacity_3 = self.opacity(opacity_2, &child(path, "opacity"))?;

        if ::core::primitive::f32::to_bits(opacity_3) == ::core::primitive::f32::to_bits(1.0) {
            return Ok(color_2);
        }

        use merman_markup::theme_color::{ColorChannel, ThemeColor};
        let color_3 =
            ThemeColor::parse(&color_2).map_err(|error| failure(path, "color", error.to_string()))?;
        let opacity_4 = opacity_3
            .to_string()
            .parse::<f64>()
            .map_err(|_| failure(path, "finite-opacity", "invalid opacity"))?;
        Ok(format!(
            "rgba({}, {}, {}, {})",
            color_3.channel(ColorChannel::Red),
            color_3.channel(ColorChannel::Green),
            color_3.channel(ColorChannel::Blue),
            color_3.channel(ColorChannel::Alpha) * opacity_4
        ))
    }

    fn canvas(&mut self, value: &ThemeDesignCanvasV1, path: &str) -> Result<ThemeCanvasSpecWireV1> {
        if value.layers.len() > 32 {
            return Err(failure(
                path,
                "bounded-canvas-layers",
                "too many canvas layers",
            ));
        }

        let mut layer_bytes = 0;
        let layers = value
            .layers
            .iter()
            .enumerate()
            .map(|(index, layer)| {
                let path_2 = format!("{path}/layers/{index}");

                if layer.blend_mode.as_ref().is_some_and(|mode| {
                    ![
                        "normal",
                        "multiply",
                        "screen",
                        "overlay",
                        "darken",
                        "lighten",
                        "difference",
                    ]
                    .contains(&mode.as_str())
                }) {
                    return Err(failure(&path_2, "blend-mode", "unknown blend mode"));
                }

                let paint = self.paint(&layer.paint, &child(&path_2, "paint"))?;
                let opacity = layer
                    .opacity
                    .as_ref()
                    .map(|value_2| self.opacity(value_2, &child(&path_2, "opacity")))
                    .transpose()?;
                let layer_2 = ThemeCanvasLayerWireV1 {
                    paint,
                    opacity,
                    blend_mode: layer.blend_mode.clone(),
                    offset_x: layer
                        .offset_x
                        .as_ref()
                        .map(|value_3| self.signed_pixels(value_3, &child(&path_2, "offset_x")))
                        .transpose()?,
                    offset_y: layer
                        .offset_y
                        .as_ref()
                        .map(|value_4| self.signed_pixels(value_4, &child(&path_2, "offset_y")))
                        .transpose()?,
                };
                charge_encoded(self.resources, &mut layer_bytes, &layer_2)?;
                Ok(layer_2)
            })
            .collect::<Result<Vec<_>>>()?;
        let base = value
            .base
            .as_ref()
            .map(|value_5| self.paint(value_5, &child(path, "base")))
            .transpose()?;

        Ok(ThemeCanvasSpecWireV1 {
            base,
            layers: (!layers.is_empty()).then_some(layers),
            bleed: value
                .bleed
                .as_ref()
                .map(|value_6| self.insets(value_6, &child(path, "bleed")))
                .transpose()?,
        })
    }

    fn effect_literal(&mut self, value: &ThemeDesignEffectV1, path: &str) -> Result<String> {
        if self.effects.len() >= MAX_TOKENS.wrapping_add(super::semantic::MAX_THEME_RULES) {
            return Err(failure(
                path,
                "bounded-effects",
                "too many authored theme effects",
            ));
        }

        let id = format!("design-effect-{}", self.effects.len());
        let (composition, color_space, primitives) = match value {
            ThemeDesignEffectV1::Graph {
                color_space,
                primitives,
            } => (None, color_space.clone(), primitives.clone()),
            ThemeDesignEffectV1::ShadowStack {
                composition,
                color_space,
                shadows,
            } => {
                if shadows.is_empty() || shadows.len() > 256 {
                    return Err(failure(
                        path,
                        "bounded-shadows",
                        "a shadow stack requires 1 to 256 shadows",
                    ));
                }

                let independent = *composition == ThemeShadowCompositionV1::Independent;
                let primitives = shadows
                    .iter()
                    .enumerate()
                    .map(|(index, shadow)| {
                        let path_2 = format!("{path}/shadows/{index}");
                        Ok(ThemeEffectPrimitiveWireV1::DropShadow {
                            input: Some(
                                if independent || index == 0 {
                                    "source-graphic"
                                } else {
                                    "previous"
                                }
                                .to_owned(),
                            ),
                            offset_x: self
                                .signed_pixels(&shadow.offset_x, &child(&path_2, "offset_x"))?,
                            offset_y: self
                                .signed_pixels(&shadow.offset_y, &child(&path_2, "offset_y"))?,
                            blur_radius: self.nonnegative_pixels(
                                &shadow.std_deviation,
                                &child(&path_2, "std_deviation"),
                            )?,
                            spread: 0.0,
                            color: self.color_alpha(
                                &shadow.color,
                                shadow.opacity.as_ref(),
                                &path_2,
                            )?,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                (
                    independent.then(|| "independent".to_owned()),
                    Some(match color_space.clone() {
                        ::core::option::Option::Some(present) => present,
                        ::core::option::Option::None => "srgb".to_owned(),
                    }),
                    primitives,
                )
            }
        };
        let effect = ThemeEffectEntryWireV1::Graph {
            id: id.clone(),
            composition,
            color_space,
            primitives,
        };
        charge_encoded(self.resources, &mut self.cache_bytes, &effect)?;
        self.effects.push(effect);
        Ok(id)
    }
}

#[must_use]
fn complete_text_style(style: ThemeTextStylePatchWireV1) -> ThemeTextStyleWireV1 {
    #[must_use]
    fn value<T>(patch: SpecifiedWireV1<T>) -> Option<T> {
        match patch {
            SpecifiedWireV1::Value(value) => Some(value),
            _ => None,
        }
    }

    ThemeTextStyleWireV1 {
        font_stack: value(style.font_stack),
        font_size_px: value(style.font_size_px),
        font_weight: value(style.font_weight),
        font_style: value(style.font_style),
        line_height: value(style.line_height),
        letter_spacing_px: value(style.letter_spacing_px),
        word_spacing_px: value(style.word_spacing_px),
        transform: value(style.transform),
        decoration: value(style.decoration),
        text_align: value(style.text_align),
        white_space: value(style.white_space),
        wrap: value(style.wrap),
    }
}
