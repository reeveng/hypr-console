use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
use merman_model::source::SourceSpan;

#[must_use]
pub(crate) fn line_content_end(source: &str, end: usize) -> usize {
    let end_2 = end.min(source.len());

    match end_2.checked_sub(1)
        .reject(|index| source.as_bytes().get(*index) != Some(&b'\r')) {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => end_2,
    }
}

#[allow(
    dead_code,
    reason = "Shared parser facilities have different consumers in each family selection."
)]
#[must_use]
pub(crate) fn has_ascii_separator(source: &str, start: usize, end: usize) -> bool {
    source.get(start..end).is_some_and(|slice| {
        !slice.is_empty() && slice.as_bytes().iter().all(u8::is_ascii_whitespace)
    })
}

#[allow(
    dead_code,
    reason = "Shared parser facilities have different consumers in each family selection."
)]
#[must_use]
pub(crate) fn trailing_ascii_whitespace_slot(
    source: &str,
    start: usize,
    end: usize,
) -> Option<SourceSpan> {
    let end_2 = line_content_end(source, end);
    let slice = source.get(start..end_2)?;
    (!slice.is_empty() && slice.as_bytes().last().is_some_and(u8::is_ascii_whitespace))
        .then_some(SourceSpan::new(end_2, end_2))
}

#[allow(
    dead_code,
    reason = "Shared parser facilities have different consumers in each family selection."
)]
#[must_use]
pub(crate) fn source_value_span(source: &str, span: SourceSpan, value: &str) -> Option<SourceSpan> {
    let slice = source.get(span.start..span.end)?;
    let relative_start = slice.find(value)?;
    Some(SourceSpan::new(
        span.start.wrapping_add(relative_start),
        span.start.wrapping_add(relative_start).wrapping_add(value.len()),
    ))
}

#[allow(
    dead_code,
    reason = "Shared parser facilities have different consumers in each family selection."
)]
#[must_use]
pub(crate) fn keyword_value_span(
    source: &str,
    statement_start: usize,
    statement_end: usize,
    keyword: &str,
) -> Option<SourceSpan> {
    let raw = source.get(statement_start..statement_end)?;
    let trimmed = raw.trim_start();
    let leading = raw.len().within_limits_subtract(trimmed.len());
    let keyword_source = trimmed.get(..keyword.len())?;

    if !keyword_source.eq_ignore_ascii_case(keyword) {
        return None;
    }

    let after_keyword = trimmed.get(keyword.len()..)?;

    if after_keyword
        .chars()
        .next()
        .is_some_and(|ch| !ch.is_whitespace())
    {
        return None;
    }

    let whitespace = after_keyword
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .map(char::len_utf8)
        .sum::<usize>();
    let value_start = (::core::num::Wrapping((::core::num::Wrapping(statement_start) + ::core::num::Wrapping(leading)).0) + ::core::num::Wrapping(keyword.len())).0.wrapping_add(whitespace);
    let value_len = after_keyword[whitespace..]
        .chars()
        .take_while(|ch| !ch.is_whitespace())
        .map(char::len_utf8)
        .sum::<usize>();
    Some(SourceSpan::new(value_start, value_start.wrapping_add(value_len)))
}

#[cfg(all(
    feature = "editor-facts",
    any(feature = "diagram-packet", feature = "diagram-radar")
))]
pub(crate) fn recovery_fallback_span(source: &str) -> SourceSpan {
    let mut line_start = 0;
    for segment in source.split_inclusive('\n') {
        let line = segment.strip_suffix('\n').unwrap_or(segment);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            let start = line_start + line.find(trimmed).unwrap_or_default();
            return SourceSpan::new(start, start + trimmed.len());
        }
        line_start += segment.len();
    }
    SourceSpan::new(source.len(), source.len())
}
