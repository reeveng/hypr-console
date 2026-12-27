#[cfg(feature = "editor-facts")]
use console_core_iteration::RejectSome;
use console_core_arithmetic::WithinLimitsSubtract;
#[cfg(feature = "presentation")]
use crate::SourcePresentationMetadata;
use crate::diagrams::scan::LineCursor;
#[cfg(feature = "editor-facts")]
use crate::family::EditorFactsDemand;
use crate::sanitize::sanitize_text;
#[cfg(feature = "editor-facts")]
use crate::{
    EditorExpectedSyntax, EditorExpectedSyntaxKind, EditorSemanticFacts, EditorSemanticKind,
    EditorSemanticSymbol,
};
use crate::{
    Error, MermaidConfig, OperationControl, OperationControlResult, Result, SourceSpan,
    family::CombinedSemanticFailure,
};
#[cfg(feature = "compat-json")]
use serde_json::Value;
#[cfg(all(test, feature = "compat-json"))]
use serde_json::json;
#[cfg(test)]
use std::cell::Cell;
use std::collections::HashMap;

#[cfg(test)]
thread_local! {
    static QUADRANT_SYNTAX_CONSTRUCTION_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
fn reset_quadrant_syntax_construction_count() {
    QUADRANT_SYNTAX_CONSTRUCTION_COUNT.set(0);
}

#[cfg(test)]
fn quadrant_syntax_construction_count() -> usize {
    QUADRANT_SYNTAX_CONSTRUCTION_COUNT.get()
}

pub(crate) use merman_model::families::quadrant_chart::{
    QuadrantChartAxesModel, QuadrantChartDiagramModel, QuadrantChartPointModel,
    QuadrantChartQuadrantsModel, QuadrantChartStyles,
};

pub(crate) fn sanitize_common_db_fields(
    model: &mut QuadrantChartDiagramModel,
    config: &crate::MermaidConfig,
) {
    crate::common_db::sanitize_optional_title(&mut model.title, config);
    crate::common_db::sanitize_optional_acc_title(&mut model.acc_title, config);
    crate::common_db::sanitize_optional_acc_descr(&mut model.acc_descr, config);
}

#[derive(Debug, Default)]
struct QuadrantDb {
    quadrant1_text: String,
    quadrant2_text: String,
    quadrant3_text: String,
    quadrant4_text: String,
    x_axis_left_text: String,
    x_axis_right_text: String,
    y_axis_bottom_text: String,
    y_axis_top_text: String,
    points: Vec<QuadrantChartPointModel>,
    classes: HashMap<String, QuadrantChartStyles>,
}

impl QuadrantDb {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn set_quadrant_text(&mut self, idx: u8, text: &str, config: &MermaidConfig) {
        let t = sanitize_text(text.trim(), config);

        match idx {
            1 => self.quadrant1_text = t,
            2 => self.quadrant2_text = t,
            3 => self.quadrant3_text = t,
            4 => self.quadrant4_text = t,
            _ => {}
        }
    }

    fn set_x_axis_left(&mut self, text: &str, config: &MermaidConfig) {
        self.x_axis_left_text = sanitize_text(text.trim(), config);
    }

    fn set_x_axis_right(&mut self, text: &str, config: &MermaidConfig) {
        self.x_axis_right_text = sanitize_text(text.trim(), config);
    }

    fn set_y_axis_bottom(&mut self, text: &str, config: &MermaidConfig) {
        self.y_axis_bottom_text = sanitize_text(text.trim(), config);
    }

    fn set_y_axis_top(&mut self, text: &str, config: &MermaidConfig) {
        self.y_axis_top_text = sanitize_text(text.trim(), config);
    }

    fn add_class(&mut self, class_name: &str, styles: &[String]) -> Result<()> {
        let parsed = parse_styles(styles)?;
        self.classes.insert(class_name.to_string(), parsed);
        Ok(())
    }

    fn add_point(
        &mut self,
        text: &str,
        class_name: Option<String>,
        x: f64,
        y: f64,
        styles: &[String],
        config: &MermaidConfig,
    ) -> Result<()> {
        let styles_obj = parse_styles(styles)?;
        let text_2 = sanitize_text(text.trim(), config);
        let p = QuadrantChartPointModel {
            text: text_2,
            x,
            y,
            class_name,
            styles: styles_obj,
        };
        self.points.insert(0, p);
        Ok(())
    }
}

struct QuadrantSemanticSource {
    model: QuadrantChartDiagramModel,
    #[cfg(feature = "editor-facts")]
    editor_facts: Option<EditorSemanticFacts>,
}

fn parse_styles(styles: &[String]) -> Result<QuadrantChartStyles> {
    let mut out = QuadrantChartStyles::default();

    for raw in styles {
        let style = raw.trim();

        if style.is_empty() {
            continue;
        }

        let (key, value) = style.split_once(':').ok_or_else(|| {
            Error::diagram_parse_fallback(
                "quadrantChart".to_string(),
                format!("style named {style} is not supported."),
            )
        })?;
        let key_2 = key.trim();
        let value_2 = value.trim();

        match key_2 {
            "radius" => {
                if !value_2.chars().all(|c| c.is_ascii_digit()) {
                    return Err(Error::diagram_parse_fallback(
                        "quadrantChart".to_string(),
                        format!("value for {key} {value} is invalid, please use a valid number", key = key_2, value = value_2),
                    ));
                }

                let checked_value = value_2.parse::<i64>().map_err(|e| {
                    Error::diagram_parse_fallback("quadrantChart".to_string(), e.to_string())
                })?;
                out.radius = Some(checked_value);
            }
            "color" => {
                if !is_valid_hex_code(value_2) {
                    return Err(Error::diagram_parse_fallback(
                        "quadrantChart".to_string(),
                        format!("value for {key} {value} is invalid, please use a valid hex code", key = key_2, value = value_2),
                    ));
                }

                out.color = Some(value_2.to_string());
            }
            "stroke-color" => {
                if !is_valid_hex_code(value_2) {
                    return Err(Error::diagram_parse_fallback(
                        "quadrantChart".to_string(),
                        format!("value for {key} {value} is invalid, please use a valid hex code", key = key_2, value = value_2),
                    ));
                }

                out.stroke_color = Some(value_2.to_string());
            }
            "stroke-width" => {
                if !is_valid_px(value_2) {
                    return Err(Error::diagram_parse_fallback(
                        "quadrantChart".to_string(),
                        format!(
                            "value for {key} {value} is invalid, please use a valid number of pixels (eg. 10px)"
                        , key = key_2, value = value_2),
                    ));
                }

                out.stroke_width = Some(value_2.to_string());
            }
            _ => {
                return Err(Error::diagram_parse_fallback(
                    "quadrantChart".to_string(),
                    format!("style named {key} is not supported.", key = key_2),
                ));
            }
        }
    }

    Ok(out)
}

#[must_use]
fn is_valid_hex_code(value: &str) -> bool {
    let v = value.strip_prefix('#').unwrap_or(value);
    (v.len() == 3 || v.len() == 6) && v.chars().all(|c| c.is_ascii_hexdigit())
}

#[must_use]
fn is_valid_px(value: &str) -> bool {
    let num = {
        let optional_num = value.strip_suffix("px");

        match optional_num {
            Some(matched_num) => matched_num,
            ::core::option::Option::None => return false,
        }
    };

    !num.is_empty() && num.chars().all(|c| c.is_ascii_digit())
}

#[must_use]
fn next_char_at(s: &str, idx: usize) -> Option<char> {
    let checked_value = s.get(idx..)?;
    checked_value.chars().next()
}

#[must_use]
fn strip_inline_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut brace_depth = 0usize;
    let mut i = 0usize;

    while i.wrapping_add(1) < line.len() {
        let ch = {
            let optional_ch = next_char_at(line, i);

            match optional_ch {
                Some(matched_ch) => matched_ch,
                ::core::option::Option::None => break,
            }
        };

        match ch {
            '"' => {
                in_quotes = !in_quotes;
                i = i.wrapping_add(1);
                continue;
            },
            _ => {},
        }

        if !in_quotes && ch == '{' {
            brace_depth = brace_depth.wrapping_add(1);
        } else if !in_quotes && ch == '}' {
            brace_depth = brace_depth.within_limits_subtract(1);
        }

        if !in_quotes && brace_depth == 0 && line[i..].starts_with("%%") {
            return &line[..i];
        }

        match (ch.len_utf8(), &mut i) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    line
}

#[must_use]
fn is_axis_delim_at(s: &str, idx: usize) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();

    if idx >= bytes.len() {
        return None;
    }

    if bytes[idx] != b'-' {
        return None;
    }

    let mut j = idx;
    let mut dash_count = 0usize;

    while match <[_]>::get(&*bytes, j) { ::core::option::Option::Some(&checked_element) => checked_element == b'-', ::core::option::Option::None => false } {
        dash_count = dash_count.wrapping_add(1);
        j = j.wrapping_add(1);
    }

    match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(dash_count), &::core::convert::identity(2)); _explicit_ordering } {
        ::core::cmp::Ordering::Less => {
            return None;
        },
        ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {},
    }

    if match <[_]>::get(&*bytes, j) { ::core::option::Option::Some(&checked_element) => checked_element == b'>', ::core::option::Option::None => false } {
        Some((idx, j.wrapping_add(1)))
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
struct SourceSlice<'source> {
    text: &'source str,
    start: usize,
}

