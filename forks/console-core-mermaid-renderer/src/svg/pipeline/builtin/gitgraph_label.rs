use console_core_iteration::reject::*;
use crate::Result;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};

use super::util::{extract_quoted_attr, find_tag_end, set_or_insert_quoted_attr};
use crate::DiagramFamilyId;
use crate::svg::pipeline::{SvgPostprocessContext, SvgPostprocessor};

#[derive(Debug, Clone, Copy, Default)]
pub struct GitGraphBranchLabelBaselinePostprocessor;

impl SvgPostprocessor for GitGraphBranchLabelBaselinePostprocessor {
    fn name(&self) -> &'static str {
        "gitgraph-branch-label-baseline"
    }

    fn process<'a>(
        &self,
        svg: Cow<'a, str>,
        ctx: &SvgPostprocessContext<'_>,
    ) -> Result<Cow<'a, str>> {
        if ctx.family_id() != Some(DiagramFamilyId::GIT_GRAPH) || !svg.contains("branch-label") {
            return Ok(svg);
        }

        let adjusted = center_gitgraph_branch_label_text(svg.as_ref());

        if adjusted == svg.as_ref() {
            Ok(svg)
        } else {
            Ok(Cow::Owned(adjusted))
        }
    }
}

#[must_use]
fn center_gitgraph_branch_label_text(svg: &str) -> String {
    let mut centers = collect_branch_label_centers(svg);

    if centers.is_empty() {
        return svg.to_string();
    }

    let mut out = String::with_capacity(svg.len());
    let mut scan_cursor = 0usize;
    let mut copied_until = 0usize;
    let mut changed = false;

    while let Some(rel_start) = svg[scan_cursor..].find("<g") {
        let start = scan_cursor.wrapping_add(rel_start);

        let open_end = {
            let optional_open_end = find_tag_end(svg, start);

            match optional_open_end {
                Some(matched_open_end) => matched_open_end,
                ::core::option::Option::None => break,
            }
        };

        let tag = &svg[start..=open_end];

        let Some(label_index) = branch_label_index_from_group_tag(tag) else {
            scan_cursor = ::core::primitive::usize::wrapping_add(open_end, 1);
            continue;
        };

        let Some(center_y) = centers.get_mut(&label_index).and_then(VecDeque::pop_front) else {
            scan_cursor = ::core::primitive::usize::wrapping_add(open_end, 1);
            continue;
        };

        let group_y = match extract_attr(tag, "transform")
            .and_then(parse_translate_y) {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 0.0,
        };
        let text_y = center_y - group_y;

        let Some(group_close) = svg[::core::primitive::usize::wrapping_add(open_end, 1)..]
            .find("</g>")
            .map(|rel| ::core::primitive::usize::wrapping_add(open_end, 1).wrapping_add(rel))
        else {
            scan_cursor = ::core::primitive::usize::wrapping_add(open_end, 1);
            continue;
        };

        let Some((text_start, text_end)) = find_first_text_span(svg, ::core::primitive::usize::wrapping_add(open_end, 1)) else {
            scan_cursor = ::core::primitive::usize::wrapping_add(open_end, 1);
            continue;
        };

        if text_start > group_close {
            scan_cursor = ::core::primitive::usize::wrapping_add(open_end, 1);
            continue;
        };

        let rewritten =
            rewrite_text_block_for_centered_baseline(&svg[text_start..text_end], text_y);

        if rewritten == svg[text_start..text_end] {
            scan_cursor = text_end;
            continue;
        }

        out.push_str(&svg[copied_until..text_start]);
        out.push_str(&rewritten);
        copied_until = text_end;
        scan_cursor = text_end;
        changed = true;
    }

    if !changed {
        return svg.to_string();
    }

    out.push_str(&svg[copied_until..]);
    out
}

#[must_use]
fn collect_branch_label_centers(svg: &str) -> HashMap<usize, VecDeque<f64>> {
    let mut centers = HashMap::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = svg[cursor..].find("<rect") {
        let start = cursor.wrapping_add(rel_start);

        let end = {
            let optional_end = find_tag_end(svg, start);

            match optional_end {
                Some(matched_end) => matched_end,
                ::core::option::Option::None => break,
            }
        };

        let tag = &svg[start..=end];

        if let Some(index) = branch_label_index_from_rect_tag(tag)
            && let (Some(y), Some(height)) = (
                extract_attr(tag, "y").and_then(parse_f64),
                extract_attr(tag, "height").and_then(parse_f64),
            )
        {
            let translate_y = match extract_attr(tag, "transform")
                .and_then(parse_translate_y) {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0.0,
            };
            centers
                .entry(index)
                .or_insert_with(VecDeque::new)
                .push_back(translate_y + y + height / 2.0);
        }

        cursor = ::core::primitive::usize::wrapping_add(end, 1);
    }

    centers
}

