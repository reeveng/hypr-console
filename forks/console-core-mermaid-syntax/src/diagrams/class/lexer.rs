use std::collections::VecDeque;

use super::MERMAID_DOM_ID_PREFIX;
use crate::diagrams::{
    jison_unicode::is_mermaid_unicode_text,
    scan::{
        ScanStep, TokenScanner, consume_line_ending, is_ecmascript_inline_whitespace,
        is_ecmascript_whitespace,
    },
};

#[derive(Debug, Clone)]
pub(crate) enum Tok {
    Newline,

    ClassDiagram,

    Direction(String),

    ClassKw,
    NamespaceKw,

    Note,
    NoteFor,

    CssClass,
    StyleKw,
    ClassDefKw,
    ClickKw,
    LinkKw,
    CallbackKw,
    HrefKw,
    CallKw,

    StructStart,
    StructStop,

    SquareStart,
    SquareStop,

    AnnotationStart,
    AnnotationStop,

    StyleSeparator,

    Ext,
    Dep,
    Comp,
    Agg,
    Lollipop,
    Line,
    DottedLine,

    Label(String),
    Str(String),
    Name(String),
    Member(String),
    RestOfLine(String),
    LinkTarget(String),
    CallbackName(String),
    CallbackArgs(String),

    AccTitle(String),
    AccDescr(String),
    AccDescrMultiline(String),
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub(crate) struct LexError {
    pub message: String,
    pub span: crate::SourceSpan,
    #[cfg(feature = "editor-facts")]
    pub expected_syntax: Option<crate::EditorExpectedSyntax>,
}

impl LexError {
    #[must_use]
    fn new(message: impl Into<String>, span: crate::SourceSpan) -> Self {
        Self {
            message: <_ as ::core::convert::Into<::std::string::String>>::into(message),
            span,
            #[cfg(feature = "editor-facts")]
            expected_syntax: None,
        }
    }

    #[cfg(feature = "editor-facts")]
    fn expecting(mut self, kind: crate::EditorExpectedSyntaxKind, span: crate::SourceSpan) -> Self {
        self.expected_syntax = Some(crate::EditorExpectedSyntax::new(kind, span));
        self
    }
}

impl crate::error::ParseErrorSourceSpan for LexError {
    fn source_span(&self) -> Option<crate::SourceSpan> {
        Some(self.span)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Default,
    AfterClass,
    ClassBody,
    LineNeedId,
    LineRest,
    ClickNeedId,
    ClickAfterId,
    ClickNeedCallbackName,
    ClickAfterCallbackName,
}

pub(super) struct Lexer<'input> {
    input: &'input str,
    pos: usize,
    pending: VecDeque<(usize, Tok, usize)>,
    mode: Mode,
}

impl<'input> Lexer<'input> {
    #[must_use]
    pub(super) fn new(input: &'input str) -> Self {
        Self {
            input,
            pos: 0,
            pending: VecDeque::new(),
            mode: Mode::Default,
        }
    }

    #[must_use]
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.input[self.pos..].chars().next()?;

        match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        Some(ch)
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.input[self.pos..].chars().next() {
            if !is_ecmascript_inline_whitespace(ch) {
                break;
            }

            match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }
    }

    #[must_use]
    fn starts_with(&self, s: &str) -> bool {
        self.input[self.pos..].starts_with(s)
    }

    #[must_use]
    fn starts_with_word(&self, s: &str) -> bool {
        if !self.starts_with(s) {
            return false;
        }

        let after = self.pos.wrapping_add(s.len());

        if after >= self.input.len() {
            return true;
        }

        let next = self.input[after..].chars().next();
        next.is_some_and(|ch| {
            is_ecmascript_whitespace(ch) || matches!(ch, '{' | '}' | '[' | ']' | '"' | '`' | ':')
        })
    }