impl<'source> SourceSlice<'source> {
    #[must_use]
    fn new(text: &'source str, start: usize) -> Self {
        Self { text, start }
    }

    #[must_use]
    fn end(self) -> usize {
        self.start.wrapping_add(self.text.len())
    }

    #[must_use]
    fn span(self) -> SourceSpan {
        SourceSpan::new(self.start, self.end())
    }

    #[must_use]
    fn trim_start(self) -> Self {
        let text = self.text.trim_start();
        Self::new(text, self.end().within_limits_subtract(text.len()))
    }

    #[must_use]
    fn trim_end(self) -> Self {
        Self::new(self.text.trim_end(), self.start)
    }

    #[must_use]
    fn trim(self) -> Self {
        self.trim_start().trim_end()
    }

    #[must_use]
    fn subslice(self, start: usize, end: usize) -> Self {
        Self::new(&self.text[start..end], (::core::num::Wrapping(self.start) + ::core::num::Wrapping(start)).0)
    }
}

#[derive(Debug, Clone)]
struct ParsedText<'source> {
    value: String,
    #[cfg_attr(
        not(feature = "editor-facts"),
        allow(
            dead_code,
            reason = "The shared parsed text retains its source slice for optional editor facts."
        )
    )]
    content: SourceSlice<'source>,
}

fn parse_text_slice(input: SourceSlice<'_>) -> Result<ParsedText<'_>> {
    let input_2 = input.trim();

    if input_2.text.starts_with("\"`") {
        if input_2.text.len() < 4 || !input_2.text.ends_with("`\"") {
            return Err(Error::diagram_parse_fallback(
                "quadrantChart".to_string(),
                "unterminated markdown string".to_string(),
            ));
        }

        let content = input_2.subslice(2, input_2.text.len().wrapping_sub(2));
        return Ok(ParsedText {
            value: content.text.to_string(),
            content,
        });
    }

    if input_2.text.starts_with('"') {
        if input_2.text.len() < 2 || !input_2.text.ends_with('"') {
            return Err(Error::diagram_parse_fallback(
                "quadrantChart".to_string(),
                "unterminated string".to_string(),
            ));
        }

        let content = input_2.subslice(1, input_2.text.len().wrapping_sub(1));
        return Ok(ParsedText {
            value: content.text.to_string(),
            content,
        });
    }

    Ok(ParsedText {
        value: input_2.text.to_string(),
        content: input_2,
    })
}

struct ParsedAxis<'source> {
    left: ParsedText<'source>,
    right: Option<ParsedText<'source>>,
    operator: Option<SourceSpan>,
}

fn parse_axis_text(input: SourceSlice<'_>) -> Result<ParsedAxis<'_>> {
    let mut in_quotes = false;
    let mut index = 0usize;

    while index < input.text.len() {
        let ch = {
            let optional_ch = next_char_at(input.text, index);

            match optional_ch {
                Some(matched_ch) => matched_ch,
                ::core::option::Option::None => break,
            }
        };

        match ch {
            '"' => {
                in_quotes = !in_quotes;

                match (ch.len_utf8(), &mut index) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            },
            _ => {},
        }

        if !in_quotes && let Some((start, end)) = is_axis_delim_at(input.text, index) {
            let left = parse_text_slice(input.subslice(0, start))?;
            let right = input.subslice(end, input.text.len()).trim();
            let transpose = (!right.text.is_empty())
                .then(|| parse_text_slice(right))
                .transpose()?;
            return Ok(ParsedAxis {
                left,
                right: transpose,
                operator: Some(SourceSpan::new(input.start.wrapping_add(start), input.start.wrapping_add(end))),
            });
        }

        match (ch.len_utf8(), &mut index) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    let text_slice = parse_text_slice(input)?;

    Ok(ParsedAxis {
        left: text_slice,
        right: None,
        operator: None,
    })
}

fn parse_unit_interval_token(raw: &str) -> Result<f64> {
    let s = raw.trim();

    if s == "1" {
        return Ok(1.0);
    }

    if s == "0" {
        return Ok(0.0);
    }

    if let Some(rest) = s.strip_prefix("0.")
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return s.parse::<f64>().map_err(|e| {
            Error::diagram_parse_fallback("quadrantChart".to_string(), e.to_string())
        });
    }

    Err(Error::diagram_parse_fallback(
        "quadrantChart".to_string(),
        "invalid point coordinate".to_string(),
    ))
}

struct ParsedStyleList<'source> {
    items: Vec<SourceSlice<'source>>,
}

#[must_use]
fn split_style_slices(input: SourceSlice<'_>) -> ParsedStyleList<'_> {
    let mut styles = Vec::new();
    let mut start = 0usize;

    for (index, ch) in input.text.char_indices() {
        match ch {
            ',' => {
                let style = input.subslice(start, index).trim();

                if !style.text.is_empty() {
                    styles.push(style);
                }

                start = (::core::num::Wrapping(index) + ::core::num::Wrapping(ch.len_utf8())).0;
            },
            _ => {},
        }
    }

    let style = input.subslice(start, input.text.len()).trim();

    if !style.text.is_empty() {
        styles.push(style);
    }

    ParsedStyleList { items: styles }
}

#[must_use]
fn find_point_colon(s: &str) -> Option<usize> {
    let mut in_quotes = false;
    let mut i = 0usize;

    while i < s.len() {
        let ch = {
            let optional_ch = next_char_at(s, i);

            match optional_ch {
                Some(matched_ch) => matched_ch,
                ::core::option::Option::None => break,
            }
        };

        match ch {
            '"' => {
                in_quotes = !in_quotes;
                i = i.wrapping_add(1);
                continue;
            },
            _ => {},
        }

        if !in_quotes && ch == ':' {
            let mut j = i.wrapping_add(1);

            'inner_while_2: while j < s.len() {
                let c2 = {
                    let optional_c2 = next_char_at(s, j);

                    match optional_c2 {
                        Some(matched_c2) => matched_c2,
                        ::core::option::Option::None => break 'inner_while_2,
                    }
                };

                if c2.is_whitespace() {
                    match (c2.len_utf8(), &mut j) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue 'inner_while_2;
                }

                match c2 {
                    '[' => {
                        return Some(i);
                    },
                    _ => {},
                }

                break 'inner_while_2;
            }
        }

        match (ch.len_utf8(), &mut i) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    None
}

#[must_use]
fn find_class_marker(input: &str) -> Option<usize> {
    let mut in_quotes = false;
    let mut last = None;
    let mut index = 0usize;

    while index < input.len() {
        let ch = {
            let optional_ch = next_char_at(input, index);

            match optional_ch {
                Some(matched_ch) => matched_ch,
                ::core::option::Option::None => break,
            }
        };

        if ch == '"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && input[index..].starts_with(":::") {
            last = Some(index);
            index = index.wrapping_add(3);
            continue;
        }

        match (ch.len_utf8(), &mut index) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    last
}

struct ParsedPoint<'source> {
    label: ParsedText<'source>,
    class_name: Option<SourceSlice<'source>>,
    #[cfg(feature = "editor-facts")]
    class_marker: Option<SourceSpan>,
    x: f64,
    y: f64,
    styles: Vec<SourceSlice<'source>>,
}

fn parse_point_statement(statement: SourceSlice<'_>) -> Result<Option<ParsedPoint<'_>>> {
    let colon_idx = {
        let optional_colon_idx = find_point_colon(statement.text);

        match optional_colon_idx {
            Some(matched_colon_idx) => matched_colon_idx,
            ::core::option::Option::None => return Ok(None),
        }
    };

    let head = statement.subslice(0, colon_idx).trim_end();
    let tail = statement
        .subslice(::core::primitive::usize::wrapping_add(colon_idx, 1), statement.text.len())
        .trim_start();

    let (class_name, _class_marker, label_input) =
        if let Some(marker) = find_class_marker(head.text) {
            let class = head.subslice(::core::primitive::usize::wrapping_add(marker, 3), head.text.len()).trim();

            if class
                .text
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                (
                    (!class.text.is_empty()).then_some(class),
                    Some(SourceSpan::new(
                        head.start.wrapping_add(marker),
                        head.start.wrapping_add(marker).wrapping_add(3),
                    )),
                    head.subslice(0, marker).trim_end(),
                )
            } else {
                (None, None, head)
            }
        } else {
            (None, None, head)
        };
    let label = parse_text_slice(label_input)?;

    if !tail.text.starts_with('[') {
        return Err(Error::diagram_parse_fallback(
            "quadrantChart".to_string(),
            "expected '[' after ':'".to_string(),
        ));
    }

    let after_bracket = tail.subslice(1, tail.text.len());

    let Some(close_rel) = after_bracket.text.find(']') else {
        return Err(Error::diagram_parse_fallback(
            "quadrantChart".to_string(),
            "unterminated point coordinate; missing ']'".to_string(),
        ));
    };

    let inside = after_bracket.subslice(0, close_rel);
    let after = after_bracket.subslice(close_rel.wrapping_add(1), after_bracket.text.len());

    let Some(comma_rel) = inside.text.find(',') else {
        return Err(Error::diagram_parse_fallback(
            "quadrantChart".to_string(),
            "invalid point coordinate".to_string(),
        ));
    };

    if inside.text[comma_rel.wrapping_add(1)..].contains(',') {
        return Err(Error::diagram_parse_fallback(
            "quadrantChart".to_string(),
            "invalid point coordinate".to_string(),
        ));
    }

    let x_token = inside.subslice(0, comma_rel).trim();
    let y_token = inside.subslice(comma_rel.wrapping_add(1), inside.text.len()).trim();
    let x = parse_unit_interval_token(x_token.text)?;
    let y = parse_unit_interval_token(y_token.text)?;

    let styles = split_style_slices(after);
    Ok(Some(ParsedPoint {
        label,
        class_name,
        #[cfg(feature = "editor-facts")]
        class_marker: _class_marker,
        x,
        y,
        styles: styles.items,
    }))
}