#[must_use]
fn branch_label_index_from_rect_tag(tag: &str) -> Option<usize> {
    let classes = extract_attr(tag, "class")?;

    if !classes
        .split_whitespace()
        .any(|class| class == "branchLabelBkg")
    {
        return None;
    }

    label_class_index(classes)
}

#[must_use]
fn branch_label_index_from_group_tag(tag: &str) -> Option<usize> {
    let classes = extract_attr(tag, "class")?;

    if !classes.split_whitespace().any(|class| class == "label") {
        return None;
    }

    classes
        .split_whitespace()
        .find_map(|class| class.strip_prefix("branch-label"))
        .and_then(|value| match value.parse::<usize>() { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None })
}

#[must_use]
fn label_class_index(classes: &str) -> Option<usize> {
    classes
        .split_whitespace()
        .find_map(|class| class.strip_prefix("label"))
        .and_then(|value| match value.parse::<usize>() { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None })
}

#[must_use]
fn find_first_text_span(svg: &str, start: usize) -> Option<(usize, usize)> {
    let rel_text = svg[start..].find("<text")?;
    let text_start = (::core::num::Wrapping(start) + ::core::num::Wrapping(rel_text)).0;
    let text_open_end = find_tag_end(svg, text_start)?;
    let content_start = ::core::primitive::usize::wrapping_add(text_open_end, 1);
    let rel_close = svg[content_start..].find("</text>")?;
    let close_end = content_start.wrapping_add(rel_close).wrapping_add("</text>".len());
    Some((text_start, close_end))
}

#[must_use]
fn rewrite_text_block_for_centered_baseline(text_block: &str, text_y: f64) -> String {
    let open_end = {
        let optional_open_end = find_tag_end(text_block, 0);

        match optional_open_end {
            Some(matched_open_end) => matched_open_end,
            ::core::option::Option::None => return text_block.to_string(),
        }
    };

    let open_tag = &text_block[..=open_end];
    let close_start = text_block.rfind("</text>").unwrap_or(text_block.len());
    let content = &text_block[::core::primitive::usize::wrapping_add(open_end, 1)..close_start];
    let close = &text_block[close_start..];

    let open_tag_2 = set_or_insert_quoted_attr(open_tag, "y", &fmt_number(text_y));
    let open_tag_3 = set_or_insert_quoted_attr(&open_tag_2, "dominant-baseline", "central");
    let open_tag_4 = set_or_insert_quoted_attr(&open_tag_3, "alignment-baseline", "central");
    let content_2 = rewrite_first_tspan_dy_zero(content);

    format!("{open_tag}{content}{close}", open_tag = open_tag_4, content = content_2)
}

#[must_use]
fn rewrite_first_tspan_dy_zero(content: &str) -> String {
    let rel_tspan = {
        let optional_rel_tspan = content.find("<tspan");

        match optional_rel_tspan {
            Some(matched_rel_tspan) => matched_rel_tspan,
            ::core::option::Option::None => return content.to_string(),
        }
    };

    let tspan_end = {
        let optional_tspan_end = find_tag_end(content, rel_tspan);

        match optional_tspan_end {
            Some(matched_tspan_end) => matched_tspan_end,
            ::core::option::Option::None => return content.to_string(),
        }
    };

    let tag = &content[rel_tspan..=tspan_end];
    let rewritten_tag = set_or_insert_quoted_attr(tag, "dy", "0");

    if rewritten_tag == tag {
        return content.to_string();
    }

    let mut out = String::with_capacity(content.len().wrapping_add(rewritten_tag.len()).wrapping_sub(tag.len()));
    out.push_str(&content[..rel_tspan]);
    out.push_str(&rewritten_tag);
    out.push_str(&content[::core::primitive::usize::wrapping_add(tspan_end, 1)..]);
    out
}

#[must_use]
fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    extract_quoted_attr(tag, name)
}