    fn read_to_newline(&mut self) -> String {
        let start = self.pos;

        while let Some(b) = self.peek() {
            if matches!(b, b'\r' | b'\n') {
                break;
            }

            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        self.input[start..self.pos].to_string()
    }

    fn lex_newline(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;
        self.pos = consume_line_ending(self.input, self.pos)?;

        while let Some(end) = consume_line_ending(self.input, self.pos) {
            self.pos = end;
        }

        if self.mode == Mode::AfterClass {
            self.mode = Mode::Default;
        }

        Some((start, Tok::Newline, self.pos))
    }

    fn lex_comment(&mut self) -> bool {
        if self.starts_with("%%") {
            let _ = self.read_to_newline();
            return true;
        }

        false
    }

    fn lex_acc_title(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;

        if !self.starts_with("accTitle") {
            return None;
        }

        let after = self.pos.wrapping_add("accTitle".len());
        let rest = &self.input[after..];
        let colon = rest.find(':')?;
        let colon_2 = after.wrapping_add(colon);
        self.pos = colon_2.wrapping_add(1);
        let value = self.read_to_newline();
        Some((start, Tok::AccTitle(value.trim().to_string()), self.pos))
    }

    fn lex_acc_descr(&mut self) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.starts_with("accDescr") {
            return None;
        }

        let after = self.pos.wrapping_add("accDescr".len());
        let rest = &self.input[after..];
        let rest_trim = rest.trim_start();

        if rest_trim.starts_with('{') {
            let consumed_ws = rest.len().wrapping_sub(rest_trim.len());
            let opening = after.wrapping_add(consumed_ws);
            self.pos = opening.wrapping_add(1);

            let Some(end_rel) = self.input[self.pos..].find('}') else {
                self.pos = self.input.len();
                return Some(Err(LexError::new(
                    "Unterminated accDescr block; missing '}'",
                    crate::SourceSpan::new(opening, opening.wrapping_add(1)),
                )));
            };

            let closing = self.pos.wrapping_add(end_rel);
            let body = self.input[self.pos..self.pos.wrapping_add(end_rel)].to_string();
            self.pos = closing.wrapping_add(1);
            return Some(Ok((
                start,
                Tok::AccDescrMultiline(body.trim().to_string()),
                self.pos,
            )));
        }

        let colon = rest.find(':')?;
        let colon_2 = after.wrapping_add(colon);
        self.pos = colon_2.wrapping_add(1);
        let value = self.read_to_newline();
        Some(Ok((
            start,
            Tok::AccDescr(value.trim().to_string()),
            self.pos,
        )))
    }

    fn lex_keyword(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;

        if self.starts_with_word("classDiagram-v2") {
            match ("classDiagram-v2".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::ClassDiagram, self.pos));
        }