struct KeywordRest<'source> {
    rest: SourceSlice<'source>,
}

#[must_use]
fn parse_keyword_rest_ci<'source>(
    input: SourceSlice<'source>,
    key: &str,
) -> Option<KeywordRest<'source>> {
    let input_2 = input.trim_start();
    let keyword = input_2.text.get(..key.len())?;

    if !keyword.eq_ignore_ascii_case(key) {
        return None;
    }

    Some(KeywordRest {
        rest: input_2.subslice(key.len(), input_2.text.len()).trim_start(),
    })
}

struct ColonDirective<'source> {
    value: SourceSlice<'source>,
}

#[must_use]
fn parse_colon_value_ci<'source>(
    input: SourceSlice<'source>,
    key: &str,
) -> Option<ColonDirective<'source>> {
    let matched = parse_keyword_rest_ci(input, key)?;

    if !matched.rest.text.starts_with(':') {
        return None;
    }

    Some(ColonDirective {
        value: matched.rest.subslice(1, matched.rest.text.len()).trim(),
    })
}

struct QuadrantStatement<'source> {
    source: SourceSlice<'source>,
}

#[must_use]
fn split_semicolons_spanned(line: SourceSlice<'_>) -> Vec<QuadrantStatement<'_>> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut brace_depth = 0usize;
    let mut start = 0usize;
    let mut i = 0usize;

    while i < line.text.len() {
        let ch = {
            let optional_ch = next_char_at(line.text, i);

            match optional_ch {
                Some(matched_ch) => matched_ch,
                ::core::option::Option::None => break,
            }
        };

        if ch == '"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && ch == '{' {
            brace_depth = brace_depth.wrapping_add(1);
        } else if !in_quotes && ch == '}' {
            brace_depth = brace_depth.within_limits_subtract(1);
        } else if !in_quotes && brace_depth == 0 && ch == ';' {
            out.push(QuadrantStatement {
                source: line.subslice(start, i),
            });
            start = i.wrapping_add(1);
        }

        match (ch.len_utf8(), &mut i) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
    }

    out.push(QuadrantStatement {
        source: line.subslice(start, line.text.len()),
    });
    out
}

#[cfg(feature = "editor-facts")]
fn push_quadrant_payload_fact(
    facts: Option<&mut EditorSemanticFacts>,
    text: &str,
    start: usize,
    end: usize,
    detail: &'static str,
    kind: EditorSemanticKind,
) {
    let Some(facts) = facts else {
        return;
    };
    let span = SourceSpan::new(start, end);
    facts.push_expected_syntax(EditorExpectedSyntax::new(
        EditorExpectedSyntaxKind::Payload,
        span,
    ));
    facts.push_symbol(EditorSemanticSymbol::payload(
        text.to_string(),
        Some(detail.to_string()),
        kind,
        span,
        span,
    ));
}

#[cfg(feature = "editor-facts")]
fn push_quadrant_outline_fact(
    facts: Option<&mut EditorSemanticFacts>,
    text: &str,
    start: usize,
    end: usize,
    detail: &'static str,
    kind: EditorSemanticKind,
) {
    let Some(facts) = facts else {
        return;
    };
    let span = SourceSpan::new(start, end);
    facts.push_expected_syntax(EditorExpectedSyntax::new(
        EditorExpectedSyntaxKind::Payload,
        span,
    ));
    facts.push_symbol(EditorSemanticSymbol::outline(
        text.to_string(),
        Some(detail.to_string()),
        kind,
        span,
        span,
    ));
}

struct QuadrantAccDescrBlock {
    text: String,
    #[cfg(feature = "editor-facts")]
    source_start: usize,
}

#[must_use]
fn quadrant_error_at(error: Error, diagram_type: &str, span: SourceSpan) -> Error {
    let message = match error {
        Error::DiagramParse { diagnostic, .. } => diagnostic.message().to_string(),
        error_2 => error_2.to_string(),
    };
    Error::diagram_parse_exact(diagram_type.to_string(), message, span)
}

#[cfg(feature = "editor-facts")]
fn push_quadrant_class_fact(
    facts: Option<&mut EditorSemanticFacts>,
    statement_span: SourceSpan,
    name: SourceSlice<'_>,
) {
    let Some(facts) = facts else {
        return;
    };
    let span = name.span();
    facts.push_directive_prefix("classDef");
    facts.push_expected_syntax(EditorExpectedSyntax::new(
        EditorExpectedSyntaxKind::NodeIdentifier,
        span,
    ));
    facts.push_symbol(EditorSemanticSymbol::class_definition(
        name.text.to_string(),
        Some("quadrant chart class".to_string()),
        EditorSemanticKind::Class,
        statement_span,
        span,
    ));
}

#[cfg(feature = "editor-facts")]
fn push_quadrant_point_facts(
    facts: Option<&mut EditorSemanticFacts>,
    statement_span: SourceSpan,
    point: &ParsedPoint<'_>,
) {
    let Some(facts) = facts else {
        return;
    };
    if !point.label.content.text.is_empty() {
        let span = point.label.content.span();
        facts.push_expected_syntax(EditorExpectedSyntax::new(
            EditorExpectedSyntaxKind::Payload,
            span,
        ));
        facts.push_symbol(EditorSemanticSymbol::outline(
            point.label.value.clone(),
            Some("quadrant chart point".to_string()),
            EditorSemanticKind::Object,
            statement_span,
            span,
        ));
    }

    let Some(class_marker) = point.class_marker else {
        return;
    };
    let class_span = point
        .class_name
        .map(SourceSlice::span)
        .unwrap_or_else(|| SourceSpan::new(class_marker.end, class_marker.end));
    facts.push_expected_syntax(EditorExpectedSyntax::new(
        EditorExpectedSyntaxKind::ClassName,
        class_span,
    ));

    let Some(class_name) = point.class_name else {
        return;
    };
    facts.push_symbol(EditorSemanticSymbol::payload(
        class_name.text.to_string(),
        Some("quadrant chart class".to_string()),
        EditorSemanticKind::Class,
        statement_span,
        class_name.span(),
    ));
}

#[cfg(any(feature = "compat-json", all(test, feature = "presentation")))]
fn construct_quadrant_chart_semantic_source(
    code: &str,
    meta: &SourcePresentationMetadata,
) -> std::result::Result<QuadrantSemanticSource, CombinedSemanticFailure> {
    construct_quadrant_chart_semantic_source_controlled(
        code,
        &meta.diagram_type,
        meta.effective_config.as_config(),
        #[cfg(feature = "editor-facts")]
        EditorFactsDemand::Omit,
        &OperationControl::new(),
    )
    .expect("a private parse control cannot be cancelled")
}

fn construct_quadrant_chart_semantic_source_controlled(
    code: &str,
    diagram_type: &str,
    config: &MermaidConfig,
    #[cfg(feature = "editor-facts")] editor_demand: EditorFactsDemand,
    control: &OperationControl,
) -> OperationControlResult<std::result::Result<QuadrantSemanticSource, CombinedSemanticFailure>> {
    control.checkpoint()?;
    #[cfg(test)]
    QUADRANT_SYNTAX_CONSTRUCTION_COUNT.set(QUADRANT_SYNTAX_CONSTRUCTION_COUNT.get() + 1);

    parse_quadrant_chart_semantic_source(
        code,
        diagram_type,
        config,
        #[cfg(feature = "editor-facts")]
        editor_demand,
        control,
    )
}