#[must_use]
fn parse_translate_y(transform: &str) -> Option<f64> {
    let lower = transform.to_ascii_lowercase();
    let find = lower.find("translate(")?;
    let start = (::core::num::Wrapping(find) + ::core::num::Wrapping("translate(".len())).0;
    let transform_find = transform[start..].find(')')?;
    let end = (::core::num::Wrapping(transform_find) + ::core::num::Wrapping(start)).0;
    let args = &transform[start..end];
    let mut parts = args
        .split(|ch: char| ch == ',' || ch.is_ascii_whitespace())
        .reject(|part| part.trim().is_empty());
    let _x = parts.next()?;
    parts.next().and_then(parse_f64).or(Some(0.0))
}

#[must_use]
fn parse_f64(raw: &str) -> Option<f64> {
    match raw.trim()
        .parse::<f64>() { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_float) => ::core::option::Option::None }
        .reject(|value| !value.is_finite())
}

#[must_use]
fn fmt_number(value: f64) -> String {
    let value_2 = if value.abs() < 1e-9 { 0.0 } else { value };

    if (value_2.fract()).abs() < 1e-9 {
        return format!("{}", value_2 as i64);
    }

    let mut out = format!("{value:.6}", value = value_2);

    while out.contains('.') && out.ends_with('0') {
        out.pop();
    }

    if out.ends_with('.') {
        out.pop();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::pipeline::{SvgPipeline, SvgPostprocessMetadata};

    fn render_session() -> crate::environment::RenderSession {
        crate::environment::RenderEnvironment::deterministic()
            .begin_session()
            .unwrap()
    }

    #[test]
    fn gitgraph_branch_label_text_uses_rect_center_baseline() {
        let svg = r#"<svg id="g"><g><rect class="branchLabelBkg label0" rx="4" ry="4" x="-69" y="-1.5" width="53" height="21" transform="translate(-19, -8.5)"/><g class="branchLabel"><g class="label branch-label0" transform="translate(-79, -9.5)"><text><tspan xml:space="preserve" dy="1em" x="0" class="row">main</tspan></text></g></g></g></svg>"#;
        let metadata =
            SvgPostprocessMetadata::from_svg(svg).with_family_id(DiagramFamilyId::GIT_GRAPH);
        let session = render_session();

        let out = SvgPipeline::parity()
            .with_postprocessor(GitGraphBranchLabelBaselinePostprocessor)
            .process_to_string_with_metadata(svg, &metadata, &session)
            .unwrap();

        assert!(out.contains(r#"<text"#), "{out}");
        assert!(out.contains(r#"y="10""#), "{out}");
        assert!(out.contains(r#"dominant-baseline="central""#), "{out}");
        assert!(out.contains(r#"alignment-baseline="central""#), "{out}");
        assert!(
            out.contains(r#"<tspan xml:space="preserve" dy="0" x="0" class="row">main</tspan>"#)
        );
    }

    #[test]
    fn gitgraph_branch_label_postprocessor_ignores_other_diagrams() {
        let svg = r#"<svg id="g"><g><rect class="branchLabelBkg label0" y="-1.5" height="21"/><g class="label branch-label0"><text><tspan dy="1em">main</tspan></text></g></g></svg>"#;
        let metadata =
            SvgPostprocessMetadata::from_svg(svg).with_family_id(DiagramFamilyId::FLOWCHART);
        let session = render_session();

        let out = SvgPipeline::parity()
            .with_postprocessor(GitGraphBranchLabelBaselinePostprocessor)
            .process_to_string_with_metadata(svg, &metadata, &session)
            .unwrap();

        assert_eq!(out, svg);
    }

    #[test]
    fn gitgraph_branch_label_uses_shared_quoted_attr_scanner() {
        let svg = r#"<svg id="g"><g><rect class = 'branchLabelBkg label0' rx="4" ry="4" x="-69" y='-1.5' width="53" height='21' transform = 'translate(-19, -8.5)'/><g class="branchLabel"><g class = 'label branch-label0' transform = 'translate(-79, -9.5)'><text y='0'><tspan xml:space="preserve" dy='1em' x="0" class="row">main</tspan></text></g></g></g></svg>"#;
        let metadata =
            SvgPostprocessMetadata::from_svg(svg).with_family_id(DiagramFamilyId::GIT_GRAPH);
        let session = render_session();

        let out = SvgPipeline::parity()
            .with_postprocessor(GitGraphBranchLabelBaselinePostprocessor)
            .process_to_string_with_metadata(svg, &metadata, &session)
            .unwrap();

        assert!(out.contains(r#"<text y='10'"#), "{out}");
        assert!(out.contains(r#"dy='0'"#), "{out}");
        assert!(out.contains(r#"dominant-baseline="central""#), "{out}");
    }
}