        if self.starts_with_word("classDiagram") {
            match ("classDiagram".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::ClassDiagram, self.pos));
        }

        if self.starts_with_word("namespace") {
            match ("namespace".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::NamespaceKw, self.pos));
        }

        if self.starts_with_word("class") {
            match ("class".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            self.mode = Mode::AfterClass;
            return Some((start, Tok::ClassKw, self.pos));
        }

        if self.starts_with("note for") {
            match ("note for".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::NoteFor, self.pos));
        }

        if self.starts_with_word("note") {
            match ("note".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::Note, self.pos));
        }

        if self.starts_with_word("cssClass") {
            match ("cssClass".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::CssClass, self.pos));
        }

        if self.starts_with_word("style") {
            match ("style".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            self.mode = Mode::LineNeedId;
            return Some((start, Tok::StyleKw, self.pos));
        }

        if self.starts_with_word("classDef") {
            match ("classDef".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            self.mode = Mode::LineNeedId;
            return Some((start, Tok::ClassDefKw, self.pos));
        }

        if self.starts_with_word("click") {
            match ("click".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            self.mode = Mode::ClickNeedId;
            return Some((start, Tok::ClickKw, self.pos));
        }

        if self.starts_with_word("link") {
            match ("link".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::LinkKw, self.pos));
        }

        if self.starts_with_word("callback") {
            match ("callback".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::CallbackKw, self.pos));
        }

        if self.starts_with_word("href") {
            match ("href".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some((start, Tok::HrefKw, self.pos));
        }

        None
    }

    fn lex_direction(&mut self) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;

        if !self.starts_with_word("direction") {
            return None;
        }

        match ("direction".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        self.skip_ws();
        let direction_start = self.pos;

        while let Some(ch) = self.input[self.pos..].chars().next() {
            if is_ecmascript_whitespace(ch) || ch == ';' {
                break;
            }

            match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        let direction_end = self.pos;
        let _ = self.read_to_newline();
        let direction = &self.input[direction_start..direction_end];
        let selection = crate::SourceSpan::new(direction_start, direction_end);
        let dir = if direction == "TB" {
            "TB"
        } else if direction == "BT" {
            "BT"
        } else if direction == "LR" {
            "LR"
        } else if direction == "RL" {
            "RL"
        } else {
            let error = LexError::new("invalid class direction", selection);
            #[cfg(feature = "editor-facts")]
            let error = error.expecting(
                crate::EditorExpectedSyntaxKind::CardinalDirectionValue,
                selection,
            );
            return Some(Err(error));
        };
        Some(Ok((start, Tok::Direction(dir.to_string()), self.pos)))
    }

    fn lex_link_target(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;

        for t in ["_self", "_blank", "_parent", "_top"] {
            if self.starts_with_word(t) {
                match (t.len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                return Some((start, Tok::LinkTarget(t.to_string()), self.pos));
            }
        }

        None
    }

    fn lex_click_call(&mut self) -> Option<(usize, Tok, usize)> {
        if self.mode != Mode::ClickAfterId {
            return None;
        }

        if self.starts_with_word("call") {
            let start = self.pos;

            match ("call".len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            self.mode = Mode::ClickNeedCallbackName;
            return Some((start, Tok::CallKw, self.pos));
        }

        None
    }

    fn lex_callback_name(&mut self) -> Option<(usize, Tok, usize)> {
        if self.mode != Mode::ClickNeedCallbackName {
            return None;
        }

        self.skip_ws();
        let start = self.pos;
        let bytes = self.input.as_bytes();
        let mut end = self.pos;

        while end < self.input.len() {
            let b = bytes[end];

            if b.is_ascii_whitespace() || b == b'\n' || b == b'(' {
                break;
            }

            end = end.wrapping_add(1);
        }

        if end == self.pos {
            return None;
        }

        let s = self.input[self.pos..end].to_string();
        self.pos = end;
        self.mode = Mode::ClickAfterCallbackName;
        Some((start, Tok::CallbackName(s), self.pos))
    }

    fn lex_callback_args(&mut self) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        if self.mode != Mode::ClickAfterCallbackName {
            return None;
        }

        let start = self.pos;
        let checked_value = self.peek()?;

        match checked_value {
            b'(' => {},
            _ => {
                return None;
            },
        }

        match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        let Some(end_rel) = self.input[self.pos..].find(')') else {
            let error = LexError::new(
                "Unterminated callback arguments; missing ')'",
                crate::SourceSpan::new(start, self.pos),
            );
            #[cfg(feature = "editor-facts")]
            let error = error.expecting(
                crate::EditorExpectedSyntaxKind::Payload,
                crate::SourceSpan::new(start, self.pos),
            );
            return Some(Err(error));
        };

        let args = self.input[self.pos..self.pos.wrapping_add(end_rel)].trim().to_string();
        self.pos = self.pos.wrapping_add(end_rel).wrapping_add(1);
        self.mode = Mode::ClickAfterId;
        Some(Ok((start, Tok::CallbackArgs(args), self.pos)))
    }

    fn lex_rest_of_line(&mut self) -> Option<(usize, Tok, usize)> {
        if self.mode != Mode::LineRest {
            return None;
        }

        let start = self.pos;
        let s = self.read_to_newline();
        self.mode = Mode::Default;
        Some((start, Tok::RestOfLine(s.trim().to_string()), self.pos))
    }

    fn lex_punct(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;
        let checked_value = self.peek()?;

        match checked_value {
            b'{' => {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                if self.mode == Mode::AfterClass {
                    self.mode = Mode::ClassBody;
                }

                Some((start, Tok::StructStart, self.pos))
            }
            b'}' => {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                if self.mode == Mode::ClassBody {
                    self.mode = Mode::Default;
                }

                Some((start, Tok::StructStop, self.pos))
            }

            b'[' => {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                Some((start, Tok::SquareStart, self.pos))
            }
            b']' => {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                Some((start, Tok::SquareStop, self.pos))
            }
            b'<' => {
                if self.input[self.pos..].starts_with("<<") {
                    match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    return Some((start, Tok::AnnotationStart, self.pos));
                }

                if self.input[self.pos..].starts_with("<|") {
                    match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    return Some((start, Tok::Ext, self.pos));
                }

                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                Some((start, Tok::Dep, self.pos))
            }
            b'>' => {
                if self.input[self.pos..].starts_with(">>") {
                    match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    return Some((start, Tok::AnnotationStop, self.pos));
                }

                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                Some((start, Tok::Dep, self.pos))
            }
            b'|' => {
                if self.input[self.pos..].starts_with("|>") {
                    match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    return Some((start, Tok::Ext, self.pos));
                }

                None
            }
            b'(' => {
                if self.input[self.pos..].starts_with("()") {
                    match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    return Some((start, Tok::Lollipop, self.pos));
                }

                None
            }
            b'*' => {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                Some((start, Tok::Comp, self.pos))
            }
            b'o' => {
                let next = self.input.as_bytes().get(self.pos.wrapping_add(1)).copied();

                if matches!(next, Some(b'-' | b'.' | b' ' | b'\t') | None) {
                    match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    Some((start, Tok::Agg, self.pos))
                } else {
                    None
                }
            }
            b'.' => {
                if self.input[self.pos..].starts_with("..") {
                    match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    Some((start, Tok::DottedLine, self.pos))
                } else {
                    None
                }
            }
            b'-' => {
                if self.input[self.pos..].starts_with("--") {
                    match (2, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    Some((start, Tok::Line, self.pos))
                } else {
                    None
                }
            }
            b':' => {
                if self.input[self.pos..].starts_with(":::") {
                    match (3, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    Some((start, Tok::StyleSeparator, self.pos))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn lex_label(&mut self) -> Option<(usize, Tok, usize)> {
        let start = self.pos;
        let checked_value = self.peek()?;

        match checked_value {
            b':' => {},
            _ => {
                return None;
            },
        }

        if self.input[self.pos..].starts_with(":::") {
            return None;
        }

        match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        let s = self.read_to_newline();
        Some((start, Tok::Label(format!(":{}", s)), self.pos))
    }

    fn lex_str(&mut self) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        let start = self.pos;
        let checked_value = self.peek()?;

        match checked_value {
            b'"' => {},
            _ => {
                return None;
            },
        }

        match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        let Some(rel_end) = self.input[self.pos..].find('"') else {
            return Some(Err(LexError::new(
                "Unterminated string literal; missing '\"'",
                crate::SourceSpan::new(start, self.pos),
            )));
        };

        let s = self.input[self.pos..self.pos.wrapping_add(rel_end)].to_string();
        self.pos = self.pos.wrapping_add(rel_end).wrapping_add(1);
        Some(Ok((start, Tok::Str(s), self.pos)))
    }

    fn lex_name(&mut self) -> Option<(usize, Tok, usize)> {
        if self.mode == Mode::ClassBody {
            return None;
        }

        let start = self.pos;
        let checked_value = self.peek()?;

        match checked_value {
            b'`' => {
                match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                let Some(rel_end) = self.input[self.pos..].find('`') else {
                    let s = self.input[self.pos..].to_string();
                    self.pos = self.input.len();
                    return Some((start, Tok::Name(s), self.pos));
                };

                let s = self.input[self.pos..self.pos.wrapping_add(rel_end)].to_string();
                self.pos = self.pos.wrapping_add(rel_end).wrapping_add(1);

                if self.mode == Mode::LineNeedId {
                    self.mode = Mode::LineRest;
                }

                if self.mode == Mode::ClickNeedId {
                    self.mode = Mode::ClickAfterId;
                }

                let s_2 = if s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    format!("{MERMAID_DOM_ID_PREFIX}{s}")
                } else {
                    s
                };
                return Some((start, Tok::Name(s_2), self.pos));
            },
            _ => {},
        }

        let bytes = self.input.as_bytes();
        let mut end = self.pos;

        while end < self.input.len() {
            let b = bytes[end];

            if b == b'~'
                && let Some(close) = self.input[end.wrapping_add(1)..].find('~')
            {
                match (::core::primitive::usize::wrapping_add(close, 2), &mut end) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            if b.is_ascii_whitespace()
                || b == b'\n'
                || b == b'{'
                || b == b'}'
                || b == b'['
                || b == b']'
                || b == b'"'
                || b == b','
            {
                break;
            }

            match b {
                b':' => {
                    break;
                },
                _ => {},
            }

            if b == b'<' || b == b'>' {
                break;
            }

            if b == b'.' && match <[_]>::get(&*bytes, end.wrapping_add(1)) { ::core::option::Option::Some(&checked_element) => checked_element == b'.', ::core::option::Option::None => false } {
                break;
            }

            if b == b'-' && match <[_]>::get(&*bytes, end.wrapping_add(1)) { ::core::option::Option::Some(&checked_element) => checked_element == b'-', ::core::option::Option::None => false } {
                break;
            }

            if !b.is_ascii() {
                let ch = self.input[end..].chars().next()?;

                if !is_mermaid_unicode_text(ch) {
                    break;
                }

                match (ch.len_utf8(), &mut end) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            end = end.wrapping_add(1);
        }

        if end == start {
            return None;
        }

        let mut s = self.input[start..end].to_string();

        if s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            s = format!("{MERMAID_DOM_ID_PREFIX}{s}");
        }

        self.pos = end;

        if self.mode == Mode::LineNeedId {
            self.mode = Mode::LineRest;
        }

        if self.mode == Mode::ClickNeedId {
            self.mode = Mode::ClickAfterId;
        }

        Some((start, Tok::Name(s), self.pos))
    }

    fn lex_member(&mut self) -> Option<std::result::Result<(usize, Tok, usize), LexError>> {
        if self.mode != Mode::ClassBody {
            return None;
        }

        if self.peek() == Some(b'}') {
            return None;
        }

        if self.peek() == Some(b'{') {
            let start = self.pos;

            match (1, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some(Err(LexError::new(
                "Unexpected '{' inside class body",
                crate::SourceSpan::new(start, self.pos),
            )));
        }

        let start = self.pos;
        let s = self.read_to_newline();
        Some(Ok((start, Tok::Member(s.trim_end().to_string()), self.pos)))
    }

    fn emit(
        &mut self,
        token: (usize, Tok, usize),
    ) -> ScanStep<std::result::Result<(usize, Tok, usize), LexError>> {
        ScanStep::Emit(Ok(token))
    }

    fn emit_result(
        &mut self,
        token: std::result::Result<(usize, Tok, usize), LexError>,
    ) -> ScanStep<std::result::Result<(usize, Tok, usize), LexError>> {
        ScanStep::Emit(token)
    }
}

impl TokenScanner for Lexer<'_> {
    type Event = std::result::Result<(usize, Tok, usize), LexError>;

    fn scan_step(&mut self) -> ScanStep<Self::Event> {
        match self.pending.pop_front() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        self.skip_ws();

        if self.pos >= self.input.len() {
            if self.mode == Mode::ClassBody {
                self.mode = Mode::Default;
                return ScanStep::Emit(Err(LexError::new(
                    "EOF inside class body",
                    crate::SourceSpan::new(self.pos, self.pos),
                )));
            }

            return ScanStep::End;
        }

        if self.lex_comment() {
            return ScanStep::Skip;
        }

        match self.lex_rest_of_line() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_click_call() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        if self.mode == Mode::ClassBody
            && let Some(end) = consume_line_ending(self.input, self.pos)
        {
            self.pos = end;
            return ScanStep::Skip;
        }

        match self.lex_callback_name() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_link_target() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_member() {
            Some(tok) => {
                return self.emit_result(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_newline() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_acc_title() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_acc_descr() {
            Some(tok) => {
                return self.emit_result(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_direction() {
            Some(tok) => {
                return self.emit_result(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_keyword() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_callback_args() {
            Some(tok) => {
                return self.emit_result(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_punct() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_label() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_str() {
            Some(tok) => {
                return self.emit_result(tok);
            },
            ::core::option::Option::None => {},
        }

        match self.lex_name() {
            Some(tok) => {
                return self.emit(tok);
            },
            ::core::option::Option::None => {},
        }

        let start = self.pos;
        let _ = self.bump();
        ScanStep::Emit(Err(LexError::new(
            format!("Unexpected character at {start}"),
            crate::SourceSpan::new(start, self.pos),
        )))
    }
}

impl Iterator for Lexer<'_> {
    type Item = <Self as TokenScanner>::Event;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_token()
    }
}

#[cfg(test)]
mod tests {
    use console_core_iteration::reject::*;
    use super::Lexer;

    #[test]
    fn cancellation_interrupts_skipped_comments_inside_a_class_body() {
        let input = format!(
            "classDiagram\nclass A {{\n{}}}\n",
            "%% comment\n".repeat(1_024)
        );
        let mut lexer = Lexer::new(&input);
        let control = crate::OperationControl::new();
        control.cancel_after_checkpoints(1);
        let error = crate::diagrams::scan::collect_lexical_events(&mut lexer, &control)
            .expect_err("skipped comments must observe cancellation before the closing brace");
        assert_eq!(error.reason, crate::CancelReason::Requested);
        assert!(lexer.pos > 0 && lexer.pos < input.len());
    }

    #[test]
    fn unterminated_class_body_emits_its_eof_error_once() {
        let events: Vec<_> = Lexer::new("classDiagram\nclass A {\nmember\n")
            .take(16)
            .collect();
        assert!(events.len() < 16, "EOF must terminate after its diagnostic");
        assert_eq!(events.iter().reject(|event| !event.is_err()).count(), 1);
    }

    #[test]
    fn unexpected_class_body_brace_is_consumed_before_recovery() {
        let events: Vec<_> = Lexer::new("classDiagram\nclass A {\n{\n}\nclass B\n")
            .take(32)
            .collect();
        assert!(
            events.len() < 32,
            "recovery must consume the rejected brace"
        );
        assert_eq!(events.iter().reject(|event| !event.is_err()).count(), 1);
        assert!(
            events.iter().any(|event| {
                matches!(event, Ok((_, super::Tok::Name(name), _)) if name == "B")
            })
        );
    }
}