fn parse_quadrant_chart_semantic_source(
    code: &str,
    diagram_type: &str,
    config: &MermaidConfig,
    #[cfg(feature = "editor-facts")] editor_demand: EditorFactsDemand,
    control: &OperationControl,
) -> OperationControlResult<std::result::Result<QuadrantSemanticSource, CombinedSemanticFailure>> {
    control.checkpoint()?;
    let mut db = QuadrantDb::default();
    db.clear();
    #[cfg(feature = "editor-facts")]
    let mut editor_facts = match editor_demand {
        EditorFactsDemand::Omit => None,
        EditorFactsDemand::Recovery => Some(EditorSemanticFacts::new()),
        EditorFactsDemand::Capture => {
            #[cfg(test)]
            crate::editor::test_work::record_collection();
            Some(EditorSemanticFacts::new())
        }
    };
    let mut title = None;
    let mut acc_title = None;
    let mut acc_descr = None;
    let mut saw_header = false;
    let mut acc_descr_block: Option<QuadrantAccDescrBlock> = None;
    let mut first_error = None;
    let mut lines = LineCursor::new(code);

    while let Some((segment, line_start)) = lines.next_line() {
        control.checkpoint()?;
        let line = SourceSlice::new(segment, line_start);

        match acc_descr_block.take() {
            Some(mut block) => {
                if let Some(end) = line.text.find('}') {
                    block.text.push_str(&line.text[..end]);
                    let text = block.text.trim().to_string();

                    if !text.is_empty() {
                        #[cfg(feature = "editor-facts")]
                        push_quadrant_payload_fact(
                            editor_facts
                                .as_mut()
                                .reject(|_| !editor_demand.captures_rich()),
                            &text,
                            block.source_start,
                            line.start + end,
                            "quadrant chart accessibility description",
                            EditorSemanticKind::String,
                        );
                    }

                    lines.resume_same_line_at(line.start.wrapping_add(end).wrapping_add(1));
                    acc_descr = Some(text);
                } else {
                    block.text.push_str(line.text);
                    block.text.push('\n');
                    acc_descr_block = Some(block);
                }

                continue;
            },
            ::core::option::Option::None => {},
        }

        let stripped_text = strip_inline_comment(line.text);
        let stripped = line.subslice(0, stripped_text.len());

        if stripped.text.trim().is_empty() {
            continue;
        }

        'over_statement_2: for statement in split_semicolons_spanned(stripped) {
            control.checkpoint()?;
            let statement = statement.source;
            let statement_trimmed = statement.trim();

            if statement_trimmed.text.is_empty() || statement_trimmed.text.starts_with("%%") {
                continue 'over_statement_2;
            }

            let statement_span = statement_trimmed.span();
            let semantic_end = statement_span.end;

            if !saw_header {
                if statement_trimmed.text.eq_ignore_ascii_case("quadrantChart") {
                    saw_header = true;
                    continue 'over_statement_2;
                }

                first_error.get_or_insert_with(|| {
                    Error::diagram_parse_exact(
                        diagram_type.to_string(),
                        "expected quadrantChart",
                        statement_span,
                    )
                });
                continue 'over_statement_2;
            }

            match parse_colon_value_ci(statement_trimmed, "accTitle") {
                Some(directive) => {
                    #[cfg(feature = "editor-facts")]
                    if let Some(facts) = editor_facts
                        .as_mut()
                        .reject(|_| !editor_demand.captures_rich())
                    {
                        facts.push_directive_prefix("accTitle");
                    }
                    #[cfg(feature = "editor-facts")]
                    if editor_demand.captures_rich()
                        && let Ok(value) = parse_text_slice(directive.value)
                    {
                        push_quadrant_payload_fact(
                            editor_facts
                                .as_mut()
                                .reject(|_| !editor_demand.captures_rich()),
                            &value.value,
                            value.content.start,
                            value.content.end(),
                            "quadrant chart accessibility title",
                            EditorSemanticKind::String,
                        );
                    }
                    acc_title = Some(directive.value.text.to_string());
                    continue 'over_statement_2;
                },
                ::core::option::Option::None => {},
            }

            match parse_keyword_rest_ci(statement_trimmed, "accDescr") {
                Some(directive) => {
                    let rest = directive.rest;

                    if rest.text.starts_with('{') {
                        #[cfg(feature = "editor-facts")]
                        if let Some(facts) = editor_facts
                            .as_mut()
                            .reject(|_| !editor_demand.captures_rich())
                        {
                            facts.push_directive_prefix("accDescr");
                        }
                        #[cfg(feature = "editor-facts")]
                        let content_start = rest.start + 1;
                        let after_brace = rest.subslice(1, rest.text.len());

                        if let Some(end) = after_brace.text.find('}') {
                            let content = after_brace.subslice(0, end);
                            let text = content.text.trim().to_string();

                            if !text.is_empty() {
                                #[cfg(feature = "editor-facts")]
                                push_quadrant_payload_fact(
                                    editor_facts
                                        .as_mut()
                                        .reject(|_| !editor_demand.captures_rich()),
                                    &text,
                                    content_start,
                                    content.end(),
                                    "quadrant chart accessibility description",
                                    EditorSemanticKind::String,
                                );
                            }

                            let trailing = after_brace.subslice(::core::primitive::usize::wrapping_add(end, 1), after_brace.text.len()).trim();

                            if !trailing.text.is_empty() {
                                first_error.get_or_insert_with(|| {
                                    Error::diagram_parse_exact(
                                        diagram_type.to_string(),
                                        "expected ';' or newline after accDescr block",
                                        trailing.span(),
                                    )
                                });
                            }

                            acc_descr = Some(text);
                        } else {
                            let mut text = after_brace.text.trim_start().to_string();

                            if !text.is_empty() {
                                text.push('\n');
                            }

                            acc_descr_block = Some(QuadrantAccDescrBlock {
                                text,
                                #[cfg(feature = "editor-facts")]
                                source_start: content_start,
                            });
                        }

                        continue 'over_statement_2;
                    }

                    if rest.text.starts_with(':') {
                        let value = rest.subslice(1, rest.text.len()).trim();
                        #[cfg(feature = "editor-facts")]
                        if let Some(facts) = editor_facts
                            .as_mut()
                            .reject(|_| !editor_demand.captures_rich())
                        {
                            facts.push_directive_prefix("accDescr");
                        }
                        #[cfg(feature = "editor-facts")]
                        if editor_demand.captures_rich()
                            && let Ok(parsed) = parse_text_slice(value)
                        {
                            push_quadrant_payload_fact(
                                editor_facts
                                    .as_mut()
                                    .reject(|_| !editor_demand.captures_rich()),
                                &parsed.value,
                                parsed.content.start,
                                parsed.content.end(),
                                "quadrant chart accessibility description",
                                EditorSemanticKind::String,
                            );
                        }
                        acc_descr = Some(value.text.to_string());
                        continue 'over_statement_2;
                    }
                },
                ::core::option::Option::None => {},
            }

            match parse_keyword_rest_ci(statement_trimmed, "title") {
                Some(directive) => {
                    let value = directive.rest;
                    #[cfg(feature = "editor-facts")]
                    if let Some(facts) = editor_facts
                        .as_mut()
                        .reject(|_| !editor_demand.captures_rich())
                    {
                        facts.push_directive_prefix("title");
                    }
                    #[cfg(feature = "editor-facts")]
                    if editor_demand.captures_rich()
                        && let Ok(parsed) = parse_text_slice(value)
                    {
                        push_quadrant_payload_fact(
                            editor_facts
                                .as_mut()
                                .reject(|_| !editor_demand.captures_rich()),
                            &parsed.value,
                            parsed.content.start,
                            parsed.content.end(),
                            "quadrant chart title",
                            EditorSemanticKind::String,
                        );
                    }
                    title = Some(value.text.to_string());
                    continue 'over_statement_2;
                },
                ::core::option::Option::None => {},
            }

            match parse_keyword_rest_ci(statement_trimmed, "x-axis") {
                Some(directive) => {
                    let axis = match parse_axis_text(directive.rest) {
                        Ok(axis) => axis,
                        Err(error) => {
                            first_error.get_or_insert_with(|| {
                                quadrant_error_at(error, diagram_type, statement_span)
                            });
                            continue 'over_statement_2;
                        }
                    };
                    #[cfg(feature = "editor-facts")]
                    push_quadrant_outline_fact(
                        editor_facts
                            .as_mut()
                            .reject(|_| !editor_demand.captures_rich()),
                        &axis.left.value,
                        axis.left.content.start,
                        axis.left.content.end(),
                        "quadrant chart x-axis",
                        EditorSemanticKind::String,
                    );
                    #[cfg(feature = "editor-facts")]
                    if let Some(right) = &axis.right {
                        push_quadrant_outline_fact(
                            editor_facts
                                .as_mut()
                                .reject(|_| !editor_demand.captures_rich()),
                            &right.value,
                            right.content.start,
                            right.content.end(),
                            "quadrant chart x-axis",
                            EditorSemanticKind::String,
                        );
                    }
                    let mut left = axis.left.value;

                    if axis.operator.is_some() && axis.right.is_none() {
                        left.push_str(" ⟶");
                    }

                    db.set_x_axis_left(&left, config);

                    match axis.right {
                        Some(right) => {
                            db.set_x_axis_right(&right.value, config);
                        },
                        ::core::option::Option::None => {},
                    }

                    continue 'over_statement_2;
                },
                ::core::option::Option::None => {},
            }

            match parse_keyword_rest_ci(statement_trimmed, "y-axis") {
                Some(directive) => {
                    let axis = match parse_axis_text(directive.rest) {
                        Ok(axis) => axis,
                        Err(error) => {
                            first_error.get_or_insert_with(|| {
                                quadrant_error_at(error, diagram_type, statement_span)
                            });
                            continue 'over_statement_2;
                        }
                    };
                    #[cfg(feature = "editor-facts")]
                    push_quadrant_outline_fact(
                        editor_facts
                            .as_mut()
                            .reject(|_| !editor_demand.captures_rich()),
                        &axis.left.value,
                        axis.left.content.start,
                        axis.left.content.end(),
                        "quadrant chart y-axis",
                        EditorSemanticKind::String,
                    );
                    #[cfg(feature = "editor-facts")]
                    if let Some(top) = &axis.right {
                        push_quadrant_outline_fact(
                            editor_facts
                                .as_mut()
                                .reject(|_| !editor_demand.captures_rich()),
                            &top.value,
                            top.content.start,
                            top.content.end(),
                            "quadrant chart y-axis",
                            EditorSemanticKind::String,
                        );
                    }
                    let mut bottom = axis.left.value;

                    if axis.operator.is_some() && axis.right.is_none() {
                        bottom.push_str(" ⟶");
                    }

                    db.set_y_axis_bottom(&bottom, config);

                    match axis.right {
                        Some(top) => {
                            db.set_y_axis_top(&top.value, config);
                        },
                        ::core::option::Option::None => {},
                    }

                    continue 'over_statement_2;
                },
                ::core::option::Option::None => {},
            }

            let mut matched_quadrant = false;

            'inner_for_3: for (index, keyword) in [
                (1u8, "quadrant-1"),
                (2, "quadrant-2"),
                (3, "quadrant-3"),
                (4, "quadrant-4"),
            ] {
                let directive = {
                    let optional_directive = parse_keyword_rest_ci(statement_trimmed, keyword);

                    match optional_directive {
                        Some(matched_directive) => matched_directive,
                        ::core::option::Option::None => continue 'inner_for_3,
                    }
                };

                let text = match parse_text_slice(directive.rest) {
                    Ok(text) => text,
                    Err(error) => {
                        first_error.get_or_insert_with(|| {
                            quadrant_error_at(error, diagram_type, statement_span)
                        });
                        matched_quadrant = true;
                        break 'inner_for_3;
                    }
                };
                #[cfg(feature = "editor-facts")]
                push_quadrant_outline_fact(
                    editor_facts
                        .as_mut()
                        .reject(|_| !editor_demand.captures_rich()),
                    &text.value,
                    text.content.start,
                    text.content.end(),
                    "quadrant chart quadrant",
                    EditorSemanticKind::String,
                );
                db.set_quadrant_text(index, &text.value, config);
                matched_quadrant = true;
                break 'inner_for_3;
            }

            if matched_quadrant {
                continue 'over_statement_2;
            }

            match parse_keyword_rest_ci(statement_trimmed, "classDef") {
                Some(directive) => {
                    let rest = directive.rest;
                    let name_end = rest
                        .text
                        .char_indices()
                        .find_map(|(index, ch)| ch.is_whitespace().then_some(index))
                        .unwrap_or(rest.text.len());
                    let name = rest.subslice(0, name_end).trim();

                    if name.text.is_empty() {
                        first_error.get_or_insert_with(|| {
                            Error::diagram_parse_insertion_point(
                                diagram_type.to_string(),
                                "expected classDef name",
                                semantic_end,
                            )
                        });
                        continue 'over_statement_2;
                    }

                    let style_text = rest.subslice(name_end, rest.text.len()).trim();
                    let styles = split_style_slices(style_text);
                    #[cfg(feature = "editor-facts")]
                    push_quadrant_class_fact(
                        editor_facts
                            .as_mut()
                            .reject(|_| !editor_demand.captures_rich()),
                        statement_span,
                        name,
                    );
                    let style_values = styles
                        .items
                        .iter()
                        .map(|style| style.text.to_string())
                        .collect::<Vec<_>>();

                    match db.add_class(name.text, &style_values) {
                        Err(error) => {
                            first_error.get_or_insert_with(|| {
                                quadrant_error_at(error, diagram_type, statement_span)
                            });
                        },
                        ::core::result::Result::Ok(_) => {},
                    }

                    continue 'over_statement_2;
                },
                ::core::option::Option::None => {},
            }

            match parse_point_statement(statement_trimmed) {
                Ok(Some(point)) => {
                    #[cfg(feature = "editor-facts")]
                    push_quadrant_point_facts(
                        editor_facts
                            .as_mut()
                            .reject(|_| !editor_demand.captures_rich()),
                        statement_span,
                        &point,
                    );
                    let class_name = point.class_name.map(|class| class.text.to_string());
                    let styles = point
                        .styles
                        .iter()
                        .map(|style| style.text.to_string())
                        .collect::<Vec<_>>();

                    match db.add_point(
                            &point.label.value,
                            class_name,
                            point.x,
                            point.y,
                            &styles,
                            config,
                        ) {
                        Err(error) => {
                            first_error.get_or_insert_with(|| {
                                quadrant_error_at(error, diagram_type, statement_span)
                            });
                        },
                        ::core::result::Result::Ok(_) => {},
                    }

                    continue 'over_statement_2;
                }
                Ok(None) => {}
                Err(error) => {
                    first_error.get_or_insert_with(|| {
                        quadrant_error_at(error, diagram_type, statement_span)
                    });
                    continue 'over_statement_2;
                }
            }

            first_error.get_or_insert_with(|| {
                Error::diagram_parse_exact(
                    diagram_type.to_string(),
                    format!("Unrecognized statement: {}", statement_trimmed.text),
                    statement_span,
                )
            });
        }
    }

    match acc_descr_block {
        Some(block) => {
            let text = block.text.trim().to_string();

            if !text.is_empty() {
                #[cfg(feature = "editor-facts")]
                push_quadrant_payload_fact(
                    editor_facts
                        .as_mut()
                        .reject(|_| !editor_demand.captures_rich()),
                    &text,
                    block.source_start,
                    code.len(),
                    "quadrant chart accessibility description",
                    EditorSemanticKind::String,
                );
            }

            first_error.get_or_insert_with(|| {
                Error::diagram_parse_insertion_point(
                    diagram_type.to_string(),
                    "unterminated accDescr block",
                    code.len(),
                )
            });
        },
        ::core::option::Option::None => {},
    }

    if !saw_header {
        first_error.get_or_insert_with(|| {
            Error::diagram_parse_insertion_point(
                diagram_type.to_string(),
                "expected quadrantChart",
                code.len(),
            )
        });
    }

    match first_error {
        Some(error) => {
            return Ok(Err(CombinedSemanticFailure::parser_recovery(
                #[cfg(feature = "editor-facts")]
                "quadrant chart",
                error,
                #[cfg(feature = "editor-facts")]
                editor_facts,
            )));
        },
        ::core::option::Option::None => {},
    }

    control.checkpoint()?;
    Ok(Ok(QuadrantSemanticSource {
        model: QuadrantChartDiagramModel {
            title,
            acc_title,
            acc_descr,
            quadrants: QuadrantChartQuadrantsModel {
                quadrant1_text: db.quadrant1_text,
                quadrant2_text: db.quadrant2_text,
                quadrant3_text: db.quadrant3_text,
                quadrant4_text: db.quadrant4_text,
            },
            axes: QuadrantChartAxesModel {
                x_axis_left_text: db.x_axis_left_text,
                x_axis_right_text: db.x_axis_right_text,
                y_axis_bottom_text: db.y_axis_bottom_text,
                y_axis_top_text: db.y_axis_top_text,
            },
            points: db.points,
            classes: db.classes.into_iter().collect(),
        },
        #[cfg(feature = "editor-facts")]
        editor_facts,
    }))
}

