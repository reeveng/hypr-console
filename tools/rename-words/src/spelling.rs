//! Spelling applies to individual words, even in a local or a compound name.
//! The lexer keeps literals, including protocol keys and installed paths, out.

use crate::lexing::{blank, identifiers};
use crate::vocabulary::Vocabulary;

impl Vocabulary {
    fn corrected(&self, name: &str) -> Option<String> {
        let bytes = name.as_bytes();
        let mut start = 0;
        let mut copied = 0;
        let mut corrected = String::new();

        // The lexer supplies ASCII names. Split before a capital in BookCover
        // and before the last capital of an initialism in PDFReader.
        for end in 1..=bytes.len() {
            let previous = bytes[end - 1];
            let boundary = match bytes.get(end) {
                None => true,
                Some(next) if !previous.is_ascii_alphabetic() || !next.is_ascii_alphabetic() => true,
                Some(next) => next.is_ascii_uppercase()
                    && (previous.is_ascii_lowercase() || bytes.get(end + 1).is_some_and(u8::is_ascii_lowercase)),
            };
            if !boundary {
                continue;
            }
            if let Some(replacement) = self.spellings.get(&name[start..end]) {
                corrected.push_str(&name[copied..start]);
                corrected.push_str(replacement);
                copied = end;
            }
            start = end;
        }

        if copied == 0 {
            return None;
        }
        corrected.push_str(&name[copied..]);
        Some(corrected)
    }

    pub fn spelling_errors(&self, file: &str, src: &str) -> Vec<String> {
        let mut errors = Vec::new();
        let code = blank(src);

        for (index, (line, original)) in code.lines().zip(src.lines()).enumerate() {
            for (offset, name) in identifiers(line) {
                let Some(new) = self.corrected(name) else { continue };
                if self.kept_at(name, file) {
                    continue;
                }
                let line_number = index + 1;
                let column = original[..offset].chars().count() + 1;
                errors.push(format!("{file}:{line_number}:{column}: error: use `{new}` instead of `{name}`"));
            }
        }
        errors
    }
}
