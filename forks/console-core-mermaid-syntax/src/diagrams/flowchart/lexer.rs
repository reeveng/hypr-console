#[cfg(feature = "editor-facts")]
use super::ast::{FlowchartClickEditorEvidence, FlowchartDirectiveEditorEvidence};
use super::text::{LabelScanner, LabelStringState};
use super::{
    ArrowToken, DirectionStatementToken, LabeledText, LexError, LinkToken, NodeLabelToken,
    SubgraphHeader, TitleKind, Tok, destruct_end_link, destruct_labeled_end_link,
    destruct_start_link, is_ecmascript_trim_char, lex, parse_label_text,
};
#[cfg(feature = "editor-facts")]
use super::{ClickAction, ClickStmt};
use crate::diagrams::jison_unicode::is_mermaid_unicode_text;
#[cfg(feature = "editor-facts")]
use crate::{EditorExpectedSyntax, EditorExpectedSyntaxKind};
use crate::{OperationControl, SourceSpan};
use std::collections::VecDeque;

#[cfg(feature = "editor-facts")]
fn directive_argument_spans(
    rest: &str,
    rest_start: usize,
) -> (Option<SourceSpan>, Option<SourceSpan>) {
    let leading = rest
        .char_indices()
        .take_while(|(_, ch)| is_ecmascript_trim_char(*ch))
        .map(|(index, ch)| index + ch.len_utf8())
        .last()
        .unwrap_or(0);
    let body = &rest[leading..];
    if body.is_empty() {
        return (None, None);
    }

    let first_len = body
        .char_indices()
        .find(|(_, ch)| is_ecmascript_trim_char(*ch))
        .map_or(body.len(), |(index, _)| index);
    let first_start = rest_start + leading;
    let first_end = first_start + first_len;
    let first = SourceSpan::new(first_start, first_end);
    let remainder = &body[first_len..];
    if remainder.is_empty() {
        return (Some(first), None);
    }

    let remainder_leading = remainder
        .char_indices()
        .take_while(|(_, ch)| is_ecmascript_trim_char(*ch))
        .map(|(index, ch)| index + ch.len_utf8())
        .last()
        .unwrap_or(0);
    let value_start = first_end + remainder_leading;
    let value_end = rest_start + rest.len();
    (Some(first), Some(SourceSpan::new(value_start, value_end)))
}

#[cfg(feature = "editor-facts")]
fn directive_error<I>(
    mut error: LexError,
    prefix: &'static str,
    statement_span: SourceSpan,
    expected_syntax: I,
) -> LexError
where
    I: IntoIterator<Item = (EditorExpectedSyntaxKind, SourceSpan)>,
{
    for (kind, span) in expected_syntax {
        error = error.expecting(kind, span);
    }
    error.in_directive(prefix, statement_span)
}

#[cfg(feature = "editor-facts")]
fn active_following_span(
    rest: &str,
    rest_start: usize,
    following: Option<SourceSpan>,
) -> Option<SourceSpan> {
    let following = following?;
    let local_start = following.start.checked_sub(rest_start)?;
    let raw = rest.get(local_start..)?;
    let trailing = raw
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_ecmascript_trim_char(*ch))
        .map(|(index, _)| raw.len() - index)
        .last()
        .unwrap_or(0);
    if raw.is_empty() || trailing > 0 {
        return Some(SourceSpan::new(following.end, following.end));
    }
    Some(following)
}

#[cfg(feature = "editor-facts")]
fn trailing_value_slot(
    rest: &str,
    rest_start: usize,
    following: Option<SourceSpan>,
) -> Option<SourceSpan> {
    let active = active_following_span(rest, rest_start, following)?;
    (active.start == active.end).then_some(active)
}

#[cfg(feature = "editor-facts")]
fn directive_editor_evidence(
    statement_span: SourceSpan,
    first: Option<(EditorExpectedSyntaxKind, SourceSpan)>,
    following: Option<(EditorExpectedSyntaxKind, SourceSpan)>,
) -> FlowchartDirectiveEditorEvidence {
    FlowchartDirectiveEditorEvidence::new(
        EditorExpectedSyntax::new(EditorExpectedSyntaxKind::Directive, statement_span),
        first.map(|(kind, span)| EditorExpectedSyntax::new(kind, span)),
        following.map(|(kind, span)| EditorExpectedSyntax::new(kind, span)),
    )
}

#[must_use]
fn skip_ecmascript_whitespace(input: &str, mut pos: usize) -> usize {
    debug_assert!(input.is_char_boundary(pos));

    while pos < input.len() {
        let ch = input[pos..]
            .chars()
            .next()
            .expect("position before input end must contain a character");

        if !is_ecmascript_trim_char(ch) {
            break;
        }

        match (ch.len_utf8(), &mut pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = (::core::num::Wrapping(*explicit_arithmetic_place) + ::core::num::Wrapping(explicit_arithmetic_amount)).0 };
    }

    pos
}

#[must_use]
fn non_ascii_id_char_len(input: &str, pos: usize) -> Option<usize> {
    if !input.is_char_boundary(pos) {
        return None;
    }

    let ch = input[pos..].chars().next()?;
    (!ch.is_ascii() && is_mermaid_unicode_text(ch)).then(|| ch.len_utf8())
}

pub(super) struct Lexer<'input> {
    pub(super) input: &'input str,
    pub(super) pos: usize,
    pub(super) pending: VecDeque<std::result::Result<(usize, Tok, usize), LexError>>,
    pub(super) allow_header_direction: bool,
    pub(super) recover_partial_node_labels: bool,
    label_scanner: LabelScanner,
}

impl<'input> Lexer<'input> {
    #[must_use]
    pub(super) fn normalize_direction_token(dir: &str) -> &str {
        if dir == "TD" { "TB" } else { dir }
    }

    #[must_use]
    pub(super) fn new(input: &'input str) -> Self {
        Self {
            input,
            pos: 0,
            pending: VecDeque::new(),
            allow_header_direction: false,
            recover_partial_node_labels: false,
            label_scanner: LabelScanner::default(),
        }
    }

    #[cfg(any(feature = "diagram-flowchart", feature = "diagram-swimlane"))]
    #[must_use]
    pub(super) fn with_control(mut self, control: &OperationControl) -> Self {
        self.label_scanner.set_control(control);
        self
    }

    #[cfg(all(test, any(feature = "diagram-flowchart", feature = "diagram-swimlane")))]
    pub(super) fn label_scan_work(&self) -> usize {
        self.label_scanner.work
    }

    fn find_label_end(
        &mut self,
        start: usize,
        delim: &'static str,
    ) -> Result<Option<usize>, LexError> {
        self.label_scanner
            .find_unquoted_delim(self.input, start, delim)
            .map_err(|_| {
                self.pos = self.input.len();
                LexError::new("Flowchart label scan cancelled")
            })
    }

    #[cfg(any(feature = "diagram-flowchart", feature = "diagram-swimlane"))]
    #[cfg(feature = "editor-facts")]
    pub(super) fn recovering(input: &'input str) -> Self {
        Self {
            recover_partial_node_labels: true,
            ..Self::new(input)
        }
    }