#[cfg(feature = "compat-json")]
pub(crate) fn parse_quadrant_chart(code: &str, meta: &SourcePresentationMetadata) -> Result<Value> {
    let source = construct_quadrant_chart_semantic_source(code, meta)
        .map_err(CombinedSemanticFailure::into_error)?;
    render_model_to_compat_json(&source.model, meta)
}

#[cfg(feature = "compat-json")]
#[cfg(feature = "editor-facts")]
pub(crate) fn parse_quadrant_chart_json_and_editor_facts(
    code: &str,
    meta: &SourcePresentationMetadata,
    control: &OperationControl,
) -> OperationControlResult<crate::family::CombinedSemanticParse> {
    let construction = construct_quadrant_chart_semantic_source_controlled(
        code,
        &meta.diagram_type,
        meta.effective_config.as_config(),
        EditorFactsDemand::Capture,
        control,
    )?;
    Ok(crate::family::CombinedSemanticParse::from_construction(
        construction,
        |QuadrantSemanticSource {
             model,
             editor_facts,
         }| {
            (
                render_model_to_compat_json(&model, meta),
                editor_facts.unwrap_or_default(),
            )
        },
        CombinedSemanticFailure::into_parts,
    ))
}

#[cfg(feature = "compat-json")]
pub(crate) fn render_model_to_compat_json(
    model: &QuadrantChartDiagramModel,
    meta: &SourcePresentationMetadata,
) -> Result<Value> {
    merman_model::families::quadrant_chart::compat::project(model, &meta.compat_json_metadata())
        .map_err(crate::Error::from)
}

#[cfg(all(test, feature = "presentation"))]
pub(crate) fn parse_quadrant_chart_model_for_render(
    code: &str,
    meta: &SourcePresentationMetadata,
) -> Result<QuadrantChartDiagramModel> {
    construct_quadrant_chart_semantic_source(code, meta)
        .map(|source| source.model)
        .map_err(CombinedSemanticFailure::into_error)
}

#[cfg(feature = "presentation")]
pub(crate) fn parse_quadrant_chart_model_for_render_controlled(
    code: &str,
    meta: &SourcePresentationMetadata,
    control: &OperationControl,
) -> OperationControlResult<Result<QuadrantChartDiagramModel>> {
    let construction = construct_quadrant_chart_semantic_source_controlled(
        code,
        &meta.diagram_type,
        meta.effective_config.as_config(),
        #[cfg(feature = "editor-facts")]
        EditorFactsDemand::Omit,
        control,
    )?;

    match construction {
        Ok(source) => Ok(Ok(source.model)),
        Err(failure) => Ok(Err(failure.into_error())),
    }
}

