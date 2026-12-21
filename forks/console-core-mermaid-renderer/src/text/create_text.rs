//! Mermaid `createText` tokenization shared by measurement and SVG emission.

use super::is_ecmascript_whitespace;

pub(crate) struct NonMarkdownSvgWords<'a> {
    line: &'a str,
    offset: usize,
    closing_angle_exhausted: bool,
}

impl<'a> NonMarkdownSvgWords<'a> {
    #[must_use]
    fn new(line: &'a str) -> Self {
        Self {
            line,
            offset: 0,
            closing_angle_exhausted: false,
        }
    }
}

impl<'a> Iterator for NonMarkdownSvgWords<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        while self.offset < self.line.len() {
            let rest = &self.line[self.offset..];
            let character = rest
                .chars()
                .next()
                .expect("an in-bounds UTF-8 offset starts with a character");

            match character {
                '<' => {
                    if !self.closing_angle_exhausted {
                        if let Some(relative_end) = rest[1..].find('>') {
                            let end = ::core::primitive::usize::wrapping_add(relative_end, 1);

                            if end > 1 {
                                let token = &rest[..=end];

                                match (end.wrapping_add(1), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                                return Some(token);
                            }
                        } else {



                            self.closing_angle_exhausted = true;
                        }
                    }

                    match (character.len_utf8(), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                    continue;
                },
                _ => {},
            }

            if character == '>' || is_ecmascript_whitespace(character) {
                match (character.len_utf8(), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            let start = self.offset;

            match (character.len_utf8(), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            'inner_while_2: while self.offset < self.line.len() {
                let next = self.line[self.offset..]
                    .chars()
                    .next()
                    .expect("an in-bounds UTF-8 offset starts with a character");

                if next == '<' || next == '>' || is_ecmascript_whitespace(next) {
                    break 'inner_while_2;
                }

                match (next.len_utf8(), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
            }

            return Some(&self.line[start..self.offset]);
        }

        None
    }
}

#[must_use]
pub(crate) fn non_markdown_svg_words(line: &str) -> NonMarkdownSvgWords<'_> {
    NonMarkdownSvgWords::new(line)
}

#[cfg(test)]
mod tests {
    use super::non_markdown_svg_words;

    #[test]
    fn tokenizer_matches_mermaid_non_markdown_word_boundaries() {
        let words =
            non_markdown_svg_words(" <strong>A\tB\u{00A0}C\u{2000}D</strong> x <em>E F</em> y ")
                .collect::<Vec<_>>();

        assert_eq!(
            words,
            [
                "<strong>",
                "A",
                "B",
                "C",
                "D",
                "</strong>",
                "x",
                "<em>",
                "E",
                "F",
                "</em>",
                "y",
            ]
        );
    }

    #[test]
    fn tokenizer_keeps_next_line_control_inside_a_word() {
        assert_eq!(
            non_markdown_svg_words("A\u{0085}B").collect::<Vec<_>>(),
            ["A\u{0085}B"]
        );
    }

    #[test]
    fn tokenizer_skips_unmatched_angle_delimiters_like_the_upstream_regex() {
        assert_eq!(
            non_markdown_svg_words("<> <open tail end").collect::<Vec<_>>(),
            ["open", "tail", "end"]
        );
    }

    #[test]
    fn tokenizer_keeps_many_unmatched_angle_delimiters_linear() {
        let mut input = "< ".repeat(8_192);
        input.push_str("tail");

        assert_eq!(non_markdown_svg_words(&input).collect::<Vec<_>>(), ["tail"]);
    }
}