    #[must_use]
    pub(super) fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }

    #[must_use]
    pub(super) fn starts_with_kw(&self, kw: &str) -> bool {

        self.input[self.pos..]
            .strip_prefix(kw)
            .is_some_and(|suffix| {
                !suffix
                    .as_bytes()
                    .first()
                    .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            })
    }

    pub(super) fn lex_reserved_token_error(&mut self) -> Option<LexError> {
        let rest = &self.input[self.pos..];





        let keyword = [
            "style",
            "linkStyle",
            "classDef",
            "class",
            "subgraph",
            "interpolate",
            "_self",
            "_blank",
            "_parent",
            "_top",
        ]
        .into_iter()
        .find(|keyword| self.starts_with_kw(keyword))?;

        if matches!(
            keyword,
            "style" | "linkStyle" | "classDef" | "class" | "subgraph"
        ) {
            let suffix = &rest[keyword.len()..];

            if suffix.is_empty()
                || suffix.chars().next().is_some_and(is_ecmascript_trim_char)
                || (keyword == "subgraph" && suffix.starts_with(';'))
            {
                return None;
            }
        }

        let start = self.pos;

        match (keyword.len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        Some(LexError::with_span(
            format!("Unexpected flowchart keyword {keyword}"),
            SourceSpan::new(start, self.pos),
        ))
    }

    pub(super) fn skip_ws(&mut self) {
        while let Some(ch) = self.input[self.pos..].chars().next() {
            if !is_ecmascript_trim_char(ch) || ch == '\n' {
                break;
            }

            match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }
    }

    pub(super) fn lex_sep(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;
        let checked_value = self.peek()?;

        match checked_value {
            b'\n' => {
                let bytes = self.input.as_bytes();
                let mut look = self.pos.wrapping_add(1);

                while let Some(ch) = self.input[look..].chars().next() {
                    if ch == '\n' || !is_ecmascript_trim_char(ch) {
                        break;
                    }

                    match (ch.len_utf8(), &mut look) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
                }

                if look < bytes.len() {
                    let is_linkish = match bytes[look] {
                        b'~' => {
                            look.wrapping_add(2) < bytes.len()
                                && bytes[look.wrapping_add(1)] == b'~'
                                && bytes[look.wrapping_add(2)] == b'~'
                        }
                        b'=' => match <[_]>::get(&*bytes, look.wrapping_add(1)) { ::core::option::Option::Some(&checked_element) => checked_element == b'=', ::core::option::Option::None => false },
                        b'-' => {
                            match <[_]>::get(&*bytes, look.wrapping_add(1)) { ::core::option::Option::Some(&checked_element) => checked_element == b'-' || checked_element == b'.', ::core::option::Option::None => false }
                        }
                        b'o' | b'x' | b'<' => {
                            look.wrapping_add(2) < bytes.len()
                                && ((bytes[look.wrapping_add(1)] == b'-'
                                    && (bytes[look.wrapping_add(2)] == b'-' || bytes[look.wrapping_add(2)] == b'.'))
                                    || (bytes[look.wrapping_add(1)] == b'=' && bytes[look.wrapping_add(2)] == b'='))
                        }
                        _ => false,
                    };

                    if is_linkish {
                        self.pos = look;
                        return None;
                    }
                }

                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                Some((start, Tok::Sep, self.pos))
            }
            b';' if !self.allow_header_direction => {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                Some((start, Tok::Sep, self.pos))
            }
            _ => None,
        }
    }

    pub(super) fn lex_direction(&mut self) -> Option<(usize, Tok, usize)> {
        if !self.allow_header_direction {
            return None;
        }

        let start = self.pos;
        let rest = &self.input[self.pos..];

        for d in ["TB", "TD", "BT", "LR", "RL", "BR"] {
            if rest.starts_with(d) {
                let after = self.pos.wrapping_add(d.len());

                if !self.header_direction_has_separator(after) {
                    return None;
                }

                self.pos = after;
                self.allow_header_direction = false;
                let d_2 = Self::normalize_direction_token(d);
                return Some((start, Tok::Direction(d_2.to_string()), self.pos));
            }
        }

        match rest.as_bytes().first() {
            Some(&b) => {
                let mapped = match b {
                    b'>' => Some("LR"),
                    b'<' => Some("RL"),
                    b'^' => Some("BT"),
                    b'v' => Some("TB"),
                    _ => None,
                };

                match mapped {
                    Some(d) => {
                        let after = self.pos.wrapping_add(1);

                        if !self.header_direction_has_separator(after) {
                            return None;
                        }

                        self.pos = after;
                        self.allow_header_direction = false;
                        return Some((start, Tok::Direction(d.to_string()), self.pos));
                    },
                    ::core::option::Option::None => {},
                }
            },
            ::core::option::Option::None => {},
        }

        None
    }

    #[must_use]
    fn header_direction_has_separator(&self, after: usize) -> bool {
        let rest = &self.input[after..];
        let after_space = rest.trim_start_matches(|ch| ch != '\n' && is_ecmascript_trim_char(ch));


        rest.starts_with(';') || after_space.is_empty() || after_space.starts_with('\n')
    }

    pub(super) fn lex_direction_stmt(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.input[self.pos..]
            .strip_prefix("direction")
            .and_then(|rest| rest.chars().next())
            .is_some_and(is_ecmascript_trim_char)
        {
            return None;
        }

        match ("direction".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.skip_ws();

        let direction_start = self.pos;

        while let Some(ch) = self.input[self.pos..].chars().next() {
            if is_ecmascript_trim_char(ch) || ch == ';' {
                break;
            }

            match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        let direction_end = self.pos;

        while let Some(b) = self.peek() {
            if b == b'\n' || b == b';' {
                break;
            }

            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        let statement_end = self.pos;
        let direction = &self.input[direction_start..direction_end];
        let selection = SourceSpan::new(direction_start, direction_end);

        let Some(dir) = ["TB", "TD", "BT", "LR", "RL"]
            .into_iter()
            .find(|candidate| *candidate == direction)
        else {
            let error = {
                let error = LexError::with_span("invalid flowchart direction", selection);
                #[cfg(feature = "editor-facts")]
                let error = error.expecting(
                    crate::EditorExpectedSyntaxKind::FlowchartDirectionValue,
                    selection,
                );
                error
            };

            if self.recover_partial_node_labels {
                return Some(Ok((
                    start,
                    Tok::DirectionStmt(DirectionStatementToken {
                        direction: String::new(),
                        #[cfg(any(test, feature = "editor-facts"))]
                        selection,
                        #[cfg(any(test, feature = "editor-facts"))]
                        recovery_error: Some(error),
                    }),
                    statement_end,
                )));
            }

            return Some(Err(error));
        };

        Some(Ok((
            start,
            Tok::DirectionStmt(DirectionStatementToken {
                direction: dir.to_string(),
                #[cfg(any(test, feature = "editor-facts"))]
                selection,
                #[cfg(any(test, feature = "editor-facts"))]
                recovery_error: None,
            }),
            statement_end,
        )))
    }

    pub(super) fn capture_to_stmt_end(&mut self) -> (usize, String, usize) {
        let start = self.pos;
        let mut in_double_quote = false;
        let mut in_single_quote = false;
        let mut escaped = false;

        while self.pos < self.input.len() {
            let b = self.input.as_bytes()[self.pos];

            if in_double_quote {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_double_quote = false;
                }

                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            if in_single_quote {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'\'' {
                    in_single_quote = false;
                }

                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            match b {
                b'"' => {
                    in_double_quote = true;

                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                _ => {},
            }

            match b {
                b'\'' => {
                    in_single_quote = true;

                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                _ => {},
            }

            if b == b'\n' || b == b';' {
                break;
            }

            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        (start, self.input[start..self.pos].to_string(), self.pos)
    }

    pub(super) fn capture_to_stmt_end_from(&mut self, start: usize) -> (usize, String, usize) {
        self.pos = start;
        self.capture_to_stmt_end()
    }

    pub(super) fn capture_recovery_to_stmt_end_from(
        &mut self,
        start: usize,
    ) -> (usize, String, usize) {
        self.pos = start;

        while self.pos < self.input.len() {
            match self.input.as_bytes()[self.pos] {
                b'\n' | b';' => break,
                _ => self.pos += 1,
            }
        }

        (start, self.input[start..self.pos].to_string(), self.pos)
    }

    pub(super) fn lex_style_sep(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;

        if self.input[self.pos..].starts_with(":::") {
            match (3, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::StyleSep, self.pos));
        }

        None
    }

    pub(super) fn lex_shape_data(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.input[self.pos..].starts_with("@{") {
            return None;
        }

        match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };






        let bytes = self.input.as_bytes();
        let mut out = String::new();
        let mut segment_start = self.pos;
        let mut in_string = false;

        while self.pos < self.input.len() {
            let b = bytes[self.pos];

            if !in_string {
                match b {
                    b'"' => {
                        out.push_str(&self.input[segment_start..self.pos.wrapping_add(1)]);

                        match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                        segment_start = self.pos;
                        in_string = true;
                        continue;
                    },
                    _ => {},
                }

                match b {
                    b'}' => {
                        out.push_str(&self.input[segment_start..self.pos]);

                        match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                        return Some(Ok((start, Tok::ShapeData(out), self.pos)));
                    },
                    _ => {},
                }

                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            match b {
                b'"' => {
                    out.push_str(&self.input[segment_start..self.pos.wrapping_add(1)]);

                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    segment_start = self.pos;
                    in_string = false;
                    continue;
                },
                _ => {},
            }

            match b {
                b'\n' => {
                    out.push_str(&self.input[segment_start..self.pos]);
                    out.push_str("<br/>");

                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    'inner_while_2: while self.pos < self.input.len() {
                        match bytes[self.pos] {
                            b' ' | b'\t' | b'\r' => self.pos += 1,
                            _ => break 'inner_while_2,
                        }
                    }

                    segment_start = self.pos;
                    continue;
                },
                _ => {},
            }

            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        out.push_str(&self.input[segment_start..self.pos]);
        let span = SourceSpan::new(start, self.pos);
        #[cfg(feature = "editor-facts")]
        let expected = super::shape_value_expected_span(self.input, start, self.pos)
            .unwrap_or(SourceSpan::new(self.pos, self.pos));
        Some(Err({
            let error = LexError::with_span("Unterminated shape data (missing `}`)", span);
            #[cfg(feature = "editor-facts")]
            let error = error.expecting(crate::EditorExpectedSyntaxKind::ShapeValue, expected);
            error
        }))
    }

    pub(super) fn lex_edge_id(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;

        if start >= self.input.len() {
            return None;
        }

        let mut cursor = start;
        let mut at = None;

        while cursor < self.input.len() {
            let ch = self.input[cursor..]
                .chars()
                .next()
                .expect("edge id scan position must contain a character");

            if is_ecmascript_trim_char(ch)
                || matches!(ch, '"' | '[' | ']' | '(' | ')' | '{' | '}' | '|')
            {
                break;
            }

            match ch {
                '@' => {
                    let next = self.input[cursor.wrapping_add(1)..].chars().next();

                    if cursor > start && matches!(next, Some(next_2) if next_2 != '{' && next_2 != '"') {
                        at = Some(cursor);
                    }
                },
                _ => {},
            }

            match (ch.len_utf8(), &mut cursor) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        let at_2 = at?;
        self.pos = ::core::primitive::usize::wrapping_add(at_2, 1);
        Some((
            start,
            Tok::EdgeId(self.input[start..at_2].to_string()),
            self.pos,
        ))
    }

    pub(super) fn lex_style_stmt(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.starts_with_kw("style") {
            return None;
        }

        match ("style".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.skip_ws();
        let (rest_start, rest, end) = self.capture_to_stmt_end();
        #[cfg(feature = "editor-facts")]
        let statement_span = SourceSpan::new(start, end);
        #[cfg(feature = "editor-facts")]
        let (target, style) = directive_argument_spans(&rest, rest_start);
        #[cfg(feature = "editor-facts")]
        let style_slot = trailing_value_slot(&rest, rest_start, style);

        match lex::parse_style_stmt(&rest) {
            Ok(mut stmt) => {
                lex::attach_style_stmt_spans(&mut stmt, &rest, rest_start);
                #[cfg(feature = "editor-facts")]
                {
                    stmt.editor_evidence = directive_editor_evidence(
                        statement_span,
                        target.map(|span| (EditorExpectedSyntaxKind::NodeIdentifier, span)),
                        style_slot.map(|span| (EditorExpectedSyntaxKind::StyleValue, span)),
                    );
                }
                Some(Ok((start, Tok::StyleStmt(stmt), end)))
            }
            Err(error) => Some(Err({
                #[cfg(feature = "editor-facts")]
                {
                    directive_error(
                        error,
                        "style",
                        statement_span,
                        target
                            .map(|span| (EditorExpectedSyntaxKind::NodeIdentifier, span))
                            .into_iter()
                            .chain((target.is_none()).then_some((
                                EditorExpectedSyntaxKind::NodeIdentifier,
                                SourceSpan::new(end, end),
                            ))),
                    )
                }

                #[cfg(not(feature = "editor-facts"))]
                {
                    error
                }
            })),
        }
    }

    pub(super) fn lex_classdef_stmt(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.starts_with_kw("classDef") {
            return None;
        }

        match ("classDef".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.skip_ws();
        let (_rest_start, rest, end) = self.capture_to_stmt_end();
        #[cfg(feature = "editor-facts")]
        let rest_start = _rest_start;
        #[cfg(feature = "editor-facts")]
        let statement_span = SourceSpan::new(start, end);
        #[cfg(feature = "editor-facts")]
        let (class_name, style) = directive_argument_spans(&rest, rest_start);
        #[cfg(feature = "editor-facts")]
        let style_slot = trailing_value_slot(&rest, rest_start, style);

        match lex::parse_classdef_stmt(&rest) {
            Ok(stmt) => {
                #[cfg(feature = "editor-facts")]
                let mut stmt = stmt;
                #[cfg(feature = "editor-facts")]
                {
                    lex::attach_classdef_stmt_spans(&mut stmt, &rest, rest_start);
                    stmt.editor_evidence = directive_editor_evidence(
                        statement_span,
                        class_name.map(|span| (EditorExpectedSyntaxKind::ClassName, span)),
                        style_slot.map(|span| (EditorExpectedSyntaxKind::StyleValue, span)),
                    );
                }
                Some(Ok((start, Tok::ClassDefStmt(stmt), end)))
            }
            Err(error) => Some(Err({
                #[cfg(feature = "editor-facts")]
                {
                    directive_error(
                        error,
                        "classDef",
                        statement_span,
                        class_name.map(|span| (EditorExpectedSyntaxKind::ClassName, span)),
                    )
                }

                #[cfg(not(feature = "editor-facts"))]
                {
                    error
                }
            })),
        }
    }

    pub(super) fn lex_class_assign_stmt(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.starts_with_kw("class") {
            return None;
        }

        match ("class".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.skip_ws();
        let (_rest_start, rest, end) = self.capture_to_stmt_end();
        #[cfg(feature = "editor-facts")]
        let rest_start = _rest_start;
        #[cfg(feature = "editor-facts")]
        let statement_span = SourceSpan::new(start, end);
        #[cfg(feature = "editor-facts")]
        let (targets, class_name) = directive_argument_spans(&rest, rest_start);
        #[cfg(feature = "editor-facts")]
        let class_name = active_following_span(&rest, rest_start, class_name);

        match lex::parse_class_assign_stmt(&rest) {
            Ok(stmt) => {
                #[cfg(feature = "editor-facts")]
                let mut stmt = stmt;
                #[cfg(feature = "editor-facts")]
                {
                    lex::attach_class_assign_stmt_spans(&mut stmt, &rest, rest_start);
                    stmt.editor_evidence = directive_editor_evidence(
                        statement_span,
                        targets.map(|span| (EditorExpectedSyntaxKind::IdList, span)),
                        class_name.map(|span| (EditorExpectedSyntaxKind::ClassName, span)),
                    );
                }
                Some(Ok((start, Tok::ClassAssignStmt(stmt), end)))
            }
            Err(error) => {
                #[cfg(feature = "editor-facts")]
                let target = targets.unwrap_or_else(|| SourceSpan::new(end, end));
                Some(Err({
                    #[cfg(feature = "editor-facts")]
                    {
                        directive_error(
                            error,
                            "class",
                            statement_span,
                            [(EditorExpectedSyntaxKind::IdList, target)]
                                .into_iter()
                                .chain(
                                    class_name
                                        .map(|span| (EditorExpectedSyntaxKind::ClassName, span)),
                                ),
                        )
                    }

                    #[cfg(not(feature = "editor-facts"))]
                    {
                        error
                    }
                }))
            }
        }
    }

    pub(super) fn lex_click_stmt(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.input[self.pos..]
            .strip_prefix("click")
            .and_then(|rest| rest.chars().next())
            .is_some_and(is_ecmascript_trim_char)
        {
            return None;
        }

        match ("click".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.skip_ws();
        let (rest_start, rest, end) = self.capture_to_stmt_end();
        #[cfg(feature = "editor-facts")]
        let statement_span = SourceSpan::new(start, end);
        #[cfg(feature = "editor-facts")]
        let (target, _) = directive_argument_spans(&rest, rest_start);

        match lex::parse_click_stmt(&rest, rest_start) {
            Ok(stmt) => {
                #[cfg(feature = "editor-facts")]
                let mut stmt = stmt;
                #[cfg(feature = "editor-facts")]
                {
                    stmt.editor_evidence = directive_editor_evidence(
                        statement_span,
                        target.map(|span| (EditorExpectedSyntaxKind::NodeIdentifier, span)),
                        None,
                    );
                }
                Some(Ok((start, Tok::ClickStmt(stmt), end)))
            }
            Err(error) => {
                #[cfg(feature = "editor-facts")]
                let target = target.unwrap_or_else(|| SourceSpan::new(end, end));
                let error = {
                    #[cfg(feature = "editor-facts")]
                    {
                        directive_error(
                            error,
                            "click",
                            statement_span,
                            [(EditorExpectedSyntaxKind::NodeIdentifier, target)],
                        )
                    }

                    #[cfg(not(feature = "editor-facts"))]
                    {
                        error
                    }
                };
                #[cfg(feature = "editor-facts")]
                if self.recover_partial_node_labels && target.start < target.end {
                    return Some(Ok((
                        start,
                        Tok::ClickStmt(ClickStmt {
                            ids: vec![self.input[target.start..target.end].to_string()],
                            id_spans: vec![target],
                            tooltip: None,
                            action: ClickAction::Callback,
                            #[cfg(feature = "editor-facts")]
                            editor_evidence: directive_editor_evidence(
                                statement_span,
                                Some((EditorExpectedSyntaxKind::NodeIdentifier, target)),
                                None,
                            ),
                            #[cfg(feature = "editor-facts")]
                            interaction_evidence: FlowchartClickEditorEvidence::default(),
                            #[cfg(any(test, feature = "editor-facts"))]
                            recovery_error: Some(error),
                        }),
                        end,
                    )));
                }
                Some(Err(error))
            }
        }
    }

    pub(super) fn lex_link_style_stmt(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.starts_with_kw("linkStyle") {
            return None;
        }

        match ("linkStyle".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.skip_ws();
        let (rest_start, rest, end) = self.capture_to_stmt_end();

        match lex::parse_link_style_stmt(&rest, rest_start) {
            Ok(stmt) => Some(Ok((start, Tok::LinkStyleStmt(stmt), end))),
            Err(e) => Some(Err(e)),
        }
    }

    pub(super) fn lex_subgraph_header_after_keyword(
        &mut self,
        keyword_start: usize,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {







        let rest = &self.input[self.pos..];

        if rest.starts_with('\n') || rest.starts_with("\r\n") || rest.starts_with(';') {
            return None;
        }

        while let Some(ch) = self.input[self.pos..].chars().next()
            && ch != '\n'
            && ch != '\r'
            && is_ecmascript_trim_char(ch)
        {
            match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        let start = self.pos;

        if start >= self.input.len() {
            return None;
        }

        match self.input.as_bytes()[start] {
            b'\n' | b'\r' | b';' => return None,
            _ => {}
        }

        let mut string_state = LabelStringState::default();

        while self.pos < self.input.len() {
            let b = self.input.as_bytes()[self.pos];

            match string_state.consume_delimiter(&self.input[self.pos..]) {
                Some(consumed) => {
                    match (consumed, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                ::core::option::Option::None => {},
            }

            if string_state.is_plain() && matches!(b, b'\n' | b'\r' | b';' | b'[') {
                break;
            }

            let next = self.input[self.pos..].chars().next()?;

            match (next.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        let raw_id_end = self.pos;
        let authored_id = &self.input[start..raw_id_end];
        let (id_payload, id_kind) = if authored_id.starts_with('"') {
            match super::text::parse_quoted_label(authored_id) {
                Ok(parsed) => parsed,
                Err(error) => {
                    return Some(Err(LexError::with_span(
                        error.message,
                        SourceSpan::new(start, raw_id_end),
                    )));
                }
            }
        } else {
            if authored_id.contains('"') {
                return Some(Err(LexError::with_span(
                    "Invalid subgraph header: quoted strings cannot be mixed with unquoted text",
                    SourceSpan::new(start, raw_id_end),
                )));
            }

            (authored_id, TitleKind::Text)
        };
        let id_selection = super::text::borrowed_span(authored_id, id_payload);
        let raw_id = id_payload.to_string();
        let mut raw_title = raw_id.clone();
        let mut title_kind = match id_kind {
            TitleKind::String => TitleKind::Text,
            kind @ (TitleKind::Text | TitleKind::Markdown) => kind,
        };
        let mut id_equals_title = true;

        if self.pos < self.input.len() && self.input.as_bytes()[self.pos] == b'[' {
            id_equals_title = false;

            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            let title_start = self.pos;
            string_state = LabelStringState::default();

            while self.pos < self.input.len() {
                let b = self.input.as_bytes()[self.pos];

                match string_state.consume_delimiter(&self.input[self.pos..]) {
                    Some(consumed) => {
                        match (consumed, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                        continue;
                    },
                    ::core::option::Option::None => {},
                }

                if string_state.is_plain() && matches!(b, b']' | b'\n' | b'\r') {
                    break;
                }

                let next = self.input[self.pos..].chars().next()?;

                match (next.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
            }

            let authored_title = &self.input[title_start..self.pos];
            let (payload, kind) = match lex::parse_node_label_payload(authored_title) {
                Ok(parsed) => parsed,
                Err(error) => {
                    return Some(Err(LexError::with_span(
                        error.message,
                        SourceSpan::new(title_start, self.pos),
                    )));
                }
            };
            raw_title = payload.to_string();
            title_kind = kind;

            if self.pos < self.input.len() && self.input.as_bytes()[self.pos] == b']' {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
            }
        }

        Some(Ok((
            start,
            Tok::SubgraphHeader(SubgraphHeader {
                raw_id,
                header_span: Some(SourceSpan::new(keyword_start, self.pos)),
                raw_id_span: Some(SourceSpan::new(
                    start.wrapping_add(id_selection.start),
                    start.wrapping_add(id_selection.end),
                )),
                raw_title,
                title_kind,
                id_equals_title,
            }),
            self.pos,
        )))
    }

    pub(super) fn lex_amp(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;
        let checked_value = self.peek()?;

        match checked_value {
            b'&' => {},
            _ => {
                return None;
            },
        }

        match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        Some((start, Tok::Amp, self.pos))
    }

    pub(super) fn lex_id(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;
        let bytes = self.input.as_bytes();

        if start >= bytes.len() {
            return None;
        }

        let first = bytes[start];


        if first.is_ascii_alphanumeric() || matches!(first, b'_' | b'%') {
            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        } else {
            match (non_ascii_id_char_len(self.input, start)?, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        while self.pos < bytes.len() {
            if self.pos.wrapping_add(1) < bytes.len()
                && (bytes[self.pos] == b'-' && bytes[self.pos.wrapping_add(1)] == b'-'
                    || bytes[self.pos] == b'=' && bytes[self.pos.wrapping_add(1)] == b'=')
            {
                break;
            }

            let b = bytes[self.pos];

            if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'%') {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            match non_ascii_id_char_len(self.input, self.pos) {
                Some(len) => {
                    match (len, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                ::core::option::Option::None => {},
            }

            match b {
                b'-' => {
                    if match <[_]>::get(&*bytes, self.pos.wrapping_add(1)) { ::core::option::Option::Some(&checked_element) => checked_element == b'-', ::core::option::Option::None => false } {
                        break;
                    }



                    if match <[_]>::get(&*bytes, self.pos.wrapping_add(1)) { ::core::option::Option::Some(&checked_element) => checked_element == b'.', ::core::option::Option::None => false } {
                        break;
                    }

                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                _ => {},
            }

            match b {
                b'.' => {



                    if match <[_]>::get(&*bytes, self.pos.wrapping_add(1)) { ::core::option::Option::Some(&checked_element) => checked_element == b'-', ::core::option::Option::None => false } {
                        break;
                    }

                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                _ => {},
            }

            break;
        }

        if self.pos <= start {
            return None;
        }

        let id = self.input[start..self.pos].to_string();
        Some((start, Tok::Id(id), self.pos))
    }

    pub(super) fn lex_arrow_and_label(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;
        let input = self.input;
        let bytes = input.as_bytes();

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum LinkFamily {
            Normal,
            Thick,
            Dotted,
            Invisible,
        }

        struct LinkEndMatch {
            label_end: usize,
            match_end: usize,
            operator: String,
            operator_span: SourceSpan,
        }

        struct StartLinkMatch {
            family: LinkFamily,
            operator: String,
            #[cfg(feature = "editor-facts")]
            operator_span: SourceSpan,
            match_end: usize,
        }

        let match_link_end = |pos: usize, family: LinkFamily| -> Option<LinkEndMatch> {
            let len = bytes.len();
            let label_end = pos;
            let operator_start = skip_ecmascript_whitespace(input, pos);

            if operator_start >= len {
                return None;
            }

            let mut cur = operator_start;
            let start_marker = bytes[cur];

            if matches!(start_marker, b'x' | b'o' | b'<') {
                cur = cur.wrapping_add(1);

                if cur >= len {
                    return None;
                }
            }

            match family {
                LinkFamily::Invisible => {
                    cur = operator_start;
                    let mut tildes = 0usize;

                    for _ in (::core::ops::Range { start: cur, end: len }) {
                        match bytes[cur] {
                            b'~' => {},
                            _ => break,
                        };

                        tildes = tildes.wrapping_add(1);
                        cur = (::core::num::Wrapping(cur) + ::core::num::Wrapping(1)).0;
                    }

                    match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(tildes), &::core::convert::identity(3)); _explicit_ordering } {
                        ::core::cmp::Ordering::Less => {
                            return None;
                        },
                        ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {},
                    }
                }
                LinkFamily::Normal => {
                    let hyphen_start = cur;

                    for _ in (::core::ops::Range { start: cur, end: len }) {
                        match bytes[cur] {
                            b'-' => {},
                            _ => break,
                        };

                        cur = (::core::num::Wrapping(cur) + ::core::num::Wrapping(1)).0;
                    }

                    let hyphens = cur.wrapping_sub(hyphen_start);

                    if hyphens < 2 {
                        return None;
                    }

                    if cur < len {
                        match bytes[cur] {
                            b'x' | b'o' | b'>' => {
                                cur = cur.wrapping_add(1);
                            }
                            _ => {

                                if hyphens < 3 {
                                    return None;
                                }
                            }
                        }
                    } else if hyphens < 3 {
                        return None;
                    }
                }
                LinkFamily::Thick => {
                    let eq_start = cur;

                    for _ in (::core::ops::Range { start: cur, end: len }) {
                        match bytes[cur] {
                            b'=' => {},
                            _ => break,
                        };

                        cur = (::core::num::Wrapping(cur) + ::core::num::Wrapping(1)).0;
                    }

                    let eqs = cur.wrapping_sub(eq_start);

                    if eqs < 2 {
                        return None;
                    }

                    if cur < len {
                        match bytes[cur] {
                            b'x' | b'o' | b'>' => {
                                cur = cur.wrapping_add(1);
                            }
                            _ => {

                                if eqs < 3 {
                                    return None;
                                }
                            }
                        }
                    } else if eqs < 3 {
                        return None;
                    }
                }
                LinkFamily::Dotted => {
                    if cur < len && bytes[cur] == b'-' {
                        cur = cur.wrapping_add(1);
                    }

                    let mut dots = 0usize;

                    for _ in (::core::ops::Range { start: cur, end: len }) {
                        match bytes[cur] {
                            b'.' => {},
                            _ => break,
                        };

                        dots = dots.wrapping_add(1);
                        cur = (::core::num::Wrapping(cur) + ::core::num::Wrapping(1)).0;
                    }

                    match dots {
                        0 => {
                            return None;
                        },
                        _ => {},
                    }

                    if cur >= len || bytes[cur] != b'-' {
                        return None;
                    }

                    cur = cur.wrapping_add(1);

                    if cur < len && matches!(bytes[cur], b'x' | b'o' | b'>') {
                        cur = cur.wrapping_add(1);
                    }
                }
            }

            let operator_end = cur;
            let match_end = skip_ecmascript_whitespace(input, operator_end);
            Some(LinkEndMatch {
                label_end,
                match_end,
                operator: input[operator_start..operator_end].to_string(),
                operator_span: SourceSpan::new(operator_start, operator_end),
            })
        };

        let compute_link =
            |end: String, start: Option<String>| -> std::result::Result<LinkToken, LexError> {
                let end_semantics = match start {
                    ::core::option::Option::Some(_) => {
                        destruct_labeled_end_link(&end)
                    },
                    ::core::option::Option::None => {
                        destruct_end_link(&end)
                    },
                };
                let mut start_marker = end_semantics.start_marker;

                match start.as_deref() {
                    Some(start_str) => {
                        let start_semantics = destruct_start_link(start_str);

                        if start_semantics.stroke_kind != end_semantics.stroke_kind {
                            return Err(LexError::new(
                                "Invalid link: stroke mismatch between start and end".to_string(),
                            ));
                        }

                        start_marker = start_semantics.marker;
                    },
                    ::core::option::Option::None => {},
                }

                Ok(LinkToken {
                    end,
                    start_marker,
                    end_marker: end_semantics.end_marker,
                    stroke_kind: end_semantics.stroke_kind,
                    visibility: end_semantics.visibility,
                    length: end_semantics.length,
                })
            };


        let families = [
            LinkFamily::Invisible,
            LinkFamily::Thick,
            LinkFamily::Normal,
            LinkFamily::Dotted,
        ];
        for family in families {
            {
                match match_link_end(self.pos, family) {
                    Some(link_match) => {
                        self.pos = link_match.match_end;
                        let arrow_end = link_match.match_end;
                        let link = match compute_link(link_match.operator, None) {
                            Ok(v) => v,
                            Err(e) => return Some(Err(e)),
                        };
                        let arrow = ArrowToken {
                            link,
                            recovery_error: None,
                        };


                        let pipe_pos = self.pos;

                        if pipe_pos < self.input.len() && bytes[pipe_pos] == b'|' {
                            self.pos = pipe_pos.wrapping_add(1);
                            let label_start = self.pos;
                            let label_end = match self.find_label_end(label_start, "|") {
                                Ok(end) => end,
                                Err(error) => return Some(Err(error)),
                            };

                            match label_end {
                                Some(label_end) => {
                                    self.pos = label_end;
                                    let raw = &self.input[label_start..self.pos];
                                    let raw_span = SourceSpan::new(label_start, self.pos);
                                    let parsed = match lex::parse_node_label_text(raw) {
                                        Ok(parsed) => parsed,
                                        Err(error) => {
                                            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                                            return Some(Err(LexError::with_span(error.message, raw_span)));
                                        }
                                    };

                                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                                    let token_span = SourceSpan::new(pipe_pos, self.pos);
                                    let label = labeled_text_with_spans(parsed, token_span, raw_span);
                                    self.pending
                                        .push_back(Ok((pipe_pos, Tok::EdgeLabel(label), self.pos)));
                                },
                                ::core::option::Option::None => {
                                    self.pos = self.input.len();
                                    let error = {
                                        let error = LexError::with_span(
                                            "Unterminated flowchart pipe edge label",
                                            SourceSpan::new(pipe_pos, self.pos),
                                        );
                                        #[cfg(feature = "editor-facts")]
                                        let error = error.expecting(
                                            crate::EditorExpectedSyntaxKind::Payload,
                                            SourceSpan::new(self.pos, self.pos),
                                        );
                                        error
                                    };

                                    if self.recover_partial_node_labels {
                                        let mut arrow = arrow;
                                        arrow.recovery_error = Some(error);
                                        return Some(Ok((start, Tok::Arrow(arrow), self.pos)));
                                    }

                                    return Some(Err(error));
                                },
                            }
                        }

                        return Some(Ok((start, Tok::Arrow(arrow), arrow_end)));
                    },
                    ::core::option::Option::None => {},
                };
            }
        }


        let parse_start_link = |pos: usize| -> Option<StartLinkMatch> {
            let len = bytes.len();
            let operator_start = skip_ecmascript_whitespace(input, pos);

            if operator_start >= len {
                return None;
            }

            let mut cur = operator_start;

            if matches!(bytes[cur], b'x' | b'o' | b'<') {
                cur = cur.wrapping_add(1);

                if cur >= len {
                    return None;
                }
            }

            if cur.wrapping_add(1) < len && bytes[cur] == b'-' && bytes[cur.wrapping_add(1)] == b'-' {
                cur = cur.wrapping_add(2);
                return Some(StartLinkMatch {
                    family: LinkFamily::Normal,
                    operator: input[operator_start..cur].to_string(),
                    #[cfg(feature = "editor-facts")]
                    operator_span: SourceSpan::new(operator_start, cur),
                    match_end: skip_ecmascript_whitespace(input, cur),
                });
            }

            if cur.wrapping_add(1) < len && bytes[cur] == b'=' && bytes[cur.wrapping_add(1)] == b'=' {
                cur = cur.wrapping_add(2);
                return Some(StartLinkMatch {
                    family: LinkFamily::Thick,
                    operator: input[operator_start..cur].to_string(),
                    #[cfg(feature = "editor-facts")]
                    operator_span: SourceSpan::new(operator_start, cur),
                    match_end: skip_ecmascript_whitespace(input, cur),
                });
            }

            if cur.wrapping_add(1) < len && bytes[cur] == b'-' && bytes[cur.wrapping_add(1)] == b'.' {
                cur = cur.wrapping_add(2);
                return Some(StartLinkMatch {
                    family: LinkFamily::Dotted,
                    operator: input[operator_start..cur].to_string(),
                    #[cfg(feature = "editor-facts")]
                    operator_span: SourceSpan::new(operator_start, cur),
                    match_end: skip_ecmascript_whitespace(input, cur),
                });
            }

            None
        };

        let Some(start_match) = parse_start_link(self.pos) else {
            let operator_start = skip_ecmascript_whitespace(self.input, self.pos);

            if self.input[operator_start..].starts_with("->") {
                self.pos = operator_start.wrapping_add(2);
                let selection = SourceSpan::new(operator_start, self.pos);
                return Some(Err({
                    let error =
                        LexError::with_span("incomplete flowchart edge operator", selection);
                    #[cfg(feature = "editor-facts")]
                    let error = error.expecting(
                        crate::EditorExpectedSyntaxKind::FlowchartOperator,
                        selection,
                    );
                    error
                }));
            }

            return None;
        };

        let family = start_match.family;
        let after_start = start_match.match_end;
        let edge_text_start = after_start;

        let arrow_token =
            |link: LinkToken, _end_span: SourceSpan, recovery_error: Option<LexError>| ArrowToken {
                link,
                recovery_error,
            };

        let mut scan = edge_text_start;
        let mut state = LabelStringState::default();

        while scan < self.input.len() {
            let rest = &self.input[scan..];

            match state.consume_delimiter(rest) {
                Some(consumed) => {
                    match (consumed, &mut scan) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                ::core::option::Option::None => {},
            }

            if state.is_plain() {
                let whitespace_end = skip_ecmascript_whitespace(self.input, scan);

                match match_link_end(scan, family) {
                    Some(link_match) => {
                        let match_start = link_match.label_end;
                        let match_end = link_match.match_end;
                        let raw_text = &self.input[edge_text_start..match_start];
                        let raw_span = SourceSpan::new(edge_text_start, match_start);
                        self.pos = match_end;

                        let parsed = match lex::parse_edge_text(raw_text) {
                            Ok(parsed) => parsed,
                            Err(error) => {
                                let error = {
                                    let error = LexError::with_span(error.message, raw_span);
                                    #[cfg(feature = "editor-facts")]
                                    let error = error
                                        .expecting(crate::EditorExpectedSyntaxKind::Payload, raw_span);
                                    error
                                };

                                if self.recover_partial_node_labels
                                    && let Ok(link) = compute_link(
                                        link_match.operator,
                                        Some(start_match.operator.clone()),
                                    )
                                {
                                    let arrow =
                                        arrow_token(link, link_match.operator_span, Some(error));
                                    return Some(Ok((start, Tok::Arrow(arrow), match_end)));
                                }

                                return Some(Err(error));
                            }
                        };
                        let link =
                            match compute_link(link_match.operator, Some(start_match.operator.clone()))
                            {
                                Ok(v) => v,
                                Err(e) => return Some(Err(e)),
                            };
                        let arrow = arrow_token(link, link_match.operator_span, None);

                        let label = labeled_text_with_spans(
                            parsed,
                            SourceSpan::new(edge_text_start, match_start),
                            raw_span,
                        );
                        self.pending
                            .push_back(Ok((edge_text_start, Tok::EdgeLabel(label), match_end)));
                        return Some(Ok((start, Tok::Arrow(arrow), after_start)));
                    },
                    ::core::option::Option::None => {},
                }

                if whitespace_end != scan {



                    scan = whitespace_end;
                    continue;
                }

                let invalid_edge_text = match family {
                    LinkFamily::Normal => rest.starts_with("--"),
                    LinkFamily::Thick => rest.starts_with('='),
                    LinkFamily::Dotted => rest.starts_with('.'),
                    LinkFamily::Invisible => false,
                };

                if invalid_edge_text {
                    let ch = rest
                        .chars()
                        .next()
                        .expect("edge label scan position must contain a character");
                    let error_end = scan.wrapping_add(ch.len_utf8());
                    self.pos = error_end;
                    return Some(Err(LexError::with_span(
                        "Invalid character sequence in flowchart edge label",
                        SourceSpan::new(scan, error_end),
                    )));
                }
            }

            let ch = self.input[scan..]
                .chars()
                .next()
                .expect("edge label scan position must contain a character");

            match (ch.len_utf8(), &mut scan) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        self.pos = self.input.len();
        Some(Err({
            let error = LexError::with_span(
                "Unterminated edge label (missing link terminator)",
                SourceSpan::new(edge_text_start, self.pos),
            );
            #[cfg(feature = "editor-facts")]
            let error = error.expecting(
                crate::EditorExpectedSyntaxKind::FlowchartOperator,
                SourceSpan::new(start_match.operator_span.start, after_start),
            );
            error
        }))
    }

    pub(super) fn lex_node_label(
        &mut self,
    ) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;
        let input = self.input;
        let rest = &input[self.pos..];

        if rest.starts_with("[\\") {
            let open = "[\\";
            let content_start = self.pos.wrapping_add(open.len());
            let end_slash = match self.find_label_end(content_start, "/]") {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };
            let end_backslash = match self.find_label_end(content_start, "\\]") {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };

            let (end_start, close, shape) = match (end_slash, end_backslash) {
                (None, None) => {
                    if self.recover_partial_node_labels {
                        let (raw_start, raw, token_end) =
                            self.capture_recovery_to_stmt_end_from(content_start);
                        let token = build_partial_node_label_token_from_raw(
                            self.input,
                            "inv_trapezoid",
                            SourceSpan::new(start, token_end),
                            SourceSpan::new(content_start, token_end),
                            &raw,
                            SourceSpan::new(raw_start, token_end),
                            PartialNodeLabelRecovery {
                                #[cfg(feature = "editor-facts")]
                                trigger_span: Some(SourceSpan::new(start, content_start)),
                                #[cfg(any(test, feature = "editor-facts"))]
                                error: LexError::with_span(
                                    "Unterminated node label (missing `/]` or `\\]`)",
                                    SourceSpan::new(start, token_end),
                                ),
                            },
                        );
                        self.pos = token_end;
                        return Some(Ok((start, token, self.pos)));
                    }

                    let (_, _, token_end) = self.capture_to_stmt_end_from(content_start);
                    self.pos = token_end;
                    return Some(Err(LexError::with_span(
                        "Unterminated node label (missing `/]` or `\\]`)",
                        SourceSpan::new(start, token_end),
                    )));
                }
                (Some(p), None) => (p, "/]", "inv_trapezoid"),
                (None, Some(p)) => (p, "\\]", "lean_left"),
                (Some(a), Some(b)) => {
                    if a <= b {
                        (a, "/]", "inv_trapezoid")
                    } else {
                        (b, "\\]", "lean_left")
                    }
                }
            };

            let token_end = (::core::num::Wrapping(end_start) + ::core::num::Wrapping(close.len())).0;
            let token = match build_node_label_token(
                self.input,
                shape,
                SourceSpan::new(start, token_end),
                SourceSpan::new(content_start, end_start),
                #[cfg(feature = "editor-facts")]
                None,
            ) {
                Ok(v) => v,
                Err(e) => {
                    self.pos = token_end;
                    return Some(Err(e));
                }
            };
            self.pos = token_end;
            return Some(Ok((start, token, self.pos)));
        }

        if rest.starts_with("[/") {
            let open = "[/";
            let content_start = self.pos.wrapping_add(open.len());
            let end_slash = match self.find_label_end(content_start, "/]") {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };
            let end_backslash = match self.find_label_end(content_start, "\\]") {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };

            let (end_start, close, shape) = match (end_slash, end_backslash) {
                (None, None) => {
                    if self.recover_partial_node_labels {
                        let (raw_start, raw, token_end) =
                            self.capture_recovery_to_stmt_end_from(content_start);
                        let token = build_partial_node_label_token_from_raw(
                            self.input,
                            "lean_right",
                            SourceSpan::new(start, token_end),
                            SourceSpan::new(content_start, token_end),
                            &raw,
                            SourceSpan::new(raw_start, token_end),
                            PartialNodeLabelRecovery {
                                #[cfg(feature = "editor-facts")]
                                trigger_span: Some(SourceSpan::new(start, content_start)),
                                #[cfg(any(test, feature = "editor-facts"))]
                                error: LexError::with_span(
                                    "Unterminated node label (missing `/]` or `\\]`)",
                                    SourceSpan::new(start, token_end),
                                ),
                            },
                        );
                        self.pos = token_end;
                        return Some(Ok((start, token, self.pos)));
                    }

                    let (_, _, token_end) = self.capture_to_stmt_end_from(content_start);
                    self.pos = token_end;
                    return Some(Err(LexError::with_span(
                        "Unterminated node label (missing `/]` or `\\]`)",
                        SourceSpan::new(start, token_end),
                    )));
                }
                (Some(p), None) => (p, "/]", "lean_right"),
                (None, Some(p)) => (p, "\\]", "trapezoid"),
                (Some(a), Some(b)) => {
                    if a <= b {
                        (a, "/]", "lean_right")
                    } else {
                        (b, "\\]", "trapezoid")
                    }
                }
            };

            let token_end = (::core::num::Wrapping(end_start) + ::core::num::Wrapping(close.len())).0;
            let token = match build_node_label_token(
                self.input,
                shape,
                SourceSpan::new(start, token_end),
                SourceSpan::new(content_start, end_start),
                #[cfg(feature = "editor-facts")]
                None,
            ) {
                Ok(v) => v,
                Err(e) => {
                    self.pos = token_end;
                    return Some(Err(e));
                }
            };
            self.pos = token_end;
            return Some(Ok((start, token, self.pos)));
        }

        let candidates: [(&str, &str, &str); 8] = [
            ("(((", ")))", "doublecircle"),
            ("{{", "}}", "hexagon"),
            ("[[", "]]", "subroutine"),
            ("(-", "-)", "ellipse"),
            ("([", "])", "stadium"),
            ("[(", ")]", "cylinder"),
            ("((", "))", "circle"),
            (">", "]", "odd"),
        ];

        for (open, close, shape) in candidates {
            if !rest.starts_with(open) {
                continue;
            }

            let content_start = self.pos.wrapping_add(open.len());
            let end = match self.find_label_end(content_start, close) {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };
            let token = match end {
                Some(end_start) => {
                    let token_end = (::core::num::Wrapping(end_start) + ::core::num::Wrapping(close.len())).0;
                    let token = match build_node_label_token(
                        self.input,
                        shape,
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, end_start),
                        #[cfg(feature = "editor-facts")]
                        None,
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            self.pos = token_end;
                            return Some(Err(e));
                        }
                    };
                    self.pos = token_end;
                    token
                },
                ::core::option::Option::None => {
                    if !self.recover_partial_node_labels {
                        let (_, _, token_end) = self.capture_to_stmt_end_from(content_start);
                        self.pos = token_end;
                        return Some(Err(LexError::with_span(
                            format!("Unterminated node label (missing `{close}`)"),
                            SourceSpan::new(start, token_end),
                        )));
                    }

                    let (raw_start, raw, token_end) =
                        self.capture_recovery_to_stmt_end_from(content_start);
                    let token = build_partial_node_label_token_from_raw(
                        self.input,
                        shape,
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, token_end),
                        &raw,
                        SourceSpan::new(raw_start, token_end),
                        PartialNodeLabelRecovery {
                            #[cfg(feature = "editor-facts")]
                            trigger_span: Some(SourceSpan::new(start, content_start)),
                            #[cfg(any(test, feature = "editor-facts"))]
                            error: LexError::with_span(
                                format!("Unterminated node label (missing `{close}`)"),
                                SourceSpan::new(start, token_end),
                            ),
                        },
                    );
                    self.pos = token_end;
                    token
                },
            };
            return Some(Ok((start, token, self.pos)));
        }

        if rest.starts_with("[") {
            let content_start = self.pos.wrapping_add(1);
            let end = match self.find_label_end(content_start, "]") {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };
            let token = match end {
                Some(end_start) => {
                    let token_end = ::core::primitive::usize::wrapping_add(end_start, 1);
                    let raw = &self.input[content_start..end_start];
                    let raw_span = SourceSpan::new(content_start, end_start);
                    let (shape, label_raw, label_offset) = lex::parse_rect_border_label(raw);
                    let label_span = SourceSpan::new(
                        raw_span.start.wrapping_add(label_offset),
                        raw_span.start.wrapping_add(label_offset).wrapping_add(label_raw.len()),
                    );
                    let token = match build_node_label_token_from_raw(
                        self.input,
                        shape,
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, end_start),
                        label_raw,
                        label_span,
                        #[cfg(feature = "editor-facts")]
                        None,
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            self.pos = token_end;
                            return Some(Err(e));
                        }
                    };
                    self.pos = token_end;
                    token
                },
                ::core::option::Option::None => {
                    if !self.recover_partial_node_labels {
                        let (_, _, token_end) = self.capture_to_stmt_end_from(content_start);
                        self.pos = token_end;
                        return Some(Err(LexError::with_span(
                            "Unterminated node label (missing `]`)",
                            SourceSpan::new(start, token_end),
                        )));
                    }

                    let (raw_start, raw, token_end) =
                        self.capture_recovery_to_stmt_end_from(content_start);
                    let (shape, label_raw, label_offset) = lex::parse_rect_border_label(&raw);
                    let label_span = SourceSpan::new(
                        raw_start.wrapping_add(label_offset),
                        raw_start.wrapping_add(label_offset).wrapping_add(label_raw.len()),
                    );
                    let token = build_partial_node_label_token_from_raw(
                        self.input,
                        shape,
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, token_end),
                        label_raw,
                        label_span,
                        PartialNodeLabelRecovery {
                            #[cfg(feature = "editor-facts")]
                            trigger_span: Some(SourceSpan::new(start, content_start)),
                            #[cfg(any(test, feature = "editor-facts"))]
                            error: LexError::with_span(
                                "Unterminated node label (missing `]`)",
                                SourceSpan::new(start, token_end),
                            ),
                        },
                    );
                    self.pos = token_end;
                    token
                },
            };
            return Some(Ok((start, token, self.pos)));
        }

        if rest.starts_with("{") {
            let content_start = self.pos.wrapping_add(1);
            let end = match self.find_label_end(content_start, "}") {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };
            let token = match end {
                Some(end_start) => {
                    let token_end = ::core::primitive::usize::wrapping_add(end_start, 1);
                    let token = match build_node_label_token(
                        self.input,
                        "diamond",
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, end_start),
                        #[cfg(feature = "editor-facts")]
                        None,
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            self.pos = token_end;
                            return Some(Err(e));
                        }
                    };
                    self.pos = token_end;
                    token
                },
                ::core::option::Option::None => {
                    if !self.recover_partial_node_labels {
                        let (_, _, token_end) = self.capture_to_stmt_end_from(content_start);
                        self.pos = token_end;
                        return Some(Err(LexError::with_span(
                            "Unterminated node label (missing `}`)",
                            SourceSpan::new(start, token_end),
                        )));
                    }

                    let (raw_start, raw, token_end) =
                        self.capture_recovery_to_stmt_end_from(content_start);
                    let token = build_partial_node_label_token_from_raw(
                        self.input,
                        "diamond",
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, token_end),
                        &raw,
                        SourceSpan::new(raw_start, token_end),
                        PartialNodeLabelRecovery {
                            #[cfg(feature = "editor-facts")]
                            trigger_span: Some(SourceSpan::new(start, content_start)),
                            #[cfg(any(test, feature = "editor-facts"))]
                            error: LexError::with_span(
                                "Unterminated node label (missing `}`)",
                                SourceSpan::new(start, token_end),
                            ),
                        },
                    );
                    self.pos = token_end;
                    token
                },
            };
            return Some(Ok((start, token, self.pos)));
        }

        if rest.starts_with("(") {
            let content_start = self.pos.wrapping_add(1);
            let end = match self.find_label_end(content_start, ")") {
                Ok(end) => end,
                Err(error) => return Some(Err(error)),
            };
            let token = match end {
                Some(end_start) => {
                    let token_end = ::core::primitive::usize::wrapping_add(end_start, 1);
                    let token = match build_node_label_token(
                        self.input,
                        "round",
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, end_start),
                        #[cfg(feature = "editor-facts")]
                        None,
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            self.pos = token_end;
                            return Some(Err(e));
                        }
                    };
                    self.pos = token_end;
                    token
                },
                ::core::option::Option::None => {
                    if !self.recover_partial_node_labels {
                        let (_, _, token_end) = self.capture_to_stmt_end_from(content_start);
                        self.pos = token_end;
                        return Some(Err(LexError::with_span(
                            "Unterminated node label (missing `)`)",
                            SourceSpan::new(start, token_end),
                        )));
                    }

                    let (raw_start, raw, token_end) =
                        self.capture_recovery_to_stmt_end_from(content_start);
                    let token = build_partial_node_label_token_from_raw(
                        self.input,
                        "round",
                        SourceSpan::new(start, token_end),
                        SourceSpan::new(content_start, token_end),
                        &raw,
                        SourceSpan::new(raw_start, token_end),
                        PartialNodeLabelRecovery {
                            #[cfg(feature = "editor-facts")]
                            trigger_span: Some(SourceSpan::new(start, content_start)),
                            #[cfg(any(test, feature = "editor-facts"))]
                            error: LexError::with_span(
                                "Unterminated node label (missing `)`)",
                                SourceSpan::new(start, token_end),
                            ),
                        },
                    );
                    self.pos = token_end;
                    token
                },
            };
            return Some(Ok((start, token, self.pos)));
        }

        None
    }
}

fn build_node_label_token(
    input: &str,
    shape: &str,
    token_span: SourceSpan,
    content_span: SourceSpan,
    #[cfg(feature = "editor-facts")] trigger_span: Option<SourceSpan>,
) -> std::result::Result<Tok, LexError> {
    let raw = &input[content_span.start..content_span.end];
    let raw_span = content_span;
    build_node_label_token_from_raw(
        input,
        shape,
        token_span,
        content_span,
        raw,
        raw_span,
        #[cfg(feature = "editor-facts")]
        trigger_span,
    )
}

fn build_node_label_token_from_raw(
    _input: &str,
    shape: &str,
    token_span: SourceSpan,
    _content_span: SourceSpan,
    raw: &str,
    raw_span: SourceSpan,
    #[cfg(feature = "editor-facts")] trigger_span: Option<SourceSpan>,
) -> std::result::Result<Tok, LexError> {
    let text = lex::parse_node_label_text(raw).map_err(|mut error| {
        error.span = error.span.or(Some(raw_span));
        error
    })?;
    Ok(Tok::NodeLabel(NodeLabelToken {
        shape: shape.to_string(),
        text: labeled_text_with_spans(text, token_span, raw_span),
        #[cfg(feature = "editor-facts")]
        trigger_span,
        #[cfg(any(test, feature = "editor-facts"))]
        recovery_error: None,
    }))
}

struct PartialNodeLabelRecovery {
    #[cfg(feature = "editor-facts")]
    trigger_span: Option<SourceSpan>,
    #[cfg(any(test, feature = "editor-facts"))]
    error: LexError,
}

#[must_use]
fn build_partial_node_label_token_from_raw(
    _input: &str,
    shape: &str,
    token_span: SourceSpan,
    _content_span: SourceSpan,
    raw: &str,
    raw_span: SourceSpan,
    _recovery: PartialNodeLabelRecovery,
) -> Tok {
    let text = lex::parse_node_label_text(raw).unwrap_or_else(|_| {
        let (text, kind) = parse_label_text(raw);
        LabeledText {
            text,
            kind,
            span: None,
            selection: None,
        }
    });
    Tok::NodeLabel(NodeLabelToken {
        shape: shape.to_string(),
        text: labeled_text_with_spans(text, token_span, raw_span),
        #[cfg(feature = "editor-facts")]
        trigger_span: _recovery.trigger_span,
        #[cfg(any(test, feature = "editor-facts"))]
        recovery_error: Some(_recovery.error),
    })
}

#[must_use]
fn labeled_text_with_spans(
    mut text: LabeledText,
    token_span: SourceSpan,
    content_span: SourceSpan,
) -> LabeledText {
    text.span = Some(token_span);
    text.selection = Some(text.selection.map_or(content_span, |relative| {
        SourceSpan::new(
            content_span.start.wrapping_add(relative.start),
            content_span.start.wrapping_add(relative.end),
        )
    }));
    text
}

#[cfg(all(test, feature = "diagram-flowchart"))]
mod tests {
    use super::*;
    use crate::{SemanticDiagramModel, SemanticParser};

    fn assert_linear_label_scan_work(lexer: &Lexer<'_>, source: &str) {
        assert!(
            lexer.label_scan_work() <= 4 * source.len(),
            "ordinary label scans must be linear: {} steps for {} bytes",
            lexer.label_scan_work(),
            source.len(),
        );
    }

    fn assert_repeated_slanted_label_scan_work(open: &str, close: &str, shape: &str, suffix: &str) {
        let parser = SemanticParser::new();
        let header = "flowchart TD\n";
        let statement = format!("A{open}x{close}\n");
        for repetitions in [64, 128, 256] {
            let source = format!("{header}{}{suffix}", statement.repeat(repetitions));
            let mut lexer = Lexer::new(&source);
            let tokens = lexer
                .by_ref()
                .collect::<Result<Vec<_>, _>>()
                .expect("repeated slanted labels must tokenize");
            let labels = tokens
                .iter()
                .filter_map(|(start, token, end)| match token {
                    Tok::NodeLabel(label) => Some((*start, label, *end)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(labels.len(), repetitions + usize::from(!suffix.is_empty()));
            for (index, (start, label, end)) in labels[..repetitions].iter().enumerate() {
                let expected_start = header.len() + index * statement.len() + 1;
                let expected_end = header.len() + (index + 1) * statement.len() - 1;
                assert_eq!((*start, *end), (expected_start, expected_end));
                assert_eq!(label.shape, shape);
                assert_eq!(label.text.text, "x");
                assert_eq!(label.text.kind, TitleKind::Text);
                assert_eq!(label.text.span, Some(SourceSpan::new(*start, *end)));
                assert_eq!(
                    label.text.selection,
                    Some(SourceSpan::new(
                        *start + open.len(),
                        *start + open.len() + 1
                    )),
                );
                assert!(label.recovery_error.is_none());
            }
            let parsed = parser
                .parse_diagram_sync(&source)
                .expect("repeated definitions of the same node must parse");
            let SemanticDiagramModel::Flowchart(model) = parsed.model else {
                panic!("expected Flowchart model");
            };
            assert_eq!(model.nodes.len(), 1 + usize::from(!suffix.is_empty()));
            assert_eq!(model.nodes[0].id, "A");
            assert_eq!(model.nodes[0].label.as_deref(), Some("x"));
            assert_linear_label_scan_work(&lexer, &source);
        }
    }

    #[test]
    fn ordinary_label_scans_are_linear_with_slash_closers() {
        for (open, shape) in [("[/", "lean_right"), ("[\\", "inv_trapezoid")] {
            assert_repeated_slanted_label_scan_work(open, "/]", shape, "");
        }
    }

    #[test]
    fn ordinary_label_scans_are_linear_with_backslash_closers() {
        for (open, shape) in [("[\\", "lean_left"), ("[/", "trapezoid")] {
            assert_repeated_slanted_label_scan_work(open, "\\]", shape, "");
        }
    }

    #[test]
    fn ordinary_label_scans_are_linear_with_distant_alternate_closers() {
        for (open, close, shape, suffix) in [
            ("[/", "/]", "lean_right", "B[\\y\\]\n"),
            ("[\\", "\\]", "lean_left", "B[/y/]\n"),
        ] {
            assert_repeated_slanted_label_scan_work(open, close, shape, suffix);
        }
    }

    #[test]
    fn ordinary_label_scans_preserve_multiline_utf8_and_quoted_closers() {
        let header = "flowchart TD\r\n";
        for (raw, payload, kind, payload_offset) in [
            (
                "first 雪😀\r\nlast",
                "first 雪😀\r\nlast",
                TitleKind::Text,
                0,
            ),
            (
                "\"first 雪😀 /] \\]\r\nlast\"",
                "first 雪😀 /] \\]\r\nlast",
                TitleKind::String,
                1,
            ),
            (
                "\"`first 雪😀 /] \\]\r\nlast`\"",
                "first 雪😀 /] \\]\r\nlast",
                TitleKind::Markdown,
                2,
            ),
        ] {
            for (open, close, shape, suffix) in [
                ("[/", "/]", "lean_right", "B[\\tail\\]\r\n"),
                ("[\\", "/]", "inv_trapezoid", "B[\\tail\\]\r\n"),
                ("[\\", "\\]", "lean_left", "B[/tail/]\r\n"),
                ("[/", "\\]", "trapezoid", "B[/tail/]\r\n"),
            ] {
                let statement = format!("A{open}{raw}{close}\r\n");
                let source = format!("{header}{}{suffix}", statement.repeat(64));
                let mut lexer = Lexer::new(&source);
                let tokens = lexer
                    .by_ref()
                    .collect::<Result<Vec<_>, _>>()
                    .expect("multiline labels must tokenize");
                let labels = tokens
                    .iter()
                    .filter_map(|(start, token, end)| match token {
                        Tok::NodeLabel(label) => Some((*start, label, *end)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(labels.len(), 65);
                for (index, (start, label, end)) in labels[..64].iter().enumerate() {
                    assert_eq!(*start, header.len() + index * statement.len() + 1);
                    assert_eq!(*end, header.len() + (index + 1) * statement.len() - 2);
                    assert_eq!(label.shape, shape);
                    assert_eq!(label.text.text, payload);
                    assert_eq!(label.text.kind, kind);
                    assert_eq!(label.text.span, Some(SourceSpan::new(*start, *end)));
                    let selection_start = *start + open.len() + payload_offset;
                    let selection =
                        SourceSpan::new(selection_start, selection_start + payload.len());
                    assert_eq!(label.text.selection, Some(selection));
                    assert_eq!(&source[selection.start..selection.end], payload);
                    assert!(label.recovery_error.is_none());
                }
                let parsed = SemanticParser::new()
                    .parse_diagram_sync(&source)
                    .expect("quoted closers must stay inside the multiline payload");
                let SemanticDiagramModel::Flowchart(model) = parsed.model else {
                    panic!("expected Flowchart model");
                };
                assert_eq!(model.nodes.len(), 2);
                assert_eq!(model.nodes[0].label, Some(payload.replace("\r\n", "\n")));
                assert_linear_label_scan_work(&lexer, &source);
            }
        }
    }

    #[cfg(feature = "editor-facts")]
    #[test]
    fn ordinary_label_scans_observe_cancellation_before_materializing_plain_payloads() {
        for (open, close) in [("[/", "/]"), ("[\\", "\\]"), ("[", "]")] {
            for payload in ["x".repeat(32768), "雪😀x".repeat(8192)] {
                let source = format!("flowchart TD\nA{open}{payload}{close}\n");
                for recover in [false, true] {
                    let control = OperationControl::new().for_phase(crate::OperationPhase::Parse);
                    control.cancel_after_checkpoints(0);
                    let mut lexer = if recover {
                        Lexer::recovering(&source)
                    } else {
                        Lexer::new(&source)
                    }
                    .with_control(&control);
                    let tokens = lexer.by_ref().collect::<Vec<_>>();
                    assert!(tokens.iter().any(|item| item.is_err()));
                    assert!(
                        tokens
                            .iter()
                            .all(|item| !matches!(item, Ok((_, Tok::NodeLabel(_), _))))
                    );
                    assert!(control.is_cancelled());
                    assert_eq!(lexer.label_scan_work(), 4096);
                    assert!(lexer.next().is_none());
                }
            }
        }
    }

    #[cfg(feature = "editor-facts")]
    fn assert_unterminated_node_label_scan_work(recover: bool) {
        let header = "flowchart TD\n";
        for (open, shape) in [
            ("[/", "lean_right"),
            ("[\\", "inv_trapezoid"),
            ("[", "square"),
            ("(", "round"),
            ("{", "diamond"),
            ("[[", "subroutine"),
            ("{{", "hexagon"),
            ("((", "circle"),
            ("(((", "doublecircle"),
            ("(-", "ellipse"),
            ("([", "stadium"),
            ("[(", "cylinder"),
            (">", "odd"),
        ] {
            let statement = format!("A{open}x\n");
            for repetitions in [64, 128, 256] {
                let source = format!("{header}{}B --> C\n", statement.repeat(repetitions));
                let mut lexer = if recover {
                    Lexer::recovering(&source)
                } else {
                    Lexer::new(&source)
                };
                let mut errors = Vec::new();
                let mut labels = Vec::new();
                let mut ids = Vec::new();
                for item in lexer.by_ref() {
                    match item {
                        Ok((_, Tok::Id(id), _)) => ids.push(id),
                        Ok((start, Tok::NodeLabel(label), end)) => {
                            assert!(recover);
                            assert_eq!(label.shape, shape);
                            assert_eq!(label.text.text, "x");
                            assert_eq!(label.text.kind, TitleKind::Text);
                            assert_eq!(label.text.span, Some(SourceSpan::new(start, end)));
                            assert_eq!(
                                label.text.selection,
                                Some(SourceSpan::new(start + open.len(), end)),
                            );
                            errors.push(label.recovery_error.expect("incomplete label error"));
                            labels.push((start, end));
                        }
                        Err(error) => {
                            assert!(!recover, "recovery must emit a partial node label: {error}");
                            errors.push(error);
                        }
                        _ => {}
                    }
                }
                assert_eq!(errors.len(), repetitions);
                assert_eq!(labels.len(), if recover { repetitions } else { 0 });
                assert_eq!(ids.len(), repetitions + 2);
                assert!(ids[..repetitions].iter().all(|id| id == "A"));
                assert_eq!(&ids[repetitions..], &["B", "C"]);
                for (index, error) in errors.iter().enumerate() {
                    let start = header.len() + index * statement.len() + 1;
                    let end = header.len() + (index + 1) * statement.len() - 1;
                    assert!(error.message.starts_with("Unterminated node label"));
                    assert_eq!(error.span, Some(SourceSpan::new(start, end)));
                    if recover {
                        assert_eq!(labels[index], (start, end));
                    }
                }
                assert!(SemanticParser::new().parse_diagram_sync(&source).is_err());
                assert_linear_label_scan_work(&lexer, &source);
            }
        }
    }

    #[cfg(feature = "editor-facts")]
    #[test]
    fn ordinary_label_scans_are_linear_after_strict_unterminated_labels() {
        assert_unterminated_node_label_scan_work(false);
    }

    #[cfg(feature = "editor-facts")]
    #[test]
    fn ordinary_label_scans_are_linear_after_recovered_unterminated_labels() {
        assert_unterminated_node_label_scan_work(true);
    }
}