pub(crate) fn parse_quadrant_chart_semantic_model_controlled(
    code: &str,
    metadata: &crate::SemanticMetadata,
    #[cfg(feature = "editor-facts")] editor_demand: EditorFactsDemand,
    control: &OperationControl,
) -> OperationControlResult<crate::family::SemanticConstruction<QuadrantChartDiagramModel>> {
    let construction = construct_quadrant_chart_semantic_source_controlled(
        code,
        &metadata.diagram_type,
        &metadata.semantic_config,
        #[cfg(feature = "editor-facts")]
        editor_demand,
        control,
    )?;
    Ok(match construction {
        Ok(source) => {
            #[cfg(feature = "editor-facts")]
            let editor_facts = source.editor_facts;
            let mut model = source.model;
            sanitize_common_db_fields(&mut model, &metadata.semantic_config);
            crate::family::SemanticConstruction {
                model: Ok(model),
                #[cfg(feature = "editor-facts")]
                editor_facts,
            }
        }
        Err(failure) => {
            #[cfg(feature = "editor-facts")]
            {
                match editor_demand {
                    EditorFactsDemand::Capture | EditorFactsDemand::Recovery => {
                        let (error, facts) = failure.into_parts();
                        crate::family::SemanticConstruction {
                            model: Err(error),
                            editor_facts: Some(facts),
                        }
                    }
                    EditorFactsDemand::Omit => crate::family::SemanticConstruction {
                        model: Err(failure.into_error()),
                        editor_facts: None,
                    },
                }
            }

            #[cfg(not(feature = "editor-facts"))]
            {
                crate::family::SemanticConstruction {
                    model: Err(failure.into_error()),
                }
            }
        }
    })
}

#[cfg(all(test, feature = "compat-json"))]
mod tests {
    use console_core_iteration::reject::*;
    use super::*;
    use crate::generated;
    #[cfg(feature = "editor-facts")]
    use crate::{EditorSemanticCompleteness, EditorSemanticDiagnosticKind, EditorSemanticRole};
    use crate::{MermaidEngine, ParseOptions, RenderSemanticModel};
    use futures::executor::block_on;

    fn parse(text: &str) -> crate::ManagedSemanticJson {
        let engine = MermaidEngine::new();
        block_on(engine.parse_diagram(text, ParseOptions::default()))
            .unwrap()
            .unwrap()
            .model
    }

    fn parse_err(text: &str) -> String {
        let engine = MermaidEngine::new();
        match block_on(engine.parse_diagram(text, ParseOptions::default())).unwrap_err() {
            Error::DiagramParse { diagnostic, .. } => diagnostic.message().to_string(),
            other => other.to_string(),
        }
    }

    fn axes(model: &Value) -> &Value {
        &model["axes"]
    }

    fn quadrants(model: &Value) -> &Value {
        &model["quadrants"]
    }

    fn points(model: &Value) -> Vec<Value> {
        model["points"].as_array().cloned().unwrap_or_default()
    }

    #[test]
    fn errors_without_header() {
        let meta = SourcePresentationMetadata {
            diagram_type: "quadrantChart".to_string(),
            config: MermaidConfig::default(),
            effective_config: generated::default_presentation_config(),
            title: None,
        };
        let err = parse_quadrant_chart("quadrant-1 do\n", &meta)
            .unwrap_err()
            .to_string();
        assert!(err.contains("expected quadrantChart"));
    }

    #[test]
    fn header_only_is_allowed() {
        let model = parse("quadrantChart\n");
        assert_eq!(model["type"].as_str().unwrap(), "quadrantChart");
        assert!(model["title"].is_null());
    }

    #[test]
    fn parses_x_axis_text_and_missing_right_side() {
        let model = parse("quadrantChart\nx-axis urgent --> not urgent\n");
        assert_eq!(axes(&model)["xAxisLeftText"].as_str().unwrap(), "urgent");
        assert_eq!(
            axes(&model)["xAxisRightText"].as_str().unwrap(),
            "not urgent"
        );

        let model = parse("quadrantChart\nx-AxIs \"Urgent(* +=[?\"  --> \n");
        assert_eq!(
            axes(&model)["xAxisLeftText"].as_str().unwrap(),
            "Urgent(* +=[? ⟶"
        );
        assert_eq!(axes(&model)["xAxisRightText"].as_str().unwrap(), "");
    }

    #[test]
    fn parses_y_axis_text_and_missing_top_side() {
        let model = parse("quadrantChart\ny-axis urgent --> not urgent\n");
        assert_eq!(axes(&model)["yAxisBottomText"].as_str().unwrap(), "urgent");
        assert_eq!(axes(&model)["yAxisTopText"].as_str().unwrap(), "not urgent");

        let model = parse("quadrantChart\ny-AxIs \"Urgent(* +=[?\"  --> \n");
        assert_eq!(
            axes(&model)["yAxisBottomText"].as_str().unwrap(),
            "Urgent(* +=[? ⟶"
        );
        assert_eq!(axes(&model)["yAxisTopText"].as_str().unwrap(), "");
    }

    #[test]
    fn parses_quadrant_text_and_title() {
        let model = parse("quadrantChart\nquadrant-1 Plan\nquadrant-2 \"Do(* +=[?\"\n");
        assert_eq!(quadrants(&model)["quadrant1Text"].as_str().unwrap(), "Plan");
        assert_eq!(
            quadrants(&model)["quadrant2Text"].as_str().unwrap(),
            "Do(* +=[?"
        );

        let model = parse("quadrantChart\ntitle \"this is title (* +=[?\"\n");
        assert_eq!(
            model["title"].as_str().unwrap(),
            "\"this is title (* +=[?\""
        );
    }

    #[test]
    fn parses_points_and_validates_coordinate_range() {
        let model = parse("quadrantChart\npoint1: [0.1, 0.4]\n");
        let pts = points(&model);
        assert_eq!(pts.len(), 1);
        assert_eq!(pts[0]["text"].as_str().unwrap(), "point1");
        assert_eq!(pts[0]["x"].as_f64().unwrap(), 0.1);
        assert_eq!(pts[0]["y"].as_f64().unwrap(), 0.4);

        let model = parse("quadrantChart\n\"Point1 : (* +=[?\": [1, 0]\n");
        let pts = points(&model);
        assert_eq!(pts[0]["text"].as_str().unwrap(), "Point1 : (* +=[?");
        assert_eq!(pts[0]["x"].as_f64().unwrap(), 1.0);
        assert_eq!(pts[0]["y"].as_f64().unwrap(), 0.0);

        let err = parse_err("quadrantChart\nPoint1 : [1.2, 0.4]\n");
        assert!(err.contains("invalid point coordinate"));

        let err = parse_err("quadrantChart\nPoint1 : [0.2, 0.4, 0.6]\n");
        assert!(err.contains("invalid point coordinate"));
    }

    #[test]
    fn parses_point_styles_and_classes() {
        let model = parse(
            "quadrantChart\nclassDef class1 color: #109060, radius : 10, stroke-color: #310085, stroke-width: 10px\nPoint A:::class1: [0.9, 0.0]\n",
        );
        let classes = model["classes"].as_object().unwrap();
        let class1 = classes.get("class1").unwrap();
        assert_eq!(class1["color"].as_str().unwrap(), "#109060");
        assert_eq!(class1["radius"].as_i64().unwrap(), 10);
        assert_eq!(class1["strokeColor"].as_str().unwrap(), "#310085");
        assert_eq!(class1["strokeWidth"].as_str().unwrap(), "10px");

        let pts = points(&model);
        assert_eq!(pts.len(), 1);
        assert_eq!(pts[0]["className"].as_str().unwrap(), "class1");

        let model = parse(
            "quadrantChart\nIncorta: [0.20, 0.30] radius: 10 ,color: #ff0000 ,stroke-color: #ff00ff ,stroke-width: 10px\n",
        );
        let pts = points(&model);
        let styles = &pts[0]["styles"];
        assert_eq!(styles["radius"].as_i64().unwrap(), 10);
        assert_eq!(styles["color"].as_str().unwrap(), "#ff0000");
        assert_eq!(styles["strokeColor"].as_str().unwrap(), "#ff00ff");
        assert_eq!(styles["strokeWidth"].as_str().unwrap(), "10px");
    }

    #[test]
    #[cfg(feature = "editor-facts")]
    fn quadrant_class_definitions_and_uses_have_typed_roles() {
        let text = concat!(
            "quadrantChart\n",
            "classDef priority color: #109060\n",
            "Project A:::priority: [0.2, 0.8]\n",
        );
        let facts = MermaidEngine::new()
            .parse_editor_semantic_facts_with_type_sync("quadrantChart", text)
            .unwrap()
            .expect("quadrant editor facts");

        let class_definition = facts
            .symbols
            .iter()
            .find(|symbol| {
                symbol.name == "priority" && symbol.role == EditorSemanticRole::ClassDefinition
            })
            .expect("quadrant class definition");
        assert_eq!(class_definition.kind, EditorSemanticKind::Class);
        assert!(class_definition.role.contributes_completion());
        assert!(class_definition.role.contributes_outline());
        assert!(!class_definition.role.contributes_references());

        let class_use = facts
            .symbols
            .iter()
            .find(|symbol| symbol.name == "priority" && symbol.role == EditorSemanticRole::Payload)
            .expect("quadrant class use");
        assert_eq!(class_use.kind, EditorSemanticKind::Class);
        assert!(!class_use.role.contributes_completion());
        assert!(!class_use.role.contributes_outline());
        assert!(!class_use.role.contributes_references());

        let class_names = facts
            .symbols
            .iter()
            .reject(|symbol| symbol.role != EditorSemanticRole::ClassDefinition)
            .map(|symbol| symbol.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(class_names, vec!["priority"]);

        let node_ids = facts
            .symbols
            .iter()
            .reject(|symbol| symbol.role != EditorSemanticRole::Entity)
            .map(|symbol| symbol.name.as_str())
            .collect::<Vec<_>>();
        assert!(
            !node_ids.contains(&"priority"),
            "class names must not enter node-id completion"
        );

        let outline_names = facts
            .symbols
            .iter()
            .reject(|symbol| !symbol.role.contributes_outline())
            .map(|symbol| symbol.name.as_str())
            .collect::<Vec<_>>();
        assert!(outline_names.contains(&"priority"));
        assert!(outline_names.contains(&"Project A"));
        assert_eq!(
            outline_names
                .iter()
                .reject(|name| **name != "priority")
                .count(),
            1,
            "class use must not create a second outline entry"
        );
    }

    #[test]
    fn parses_whole_chart_example() {
        let model = parse(
            "quadrantChart\n\
title Analytics and Business Intelligence Platforms\n\
x-axis \"Completeness of Vision ?\" --> \"x-axis-2\"\n\
y-axis Ability to Execute --> \"y-axis-2\"\n\
quadrant-1 Leaders\n\
quadrant-2 Challengers\n\
quadrant-3 Niche\n\
quadrant-4 Visionaries\n\
Microsoft: [0.75, 0.75]\n\
Salesforce: [0.55, 0.60]\n\
IBM: [0.51, 0.40]\n\
Incorta: [0.20, 0.30]\n",
        );
        assert_eq!(
            axes(&model)["xAxisLeftText"].as_str().unwrap(),
            "Completeness of Vision ?"
        );
        assert_eq!(axes(&model)["xAxisRightText"].as_str().unwrap(), "x-axis-2");
        assert_eq!(
            axes(&model)["yAxisBottomText"].as_str().unwrap(),
            "Ability to Execute"
        );
        assert_eq!(axes(&model)["yAxisTopText"].as_str().unwrap(), "y-axis-2");
        assert_eq!(
            quadrants(&model)["quadrant1Text"].as_str().unwrap(),
            "Leaders"
        );
        assert_eq!(
            quadrants(&model)["quadrant4Text"].as_str().unwrap(),
            "Visionaries"
        );
        assert_eq!(points(&model).len(), 4);
    }

    #[test]
    fn parse_quadrant_chart_render_model_uses_typed_variant_without_changing_json_parse() {
        let engine = MermaidEngine::new();
        let input = r##"
quadrantChart
title Typed Quadrant
accTitle: Quadrant accTitle
accDescr: Quadrant accDescription
x-axis Low --> High
y-axis Bottom --> Top
quadrant-1 Expand
quadrant-2 Maintain
quadrant-3 Evaluate
quadrant-4 Retire
classDef priority color: #109060, radius : 10, stroke-color: #310085, stroke-width: 10px
Project A:::priority : [0.2, 0.8]
"##;

        let parsed = engine
            .parse_diagram_for_render_model_sync(input, ParseOptions::strict())
            .unwrap()
            .unwrap();

        assert_eq!(parsed.metadata().diagram_type, "quadrantChart");
        match parsed.model() {
            RenderSemanticModel::QuadrantChart(model) => {
                assert_eq!(model.title.as_deref(), Some("Typed Quadrant"));
                assert_eq!(model.acc_title.as_deref(), Some("Quadrant accTitle"));
                assert_eq!(model.acc_descr.as_deref(), Some("Quadrant accDescription"));
                assert_eq!(model.axes.x_axis_left_text, "Low");
                assert_eq!(model.axes.x_axis_right_text, "High");
                assert_eq!(model.quadrants.quadrant1_text, "Expand");
                assert_eq!(model.points.len(), 1);
                assert_eq!(model.points[0].text, "Project A");
                assert_eq!(model.points[0].class_name.as_deref(), Some("priority"));
                assert_eq!(model.classes["priority"].radius, Some(10));
            }
            other => panic!("quadrantChart render parse should return typed model, got {other:?}"),
        }

        let parsed_json = engine
            .parse_diagram_sync(input, ParseOptions::strict())
            .unwrap()
            .unwrap();
        assert_eq!(parsed_json.model["type"], json!("quadrantChart"));
        assert_eq!(parsed_json.model["title"], json!("Typed Quadrant"));
        assert_eq!(parsed_json.model["accTitle"], json!("Quadrant accTitle"));
        assert_eq!(parsed_json.model["axes"]["xAxisLeftText"], json!("Low"));
        assert_eq!(
            parsed_json.model["quadrants"]["quadrant1Text"],
            json!("Expand")
        );
        assert_eq!(parsed_json.model["points"][0]["text"], json!("Project A"));
        assert_eq!(
            parsed_json.model["classes"]["priority"]["radius"],
            json!(10)
        );
        assert!(parsed_json.model.get("config").is_some());
    }

    #[test]
    fn parse_styles_matches_quadrantdb_spec() {
        let styles = vec![
            "radius: 10".to_string(),
            "color: #ff0000".to_string(),
            "stroke-color: #ff00ff".to_string(),
            "stroke-width: 10px".to_string(),
        ];
        let obj = parse_styles(&styles).unwrap();
        assert_eq!(obj.radius, Some(10));
        assert_eq!(obj.color.as_deref(), Some("#ff0000"));
        assert_eq!(obj.stroke_color.as_deref(), Some("#ff00ff"));
        assert_eq!(obj.stroke_width.as_deref(), Some("10px"));

        let err = parse_styles(&["test_name: value".to_string()])
            .unwrap_err()
            .to_string();
        assert!(err.contains("style named test_name is not supported."));

        let obj = parse_styles(&[]).unwrap();
        assert_eq!(obj.radius, None);
        assert!(obj.color.is_none());

        let err = parse_styles(&["radius: f".to_string()])
            .unwrap_err()
            .to_string();
        assert!(err.contains("value for radius f is invalid, please use a valid number"));
    }

    #[test]
    fn entrypoints_and_combined_projection_construct_once() {
        let engine = MermaidEngine::new();
        let text = concat!(
            "quadrantChart\n",
            "title Delivery portfolio\n",
            "accTitle: Portfolio\n",
            "x-axis Low --> High\n",
            "y-axis Bottom --> Top\n",
            "quadrant-1 Invest\n",
            "classDef priority color: #109060, radius: 10\n",
            "Project A:::priority: [0.2, 0.8]\n",
        );
        let parsed = engine
            .parse_diagram_sync(text, ParseOptions::strict())
            .expect("standalone Quadrant JSON parse succeeds")
            .expect("standalone Quadrant JSON parse returns a diagram");
        reset_quadrant_syntax_construction_count();
        parse_quadrant_chart(
            text,
            &crate::diagrams::source_metadata_for_test(&parsed.meta),
        )
        .expect("Quadrant JSON projection succeeds");
        assert_eq!(quadrant_syntax_construction_count(), 1);

        reset_quadrant_syntax_construction_count();
        let typed = parse_quadrant_chart_model_for_render(
            text,
            &crate::diagrams::source_metadata_for_test(&parsed.meta),
        )
        .expect("Quadrant typed projection succeeds");
        assert_eq!(quadrant_syntax_construction_count(), 1);

        reset_quadrant_syntax_construction_count();
        #[cfg(feature = "editor-facts")]
        let (combined_json, combined_editor) =
            crate::family::test_support::into_result(parse_quadrant_chart_json_and_editor_facts(
                text,
                &crate::diagrams::source_metadata_for_test(&parsed.meta),
                &OperationControl::new(),
            ))
            .expect("Quadrant combined projection succeeds");
        #[cfg(not(feature = "editor-facts"))]
        let combined_json = parse_quadrant_chart(
            text,
            &crate::diagrams::source_metadata_for_test(&parsed.meta),
        )
        .unwrap();
        assert_eq!(quadrant_syntax_construction_count(), 1);
        assert_eq!(combined_json, parsed.model);
        #[cfg(feature = "editor-facts")]
        assert!(!combined_editor.symbols.is_empty());
        assert_eq!(
            merman_model::families::quadrant_chart::compat::project(
                &typed,
                &merman_model::presentation::compat::CompatJsonMetadata::from(&parsed.meta)
            )
            .unwrap(),
            combined_json
        );
        assert_eq!(combined_json["type"], json!("quadrantChart"));
        assert!(combined_json["config"].is_object());
        assert_eq!(combined_json["accDescr"], Value::Null);

        let typed = serde_json::to_value(typed).expect("Quadrant typed model serializes");
        for field in [
            "title",
            "accTitle",
            "accDescr",
            "quadrants",
            "axes",
            "points",
            "classes",
        ] {
            assert_eq!(typed[field], combined_json[field], "Quadrant {field} drift");
        }
    }

    #[test]
    fn quoted_semicolons_and_inline_acc_descr_block_share_statement_scanner() {
        let engine = MermaidEngine::new();
        let text = concat!(
            "quadrantChart\n",
            "title \"Plan; Execute\"; accDescr {first %% literal; second}; quadrant-1 \"Build; Learn\"\n",
            "\"Point; A\": [0.2, 0.8]\n",
        );
        let parsed = engine
            .parse_diagram_sync(text, ParseOptions::strict())
            .expect("quoted semicolons parse")
            .expect("quadrant model");
        #[cfg(feature = "editor-facts")]
        let facts = crate::family::test_support::editor_facts_from_frozen(
            parse_quadrant_chart_json_and_editor_facts,
            text,
            &parsed.meta,
        );

        assert_eq!(parsed.model["title"], json!("\"Plan; Execute\""));
        assert_eq!(parsed.model["accDescr"], json!("first %% literal; second"));
        assert_eq!(
            parsed.model["quadrants"]["quadrant1Text"],
            json!("Build; Learn")
        );
        assert_eq!(parsed.model["points"][0]["text"], json!("Point; A"));
        #[cfg(feature = "editor-facts")]
        for expected in [
            "Plan; Execute",
            "first %% literal; second",
            "Build; Learn",
            "Point; A",
        ] {
            assert!(
                facts.symbols.iter().any(|symbol| symbol.name == expected),
                "missing source-backed fact for {expected}"
            );
        }
    }

    #[test]
    fn multiline_acc_descr_preserves_original_source_span() {
        let engine = MermaidEngine::new();
        let text = concat!(
            "quadrantChart\n",
            "accDescr {\n",
            "  First line\n",
            "  Second line\n",
            "}\n",
        );
        let parsed = engine
            .parse_diagram_sync(text, ParseOptions::strict())
            .expect("multiline accDescr parses")
            .expect("quadrant model");
        assert_eq!(parsed.model["accDescr"], json!("First line\nSecond line"));
        #[cfg(feature = "editor-facts")]
        {
            let facts = crate::family::test_support::editor_facts_from_frozen(
                parse_quadrant_chart_json_and_editor_facts,
                text,
                &parsed.meta,
            );
            let description = facts
                .symbols
                .iter()
                .find(|symbol| {
                    symbol.detail.as_deref() == Some("quadrant chart accessibility description")
                })
                .expect("multiline accessibility description fact");
            let content_start = text.find('{').expect("opening brace") + 1;
            let content_end = text.rfind('}').expect("closing brace");

            assert_eq!(
                description.selection,
                SourceSpan::new(content_start, content_end)
            );
        }
    }

    #[test]
    #[cfg(feature = "editor-facts")]
    fn malformed_point_recovers_prior_parser_facts() {
        let engine = MermaidEngine::new();
        let text = "quadrantChart\nx-axis Low --> High\nBroken: [1.2, 0.4]\n";
        let statement_start = text.find("Broken").expect("malformed statement");
        let statement_end = statement_start + "Broken: [1.2, 0.4]".len();
        reset_quadrant_syntax_construction_count();
        let facts = engine
            .parse_editor_semantic_facts_with_type_sync("quadrantChart", text)
            .expect("quadrant editor recovery succeeds")
            .expect("quadrant editor facts are available");

        assert_eq!(quadrant_syntax_construction_count(), 1);
        assert_eq!(facts.completeness, EditorSemanticCompleteness::Recovered);
        assert!(
            facts.symbols.iter().any(|symbol| {
                symbol.name == "Low" && symbol.role == EditorSemanticRole::Outline
            })
        );
        assert!(facts.diagnostics.iter().any(|diagnostic| {
            diagnostic.kind == EditorSemanticDiagnosticKind::ParserRecovery
                && diagnostic.span == Some(SourceSpan::new(statement_start, statement_end))
        }));
    }

    #[test]
    fn eof_rejects_unterminated_multiline_acc_descr_like_pinned_jison() {
        let text = "quadrantChart\naccDescr {\npartial description\n";

        reset_quadrant_syntax_construction_count();
        #[cfg(feature = "editor-facts")]
        let snapshot = MermaidEngine::new()
            .parse_diagram_snapshot_with_type_sync("quadrantChart", text)
            .expect("Quadrant snapshot operation")
            .expect("Quadrant snapshot");
        #[cfg(not(feature = "editor-facts"))]
        assert!(
            MermaidEngine::new()
                .parse_diagram_sync(text, ParseOptions::strict())
                .is_err()
        );
        assert_eq!(quadrant_syntax_construction_count(), 1);
        #[cfg(feature = "editor-facts")]
        {
            assert!(matches!(
                snapshot.outcome(),
                crate::DiagramParseOutcome::Failed(_)
            ));
            let crate::ParsedEditorFacts::Available(facts) = snapshot.editor_facts() else {
                panic!("Quadrant recovery facts");
            };
            assert_eq!(facts.completeness, EditorSemanticCompleteness::Recovered);
            assert!(!facts.diagnostics.is_empty());
            assert!(facts.symbols.iter().any(|symbol| {
                symbol.name == "partial description" && symbol.role == EditorSemanticRole::Payload
            }));
        }
    }
}

#[cfg(test)]
mod semantic_tests {
    use super::*;

    fn metadata() -> crate::SemanticMetadata {
        crate::SemanticMetadata {
            diagram_type: "quadrantChart".to_string(),
            config: crate::MermaidConfig::empty_object(),
            semantic_config: crate::MermaidConfig::from_value(serde_json::json!({
                "securityLevel": "strict",
                "htmlLabels": true,
                "dompurifyConfig": { "FORBID_TAGS": ["b"] }
            })),
            title: None,
        }
    }

    #[test]
    fn semantic_points_are_authored_domain_coordinates_without_editor_work() {
        let source = concat!(
            "quadrantChart\n",
            "title Priorities\n",
            "x-axis Low --> High\n",
            "quadrant-1 Plan\n",
            "classDef priority radius:10,color:#ff0000\n",
            "<b>Idea</b>:::priority: [0.25, 0.75]\n",
        );
        reset_quadrant_syntax_construction_count();
        #[cfg(feature = "editor-facts")]
        crate::editor::test_work::reset();
        let model = parse_quadrant_chart_semantic_model_controlled(
            source,
            &metadata(),
            #[cfg(feature = "editor-facts")]
            EditorFactsDemand::Omit,
            &OperationControl::new(),
        )
        .unwrap()
        .model
        .unwrap();

        assert_eq!(model.title.as_deref(), Some("Priorities"));
        assert_eq!(model.axes.x_axis_left_text, "Low");
        assert_eq!(model.axes.x_axis_right_text, "High");
        assert_eq!(model.quadrants.quadrant1_text, "Plan");
        assert_eq!(model.points.len(), 1);
        assert_eq!(model.points[0].text, "Idea");
        assert_eq!((model.points[0].x, model.points[0].y), (0.25, 0.75));
        assert_eq!(model.points[0].class_name.as_deref(), Some("priority"));
        assert_eq!(model.classes["priority"].radius, Some(10));
        assert_eq!(quadrant_syntax_construction_count(), 1);
        #[cfg(feature = "editor-facts")]
        assert_eq!(
            crate::editor::test_work::read(),
            crate::editor::test_work::Counts::default()
        );
    }

    #[test]
    fn semantic_coordinate_errors_preserve_exact_spans_without_editor_work() {
        let source = "quadrantChart\r\n  Broken: [1.2, 0.4]\r\n";
        let start = source.find("Broken").unwrap();
        #[cfg(feature = "editor-facts")]
        crate::editor::test_work::reset();
        let error = parse_quadrant_chart_semantic_model_controlled(
            source,
            &metadata(),
            #[cfg(feature = "editor-facts")]
            EditorFactsDemand::Omit,
            &OperationControl::new(),
        )
        .unwrap()
        .model
        .unwrap_err();
        let Error::DiagramParse { diagnostic, .. } = error else {
            panic!("expected a quadrant parse error");
        };
        assert!(diagnostic.message().contains("invalid point coordinate"));
        assert_eq!(
            diagnostic.span(),
            Some(SourceSpan::new(start, start + "Broken: [1.2, 0.4]".len()))
        );
        assert_eq!(
            diagnostic.span_kind(),
            crate::ParseDiagnosticSpanKind::Exact
        );
        #[cfg(feature = "editor-facts")]
        assert_eq!(
            crate::editor::test_work::read(),
            crate::editor::test_work::Counts::default()
        );
    }

    #[test]
    fn semantic_entry_checks_cancellation_before_construction() {
        let control = OperationControl::new();
        control.cancel();
        reset_quadrant_syntax_construction_count();
        assert!(matches!(
            parse_quadrant_chart_semantic_model_controlled(
                "quadrantChart\n",
                &metadata(),
                #[cfg(feature = "editor-facts")]
                EditorFactsDemand::Omit,
                &control
            ),
            Err(crate::OperationCancelled { .. })
        ));
        assert_eq!(quadrant_syntax_construction_count(), 0);
    }
    #[cfg(feature = "compat-json")]
    #[test]
    fn full_typed_and_json_requests_omit_editor_observers() {
        let meta = crate::SourcePresentationMetadata {
            diagram_type: "quadrantChart".to_string(),
            config: crate::MermaidConfig::empty_object(),
            effective_config: crate::presentation::SourcePresentationConfig::empty_object(),
            title: None,
        };
        let source = "quadrantChart\nx-axis Low --> High\nA: [0.2, 0.8]\n";
        #[cfg(feature = "editor-facts")]
        crate::editor::test_work::reset();
        parse_quadrant_chart(source, &meta).unwrap();
        parse_quadrant_chart_model_for_render_controlled(
            source,
            &meta,
            &crate::OperationControl::new(),
        )
        .unwrap()
        .unwrap();
        #[cfg(feature = "editor-facts")]
        assert_eq!(
            crate::editor::test_work::read(),
            crate::editor::test_work::Counts::default(),
        );
    }
}
