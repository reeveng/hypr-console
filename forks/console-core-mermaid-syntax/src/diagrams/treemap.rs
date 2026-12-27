use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
#[cfg(feature = "editor-facts")]
use crate::diagrams::langium_common::push_langium_common_editor_fact;
use crate::diagrams::langium_common::{LangiumCommonField, parse_langium_common};
use crate::diagrams::scan::{leading_whitespace_len, physical_line_at, split_ascii_indent};
#[cfg(all(feature = "compat-json", feature = "editor-facts"))]
use crate::family;
#[cfg(feature = "editor-facts")]
use crate::family::EditorFactsDemand;
#[cfg(feature = "editor-facts")]
use crate::{
    EditorExpectedSyntax, EditorExpectedSyntaxKind, EditorSemanticFacts, EditorSemanticKind,
    EditorSemanticSymbol,
};
use crate::{Error, SourceSpan};
#[cfg(feature = "presentation")]
use crate::{Result, SourcePresentationMetadata};
use serde_json::Value;

pub(crate) use merman_model::families::treemap::{
    TreemapClassDef, TreemapDiagramModel, TreemapNode,
};
#[cfg(feature = "presentation")]
pub(crate) use merman_model::families::treemap::{
    TreemapDiagramRenderModel, TreemapOutputPresence, TreemapVisuals,
};

pub(crate) fn sanitize_common_db_fields(
    model: &mut TreemapDiagramModel,
    config: &crate::MermaidConfig,
) {
    crate::common_db::sanitize_optional_title(&mut model.title, config);
    crate::common_db::sanitize_optional_acc_title(&mut model.acc_title, config);
    crate::common_db::sanitize_optional_acc_descr(&mut model.acc_descr, config);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemType {
    Section,
    Leaf,
}

#[derive(Debug, Clone)]
struct ClassDefStatement {
    class_name: SpannedText,
    style_text: Option<SpannedText>,
    #[cfg(feature = "editor-facts")]
    span: SourceSpan,
}

#[derive(Debug, Clone)]
struct ItemRow {
    indent: usize,
    name: SpannedText,
    item_type: ItemType,
    value: Option<SpannedValue>,
    class_selector: Option<SpannedText>,
    #[cfg(feature = "editor-facts")]
    span: SourceSpan,
}

#[derive(Debug, Clone)]
enum TreemapRow {
    Item(ItemRow),
    ClassDef(ClassDefStatement),
}

type StyleClassDef = TreemapClassDef;

#[cfg(all(test, feature = "compat-json"))]
use merman_model::families::treemap::compat::TREEMAP_COMPATIBILITY_OUTPUT_BUDGET_BYTES;

#[derive(Debug, Clone)]
struct Arena {
    nodes: Vec<TreemapNode>,
}

impl Arena {
    fn push(&mut self, node: TreemapNode) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(node);
        idx
    }
}

struct TreemapParsedInput {
    present: bool,
    title: Option<String>,
    acc_title: Option<String>,
    acc_descr: Option<String>,
    rows: Vec<TreemapRow>,
    #[cfg(feature = "editor-facts")]
    editor_facts: EditorSemanticFacts,
}

#[derive(Debug, Clone)]
struct TreemapParseIssue {
    message: String,
    span: Option<SourceSpan>,
}

struct TreemapParseOutcome {
    #[cfg(feature = "editor-facts")]
    editor_demand: EditorFactsDemand,
    parsed: TreemapParsedInput,
    first_issue: Option<TreemapParseIssue>,
}

impl TreemapParseOutcome {
    fn record_issue(&mut self, message: impl Into<String>, span: Option<SourceSpan>) {
        let issue = TreemapParseIssue {
            message: <_ as ::core::convert::Into<::std::string::String>>::into(message),
            span,
        };
        #[cfg(feature = "editor-facts")]
        if self.editor_demand.needs_recovery() {
            self.parsed
                .editor_facts
                .mark_recovered_from_parse_error(issue.message.clone(), issue.span);
        }

        if self.first_issue.is_none() {
            self.first_issue = Some(issue);
        }
    }

    #[cfg(feature = "presentation")]
    fn into_strict(self, diagram_type: &str) -> Result<TreemapParsedInput> {
        match self.first_issue {
            Some(issue) => Err(treemap_error(diagram_type, issue.message, issue.span)),
            None => Ok(self.parsed),
        }
    }

    #[cfg(all(feature = "compat-json", feature = "editor-facts"))]
    fn into_combined_controlled(
        self,
        meta: &SourcePresentationMetadata,
        control: &crate::OperationControl,
    ) -> crate::OperationControlResult<family::CombinedSemanticParse> {
        let Self {
            parsed,
            first_issue,
            ..
        } = self;
        let model;
        let projection_meta = meta.compat_json_metadata();
        let construction = match first_issue {
            Some(issue) => Err(family::CombinedSemanticFailure::new(
                treemap_error(&meta.diagram_type, issue.message, issue.span),
                Some(parsed.editor_facts),
            )),
            None => {
                let mut source = treemap_semantic_source_from_parsed_controlled(parsed, control)?;
                let editor_facts = std::mem::take(&mut source.editor_facts);
                model = source.into_render_model_controlled(control)?;
                match merman_model::families::treemap::compat::PreparedProjection::new_controlled(
                    &model,
                    &projection_meta,
                    control,
                )? {
                    Ok(projection) => Ok((projection, editor_facts)),
                    Err(error) => Err(family::CombinedSemanticFailure::new(
                        error.into(),
                        Some(editor_facts),
                    )),
                }
            }
        };
        let combined = family::CombinedSemanticParse::from_construction_controlled(
            construction,
            control,
            |(projection, editor_facts)| {
                projection
                    .project_controlled(control)
                    .map(|model| (model.map_err(Into::into), editor_facts))
            },
            family::CombinedSemanticFailure::into_parts,
        )?;
        control.checkpoint()?;
        Ok(combined)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SpannedText {
    text: String,
    span: SourceSpan,
}

#[derive(Debug, Clone)]
struct SpannedValue {
    value: Value,
    #[cfg(feature = "editor-facts")]
    source: SpannedText,
}

struct TreemapSemanticSource {
    #[cfg(feature = "presentation")]
    present: bool,
    title: Option<String>,
    acc_title: Option<String>,
    acc_descr: Option<String>,
    class_defs: std::collections::HashMap<String, StyleClassDef>,
    arena: Arena,
    roots: Vec<usize>,
    #[cfg(all(feature = "compat-json", feature = "editor-facts"))]
    editor_facts: EditorSemanticFacts,
}

#[cfg(feature = "editor-facts")]
fn push_treemap_entity(
    facts: &mut EditorSemanticFacts,
    text: &SpannedText,
    statement_span: SourceSpan,
    detail: &str,
    kind: EditorSemanticKind,
) {
    if text.text.is_empty() {
        return;
    }
    facts.push_expected_syntax(EditorExpectedSyntax::new(
        EditorExpectedSyntaxKind::NodeIdentifier,
        text.span,
    ));
    facts.push_symbol(EditorSemanticSymbol::new(
        text.text.clone(),
        Some(detail.to_string()),
        kind,
        statement_span,
        text.span,
    ));
}

#[cfg(feature = "editor-facts")]
fn push_treemap_payload(
    facts: &mut EditorSemanticFacts,
    text: &SpannedText,
    detail: &str,
    kind: EditorSemanticKind,
) {
    if text.text.is_empty() {
        return;
    }
    facts.push_expected_syntax(EditorExpectedSyntax::new(
        EditorExpectedSyntaxKind::Payload,
        text.span,
    ));
    facts.push_symbol(EditorSemanticSymbol::payload(
        text.text.clone(),
        Some(detail.to_string()),
        kind,
        text.span,
        text.span,
    ));
}

#[cfg(feature = "editor-facts")]
fn push_treemap_row_editor_facts(facts: &mut EditorSemanticFacts, row: &TreemapRow) {
    match row {
        TreemapRow::ClassDef(class_def) => {
            facts.push_symbol(EditorSemanticSymbol::class_definition(
                class_def.class_name.text.clone(),
                Some("treemap class definition".to_string()),
                EditorSemanticKind::Class,
                class_def.span,
                class_def.class_name.span,
            ));
            if let Some(style) = class_def.style_text.as_ref() {
                push_treemap_payload(
                    facts,
                    style,
                    "treemap class style",
                    EditorSemanticKind::String,
                );
            }
        }
        TreemapRow::Item(item) => {
            let (detail, kind) = match item.item_type {
                ItemType::Section => ("treemap section", EditorSemanticKind::Namespace),
                ItemType::Leaf => ("treemap leaf", EditorSemanticKind::Variable),
            };
            push_treemap_entity(facts, &item.name, item.span, detail, kind);
            if let Some(class_selector) = item.class_selector.as_ref() {
                push_treemap_payload(
                    facts,
                    class_selector,
                    "treemap class selector",
                    EditorSemanticKind::String,
                );
            }
            if let Some(value) = item.value.as_ref() {
                push_treemap_payload(
                    facts,
                    &value.source,
                    "treemap value",
                    EditorSemanticKind::String,
                );
            }
        }
    }
}

#[cfg(feature = "compat-json")]
pub(crate) fn parse_treemap(code: &str, meta: &SourcePresentationMetadata) -> Result<Value> {
    let model = parse_treemap_semantic_source(code, meta)?
        .into_render_model_controlled(&crate::OperationControl::new())
        .expect("a private parse control cannot be cancelled");
    render_model_to_compat_json(&model, meta)
}

#[cfg(all(feature = "compat-json", feature = "editor-facts"))]
pub(crate) fn parse_treemap_json_and_editor_facts(
    code: &str,
    meta: &SourcePresentationMetadata,
    control: &crate::OperationControl,
) -> crate::OperationControlResult<family::CombinedSemanticParse> {
    control.checkpoint()?;
    let parsed = parse_treemap_outcome_controlled(
        code,
        #[cfg(feature = "editor-facts")]
        EditorFactsDemand::Capture,
        control,
    )?
    .into_combined_controlled(meta, control)?;
    control.checkpoint()?;
    Ok(parsed)
}

#[cfg(all(test, feature = "presentation"))]
pub(crate) fn parse_treemap_model_for_render(
    code: &str,
    meta: &SourcePresentationMetadata,
) -> Result<TreemapDiagramRenderModel> {
    Ok(parse_treemap_semantic_source(code, meta)?
        .into_render_model_controlled(&crate::OperationControl::new())
        .expect("a private parse control cannot be cancelled"))
}

#[cfg(feature = "presentation")]
pub(crate) fn parse_treemap_model_for_render_controlled(
    code: &str,
    meta: &SourcePresentationMetadata,
    control: &crate::OperationControl,
) -> crate::OperationControlResult<Result<TreemapDiagramRenderModel>> {
    let parsed = parse_treemap_outcome_controlled(
        code,
        #[cfg(feature = "editor-facts")]
        EditorFactsDemand::Omit,
        control,
    )?;
    let parsed = match parsed.into_strict(&meta.diagram_type) {
        Ok(parsed) => parsed,
        Err(error) => return Ok(Err(error)),
    };
    let source = treemap_semantic_source_from_parsed_controlled(parsed, control)?;
    control.checkpoint()?;
    Ok(Ok({ let checked_value = source.into_render_model_controlled(control)?; checked_value }))
}

#[cfg(feature = "compat-json")]
pub(crate) fn render_model_to_compat_json(
    model: &TreemapDiagramRenderModel,
    meta: &SourcePresentationMetadata,
) -> Result<Value> {
    merman_model::families::treemap::compat::project(model, &meta.compat_json_metadata())
        .map_err(Into::into)
}

#[cfg(all(test, feature = "compat-json"))]
fn render_model_to_compat_json_controlled(
    model: &TreemapDiagramRenderModel,
    meta: &SourcePresentationMetadata,
    control: &crate::OperationControl,
) -> crate::OperationControlResult<Result<crate::ManagedSemanticJson>> {
    Ok(merman_model::families::treemap::compat::project_controlled(
        model,
        &meta.compat_json_metadata(),
        control,
    )?
    .map_err(Into::into))
}

impl TreemapSemanticSource {
    fn into_semantic_model_controlled(
        self,
        control: &crate::OperationControl,
    ) -> crate::OperationControlResult<TreemapDiagramModel> {
        let mut classes = std::collections::BTreeMap::new();

        for (id, class) in self.class_defs {
            control.checkpoint()?;
            classes.insert(id, class);
        }

        control.checkpoint()?;
        Ok(TreemapDiagramModel {
            title: self.title,
            acc_title: self.acc_title,
            acc_descr: self.acc_descr,
            root: TreemapNode {
                children: Some(self.roots),
                ..Default::default()
            },
            nodes: self.arena.nodes,
            classes,
        })
    }

    #[cfg(feature = "presentation")]
    fn into_render_model_controlled(
        self,
        control: &crate::OperationControl,
    ) -> crate::OperationControlResult<TreemapDiagramRenderModel> {
        let output_presence = if self.present {
            TreemapOutputPresence::Model
        } else {
            TreemapOutputPresence::Empty
        };
        let semantic = self.into_semantic_model_controlled(control)?;
        Ok(TreemapDiagramRenderModel::from_parts(
            semantic,
            TreemapVisuals::default(),
            output_presence,
        ))
    }
}

#[cfg(any(feature = "compat-json", all(test, feature = "presentation")))]
fn parse_treemap_semantic_source(
    code: &str,
    meta: &SourcePresentationMetadata,
) -> Result<TreemapSemanticSource> {
    construct_treemap_semantic_source(code, meta)
}

#[cfg(any(feature = "compat-json", all(test, feature = "presentation")))]
fn construct_treemap_semantic_source(
    code: &str,
    meta: &SourcePresentationMetadata,
) -> Result<TreemapSemanticSource> {
    let control = crate::OperationControl::new();
    let parsed = parse_treemap_outcome_controlled(
        code,
        #[cfg(feature = "editor-facts")]
        EditorFactsDemand::Omit,
        &control,
    )
    .expect("a private parse control cannot be cancelled")
    .into_strict(&meta.diagram_type)?;
    Ok(
        treemap_semantic_source_from_parsed_controlled(parsed, &control)
            .expect("a private parse control cannot be cancelled"),
    )
}

pub(crate) fn parse_treemap_semantic_model_controlled(
    code: &str,
    meta: &crate::SemanticMetadata,
    #[cfg(feature = "editor-facts")] editor_demand: EditorFactsDemand,
    control: &crate::OperationControl,
) -> crate::OperationControlResult<crate::family::SemanticConstruction<TreemapDiagramModel>> {
    let TreemapParseOutcome {
        parsed,
        first_issue,
        ..
    } = parse_treemap_outcome_controlled(
        code,
        #[cfg(feature = "editor-facts")]
        editor_demand,
        control,
    )?;
    #[cfg(feature = "editor-facts")]
    let mut parsed = parsed;
    #[cfg(feature = "editor-facts")]
    let editor_facts = editor_demand
        .needs_recovery()
        .then(|| std::mem::take(&mut parsed.editor_facts));
    let model = match first_issue {
        Some(issue) => Err(treemap_error(&meta.diagram_type, issue.message, issue.span)),
        None => {
            let source = treemap_semantic_source_from_parsed_controlled(parsed, control)?;
            let mut model = source.into_semantic_model_controlled(control)?;
            sanitize_common_db_fields(&mut model, &meta.semantic_config);
            Ok(model)
        }
    };
    control.checkpoint()?;
    Ok(crate::family::SemanticConstruction {
        model,
        #[cfg(feature = "editor-facts")]
        editor_facts,
    })
}

fn treemap_semantic_source_from_parsed_controlled(
    parsed: TreemapParsedInput,
    control: &crate::OperationControl,
) -> crate::OperationControlResult<TreemapSemanticSource> {
    let class_defs = class_defs_from_rows_controlled(&parsed.rows, control)?;
    let flat_items = flat_items_from_rows_controlled(&parsed.rows, control)?;
    let (arena, roots) = build_hierarchy_controlled(&flat_items, control)?;
    control.checkpoint()?;
    Ok(TreemapSemanticSource {
        #[cfg(feature = "presentation")]
        present: parsed.present,
        title: parsed.title,
        acc_title: parsed.acc_title,
        acc_descr: parsed.acc_descr,
        class_defs,
        arena,
        roots,
        #[cfg(all(feature = "compat-json", feature = "editor-facts"))]
        editor_facts: parsed.editor_facts,
    })
}

fn parse_treemap_outcome_controlled(
    code: &str,
    #[cfg(feature = "editor-facts")] editor_demand: EditorFactsDemand,
    control: &crate::OperationControl,
) -> crate::OperationControlResult<TreemapParseOutcome> {
    control.checkpoint()?;
    #[cfg(test)]
    crate::diagrams::langium_common::record_family_syntax_construction("treemap");

    let mut outcome = TreemapParseOutcome {
        #[cfg(feature = "editor-facts")]
        editor_demand,
        parsed: TreemapParsedInput {
            present: false,
            title: None,
            acc_title: None,
            acc_descr: None,
            rows: Vec::new(),
            #[cfg(feature = "editor-facts")]
            editor_facts: EditorSemanticFacts::new(),
        },
        first_issue: None,
    };
    let body = match { let checked_value = treemap_body_start_controlled(code, control)?; checked_value } {
        Ok(Some(body)) => body,
        Ok(None) => return Ok(outcome),
        Err(issue) => {
            outcome.record_issue(issue.message, issue.span);
            return Ok(outcome);
        }
    };
    outcome.parsed.present = true;

    let mut offset = body.offset;
    let mut saw_statement = false;
    let mut trailing_whitespace_span = None;

    while offset < code.len() {
        control.checkpoint()?;

        match parse_langium_common(code, offset) {
            Some(parsed) => {
                saw_statement = true;
                trailing_whitespace_span = parsed.trailing_whitespace_span;
                let field = parsed.fact.field;
                let value = parsed.fact.value.clone();
                #[cfg(feature = "editor-facts")]
                if editor_demand == EditorFactsDemand::Capture {
                    push_langium_common_editor_fact(
                        &mut outcome.parsed.editor_facts,
                        &parsed.fact,
                        "treemap",
                    );
                }

                match field {
                    LangiumCommonField::Title => outcome.parsed.title = Some(value),
                    LangiumCommonField::AccTitle => outcome.parsed.acc_title = Some(value),
                    LangiumCommonField::AccDescr => outcome.parsed.acc_descr = Some(value),
                }

                match parsed.diagnostic {
                    Some(diagnostic) => {
                        outcome.record_issue(diagnostic.message, Some(diagnostic.span));
                    },
                    ::core::option::Option::None => {},
                }

                match (parsed.consumed, &mut offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            },
            ::core::option::Option::None => {},
        }

        let (line, next_offset) = physical_line_at(code, offset);

        if line.trim_start().starts_with("%%") {
            offset = next_offset;
            continue;
        }

        let visible = strip_inline_comment_aware(line);

        if visible.trim().is_empty() {
            if saw_statement && !visible.is_empty() {
                trailing_whitespace_span = Some(SourceSpan::new(offset, offset.wrapping_add(line.len())));
            }

            offset = next_offset;
            continue;
        }

        saw_statement = true;
        trailing_whitespace_span = None;

        let (indent, rest_with_trailing) = split_ascii_indent(visible);
        let rest = rest_with_trailing.trim_end();
        let statement_start = offset.wrapping_add(visible.len().within_limits_subtract(rest_with_trailing.len()));
        let statement_span = SourceSpan::new(statement_start, statement_start.wrapping_add(rest.len()));

        match parse_class_def(rest, statement_start) {
            Ok(Some(class_def)) => {
                let style_issue = class_def.style_text.as_ref().and_then(|style| {
                    validate_class_def_style(&style.text)
                        .err()
                        .map(|message| (message, style.span))
                });
                let row = TreemapRow::ClassDef(class_def);
                #[cfg(feature = "editor-facts")]
                if editor_demand == EditorFactsDemand::Capture {
                    push_treemap_row_editor_facts(&mut outcome.parsed.editor_facts, &row);
                }
                outcome.parsed.rows.push(row);

                match style_issue {
                    Some((message, span)) => {
                        outcome.record_issue(message, Some(span));
                    },
                    ::core::option::Option::None => {},
                }
            }
            Ok(None) => match parse_item_row(indent, rest, statement_start) {
                Ok(item) => {
                    let row = TreemapRow::Item(item);
                    #[cfg(feature = "editor-facts")]
                    if editor_demand == EditorFactsDemand::Capture {
                        push_treemap_row_editor_facts(&mut outcome.parsed.editor_facts, &row);
                    }
                    outcome.parsed.rows.push(row);
                }
                Err(message) => {
                    outcome.record_issue(message, Some(statement_span));
                }
            },
            Err(message) => {
                outcome.record_issue(message, Some(statement_span));
            }
        }

        offset = next_offset;
    }

    match trailing_whitespace_span {
        Some(span) => {
            outcome.record_issue("unexpected trailing whitespace-only line", Some(span));
        },
        ::core::option::Option::None => {},
    }

    control.checkpoint()?;
    Ok(outcome)
}

#[derive(Debug, Clone, Copy)]
struct TreemapBodyStart {
    offset: usize,
}

fn treemap_body_start_controlled(
    code: &str,
    control: &crate::OperationControl,
) -> crate::OperationControlResult<std::result::Result<Option<TreemapBodyStart>, TreemapParseIssue>>
{
    let mut offset = 0usize;

    while offset < code.len() {
        control.checkpoint()?;
        let (line, next_offset) = physical_line_at(code, offset);
        let visible = strip_inline_comment_aware(line);
        let trimmed = visible.trim();

        if trimmed.is_empty() {
            offset = next_offset;
            continue;
        }

        let leading = visible.len().within_limits_subtract(visible.trim_start().len());
        let span = SourceSpan::new(offset.wrapping_add(leading), offset.wrapping_add(leading).wrapping_add(trimmed.len()));

        if !is_treemap_header(trimmed) {
            return Ok(Err(TreemapParseIssue {
                message: "expected treemap".to_string(),
                span: Some(span),
            }));
        }

        return Ok(Ok(Some(TreemapBodyStart {
            offset: next_offset,
        })));
    }

    Ok(Ok(None))
}

#[must_use]
fn treemap_error(
    diagram_type: &str,
    message: impl Into<String>,
    span: Option<SourceSpan>,
) -> Error {
    let message_2 = <_ as ::core::convert::Into<::std::string::String>>::into(message);

    match span {
        Some(span_2) => Error::diagram_parse_exact(diagram_type, &message_2, span_2),
        None => Error::diagram_parse_fallback(diagram_type, &message_2),
    }
}

fn class_defs_from_rows_controlled(
    rows: &[TreemapRow],
    control: &crate::OperationControl,
) -> crate::OperationControlResult<std::collections::HashMap<String, StyleClassDef>> {
    let mut class_defs: std::collections::HashMap<String, StyleClassDef> =
        std::collections::HashMap::new();

    for (index, row) in rows.iter().enumerate() {
        if index.wrapping_rem(128) == 0 {
            control.checkpoint()?;
        }

        let c = match row {
            TreemapRow::ClassDef(matched_c) => matched_c,
            crate::diagrams::treemap::TreemapRow::Item(..) => continue,
        };

        add_class(
            &mut class_defs,
            &c.class_name.text,
            c.style_text
                .as_ref()
                .map(|style| style.text.as_str())
                .unwrap_or(""),
        );
    }

    control.checkpoint()?;
    Ok(class_defs)
}

fn flat_items_from_rows_controlled(
    rows: &[TreemapRow],
    control: &crate::OperationControl,
) -> crate::OperationControlResult<Vec<FlatItem>> {
    let mut flat_items: Vec<FlatItem> = Vec::new();

    for (index, row) in rows.iter().enumerate() {
        if index.wrapping_rem(128) == 0 {
            control.checkpoint()?;
        }

        let item = match row {
            TreemapRow::Item(matched_item) => matched_item,
            crate::diagrams::treemap::TreemapRow::ClassDef(..) => continue,
        };

        flat_items.push(FlatItem {
            level: item.indent,
            name: item.name.text.clone(),
            item_type: item.item_type,
            value: item.value.as_ref().map(|value| value.value.clone()),
            class_selector: item
                .class_selector
                .as_ref()
                .map(|selector| selector.text.clone()),
        });
    }

    control.checkpoint()?;
    Ok(flat_items)
}

#[derive(Debug, Clone)]
struct FlatItem {
    level: usize,
    name: String,
    item_type: ItemType,
    value: Option<Value>,
    class_selector: Option<String>,
}

#[cfg(test)]
fn build_hierarchy(items: &[FlatItem]) -> (Arena, Vec<usize>) {
    build_hierarchy_controlled(items, &crate::OperationControl::new())
        .expect("a private parse control cannot be cancelled")
}

fn build_hierarchy_controlled(
    items: &[FlatItem],
    control: &crate::OperationControl,
) -> crate::OperationControlResult<(Arena, Vec<usize>)> {
    match items {
        [] => {
            return Ok((Arena { nodes: Vec::new() }, Vec::new()));
        },
        [_, ..] => {},
    }

    let mut arena = Arena { nodes: Vec::new() };
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();

    for (index, item) in items.iter().enumerate() {
        if index.wrapping_rem(128) == 0 {
            control.checkpoint()?;
        }

        let mut node = TreemapNode {
            name: item.name.clone(),
            value: None,
            class_selector: item.class_selector.clone(),
            children: match item.item_type {
                ItemType::Leaf => None,
                ItemType::Section => Some(Vec::new()),
            },
        };

        if item.item_type == ItemType::Leaf {
            node.value = item
                .value
                .as_ref()
                .map(crate::json_value::ManagedJson::from);
        }

        let idx = arena.push(node);

        while stack.last().is_some_and(|(_, lvl)| *lvl >= item.level) {
            control.checkpoint()?;
            stack.pop();
        }

        if stack.is_empty() {
            roots.push(idx);
        } else {
            let parent_idx = stack[stack.len().wrapping_sub(1)].0;
            let parent = &mut arena.nodes[parent_idx];

            match parent.children.as_mut() {
                Some(children) => {
                    children.push(idx);
                },
                ::core::option::Option::None => {
                    parent.children = Some(vec![idx]);
                },
            }
        }

        if item.item_type != ItemType::Leaf {
            stack.push((idx, item.level));
        }
    }

    control.checkpoint()?;
    Ok((arena, roots))
}

fn add_class(
    classes: &mut std::collections::HashMap<String, StyleClassDef>,
    id: &str,
    style: &str,
) {
    let style_class = classes
        .entry(id.to_string())
        .or_insert_with(|| StyleClassDef {
            id: id.to_string(),
            styles: Vec::new(),
            text_styles: Vec::new(),
        });

    const PLACEHOLDER: &str = "ก์ก์ก์";
    let replaced = style.replace("\\,", PLACEHOLDER);
    let replaced_2 = replaced.replace(',', ";");
    let replaced_3 = replaced_2.replace(PLACEHOLDER, ",");

    for s in replaced_3.split(';') {
        if is_label_style_bug_compatible(s) {
            style_class.text_styles.push(s.to_string());
        }

        style_class.styles.push(s.to_string());
    }
}

fn validate_class_def_style(style: &str) -> std::result::Result<(), String> {
    let style_2 = style.trim().trim_end_matches(';').trim();

    if style_2.is_empty() {
        return Ok(());
    }

    const PLACEHOLDER: &str = "ก์ก์ก์";
    let replaced = style_2.replace("\\,", PLACEHOLDER);
    let replaced_2 = replaced.replace(',', ";");
    let replaced_3 = replaced_2.replace(PLACEHOLDER, ",");

    for raw in replaced_3.split(';') {
        let s = raw.trim();

        if s.is_empty() {
            continue;
        }

        let (k, v) = {
            let optional_k = s.split_once(':');

            match optional_k {
                Some((matched_k, matched_v)) => (matched_k, matched_v),
                ::core::option::Option::None => return Err(format!("invalid classDef style token `{s}`")),
            }
        };

        if k.trim().is_empty() || v.trim().is_empty() {
            return Err(format!("invalid classDef style token `{s}`"));
        }
    }

    Ok(())
}

#[must_use]
fn is_label_style_bug_compatible(s: &str) -> bool {
    matches!(
        s.trim(),
        "color"
            | "font-size"
            | "font-family"
            | "font-weight"
            | "font-style"
            | "text-decoration"
            | "text-align"
            | "text-transform"
            | "line-height"
            | "letter-spacing"
            | "word-spacing"
            | "text-shadow"
            | "text-overflow"
            | "white-space"
            | "word-wrap"
            | "word-break"
            | "overflow-wrap"
            | "hyphens"
    )
}

#[must_use]
fn strip_inline_comment_aware(line: &str) -> &str {
    let mut in_quote: Option<char> = None;

    let mut it = line.char_indices().peekable();

    while let Some((idx, ch)) = it.next() {
        match in_quote {
            Some(q) => {
                if ch == q {
                    in_quote = None;
                }

                continue;
            },
            ::core::option::Option::None => {},
        }

        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            continue;
        }

        if ch == '%' && it.peek().is_some_and(|(_, next)| *next == '%') {
            return &line[..idx];
        }
    }

    line
}

#[must_use]
fn is_treemap_header(line: &str) -> bool {
    let t = line.trim_start();
    t == "treemap" || t == "treemap-beta"
}

fn parse_class_def(
    line: &str,
    line_start: usize,
) -> std::result::Result<Option<ClassDefStatement>, String> {
    let after_keyword = {
        let optional_after_keyword = line.strip_prefix("classDef");

        match optional_after_keyword {
            Some(matched_after_keyword) => matched_after_keyword,
            ::core::option::Option::None => return Ok(None),
        }
    };

    if after_keyword
        .chars()
        .next()
        .is_some_and(|character| !character.is_whitespace())
    {
        return Ok(None);
    }

    if after_keyword.is_empty() {
        return Err("expected class name".to_string());
    }

    let class_input = after_keyword.trim_start();
    let class_start = line.len().within_limits_subtract(class_input.len());
    let (class_name, tail) =
        parse_id2(class_input).ok_or_else(|| "expected class name".to_string())?;
    let class_name_span = SourceSpan::new(
        (::core::num::Wrapping(line_start) + ::core::num::Wrapping(class_start)).0,
        (::core::num::Wrapping((::core::num::Wrapping(line_start) + ::core::num::Wrapping(class_start)).0) + ::core::num::Wrapping(class_name.len())).0,
    );

    let style_input = tail.trim_start();
    let style_input_start = line.len().within_limits_subtract(style_input.len());
    let semicolon = style_input.find(';');
    let (style_raw, trailing) = match semicolon {
        Some(semi) => (&style_input[..semi], &style_input[::core::primitive::usize::wrapping_add(semi, 1)..]),
        None => (style_input, ""),
    };
    let style = style_raw.trim();
    let style_text = if style.is_empty() {
        None
    } else {
        let leading = leading_whitespace_len(style_raw);
        let start = (::core::num::Wrapping((::core::num::Wrapping(line_start) + ::core::num::Wrapping(style_input_start)).0) + ::core::num::Wrapping(leading)).0;
        Some(SpannedText {
            text: style.to_string(),
            span: SourceSpan::new(start, start.wrapping_add(style.len())),
        })
    };

    if !trailing.trim().is_empty() {
        return Err("unexpected tokens after classDef".to_string());
    }

    Ok(Some(ClassDefStatement {
        class_name: SpannedText {
            text: class_name,
            span: class_name_span,
        },
        style_text,
        #[cfg(feature = "editor-facts")]
        span: SourceSpan::new(line_start, line_start + line.len()),
    }))
}

fn parse_item_row(
    indent: usize,
    line: &str,
    line_start: usize,
) -> std::result::Result<ItemRow, String> {
    let mut p = Parser::new(line);
    p.skip_ws();
    let name_token_start = p.pos;
    let name_text = p
        .parse_string2()
        .ok_or_else(|| "expected quoted string".to_string())?;
    let name_token_end = p.pos;
    let quote_len = match line[name_token_start..]
        .chars()
        .next()
        .map(char::len_utf8) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
    };
    let name = SpannedText {
        text: name_text,
        span: SourceSpan::new(
            ::core::primitive::usize::wrapping_add((::core::num::Wrapping(line_start) + ::core::num::Wrapping(name_token_start)).0, quote_len),
            (::core::num::Wrapping(line_start) + ::core::num::Wrapping(name_token_end.within_limits_subtract(quote_len))).0,
        ),
    };
    p.skip_ws();


    if p.try_consume_str(":::") {
        p.skip_ws();
        let selector_start = p.pos;
        let (cls, _) = parse_id2(p.rest()).ok_or_else(|| "expected class selector".to_string())?;

        match (cls.len(), &mut p.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        let selector_span = SourceSpan::new(
            (::core::num::Wrapping(line_start) + ::core::num::Wrapping(selector_start)).0,
            (::core::num::Wrapping((::core::num::Wrapping(line_start) + ::core::num::Wrapping(selector_start)).0) + ::core::num::Wrapping(cls.len())).0,
        );
        p.skip_ws();

        if !p.eof() {
            return Err("unexpected tokens after section".to_string());
        }

        return Ok(ItemRow {
            indent,
            name,
            item_type: ItemType::Section,
            value: None,
            class_selector: Some(SpannedText {
                span: selector_span,
                text: cls,
            }),
            #[cfg(feature = "editor-facts")]
            span: SourceSpan::new(line_start, line_start + line.len()),
        });
    }


    if p.try_consume(':') || p.try_consume(',') {
        p.skip_ws();
        #[cfg(feature = "editor-facts")]
        let value_start = p.pos;
        let token = p
            .parse_number2_token()
            .ok_or_else(|| "expected number".to_string())?;
        #[cfg(feature = "editor-facts")]
        let value_span = SourceSpan::new(
            line_start + value_start,
            line_start + value_start + token.len(),
        );

        let value = {
            let optional_value = parse_number2_value(&token);

            match optional_value {
                Some(matched_value) => matched_value,
                ::core::option::Option::None => return Err("expected number".to_string()),
            }
        };

        p.skip_ws();
        let mut class_selector = None;

        if p.try_consume_str(":::") {
            p.skip_ws();
            let selector_start = p.pos;
            let (cls, _) =
                parse_id2(p.rest()).ok_or_else(|| "expected class selector".to_string())?;

            match (cls.len(), &mut p.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            let selector_span = SourceSpan::new(
                (::core::num::Wrapping(line_start) + ::core::num::Wrapping(selector_start)).0,
                (::core::num::Wrapping((::core::num::Wrapping(line_start) + ::core::num::Wrapping(selector_start)).0) + ::core::num::Wrapping(cls.len())).0,
            );
            class_selector = Some(SpannedText {
                span: selector_span,
                text: cls,
            });
            p.skip_ws();
        }

        if !p.eof() {
            return Err("unexpected tokens after leaf".to_string());
        }

        return Ok(ItemRow {
            indent,
            name,
            item_type: ItemType::Leaf,
            value: Some(SpannedValue {
                value,
                #[cfg(feature = "editor-facts")]
                source: SpannedText {
                    text: token.clone(),
                    span: value_span,
                },
            }),
            class_selector,
            #[cfg(feature = "editor-facts")]
            span: SourceSpan::new(line_start, line_start + line.len()),
        });
    }

    if p.eof() {
        return Ok(ItemRow {
            indent,
            name,
            item_type: ItemType::Section,
            value: None,
            class_selector: None,
            #[cfg(feature = "editor-facts")]
            span: SourceSpan::new(line_start, line_start + line.len()),
        });
    }

    Err("expected ':' or ':::' or end of line".to_string())
}

#[must_use]
fn parse_id2(input: &str) -> Option<(String, &str)> {
    let mut chars = input.chars();
    let first = chars.next()?;

    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }

    let mut idx = first.len_utf8();

    for ch in chars {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            match (ch.len_utf8(), &mut idx) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        } else {
            break;
        }
    }

    Some((input[..idx].to_string(), &input[idx..]))
}

#[must_use]
fn parse_number2_value(token: &str) -> Option<Value> {
    let no_commas: String = token.chars().reject(|c| *c == ',').collect();
    let mut saw_dot = false;
    let mut cut = 0usize;

    for ch in no_commas.chars() {
        if ch.is_ascii_digit() {
            match (ch.len_utf8(), &mut cut) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            continue;
        }

        if ch == '.' && !saw_dot {
            saw_dot = true;
            cut = cut.wrapping_add(1);
            continue;
        }

        break;
    }

    match cut {
        0 => {
            return None;
        },
        _ => {},
    }

    let prefix = &no_commas[..cut];

    if saw_dot {
        let frac = prefix.split_once('.').map(|(_, b)| b).unwrap_or("");

        if frac.is_empty() || frac.chars().all(|c| c == '0') {
            let int_part = prefix.split_once('.').map(|(a, _)| a).unwrap_or(prefix);
            let i: i64 = match int_part.parse() { ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None }?;
            return Some(Value::Number(<::serde_json::Number as ::core::convert::From<::core::primitive::i64>>::from(i)));
        }

        let f: f64 = match prefix.parse() { ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__), ::core::result::Result::Err(_invalid_float) => ::core::option::Option::None }?;
        let n = serde_json::Number::from_f64(f)?;
        return Some(Value::Number(n));
    }

    let i: i64 = match prefix.parse() { ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None }?;
    Some(Value::Number(<::serde_json::Number as ::core::convert::From<::core::primitive::i64>>::from(i)))
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    #[must_use]
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    #[must_use]
    fn eof(&self) -> bool {
        self.pos >= self.input.len()
    }

    #[must_use]
    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            break;
        }
    }

    fn try_consume(&mut self, ch: char) -> bool {
        if self.rest().starts_with(ch) {
            match (ch.len_utf8(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            true
        } else {
            false
        }
    }

    fn try_consume_str(&mut self, s: &str) -> bool {
        if self.rest().starts_with(s) {
            match (s.len(), &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            true
        } else {
            false
        }
    }

    fn parse_string2(&mut self) -> Option<String> {
        let rest = self.rest();
        let quote = rest.chars().next()?;

        if quote != '"' && quote != '\'' {
            return None;
        }

        let mut idx = 1usize;

        for ch in rest[1..].chars() {
            match (ch.len_utf8(), &mut idx) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            if ch == quote {
                let inner = &rest[1..idx.wrapping_sub(1)];

                match (idx, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                return Some(inner.to_string());
            }
        }

        None
    }

    fn parse_number2_token(&mut self) -> Option<String> {
        let mut idx = 0usize;

        for ch in self.rest().chars() {
            if ch.is_ascii_digit() || ch == '_' || ch == '.' || ch == ',' {
                match (ch.len_utf8(), &mut idx) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                continue;
            }

            break;
        }

        match idx {
            0 => {
                return None;
            },
            _ => {},
        }

        let token = &self.rest()[..idx];

        match (idx, &mut self.pos) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        Some(token.to_string())
    }
}

#[cfg(all(test, feature = "presentation"))]
mod presentation_data_tests {
    use super::*;

    #[test]
    fn full_construction_keeps_empty_presence_without_json_selection() {
        let meta = SourcePresentationMetadata {
            diagram_type: "treemap".into(),
            config: crate::MermaidConfig::empty_object(),
            effective_config: crate::presentation::SourcePresentationConfig::empty_object(),
            title: None,
        };
        let control = crate::OperationControl::new();
        let empty = parse_treemap_model_for_render_controlled("", &meta, &control)
            .unwrap()
            .unwrap();
        let header = parse_treemap_model_for_render_controlled("treemap\n", &meta, &control)
            .unwrap()
            .unwrap();
        assert_eq!(empty.output_presence(), TreemapOutputPresence::Empty);
        assert_eq!(header.output_presence(), TreemapOutputPresence::Model);
        assert_eq!(
            serde_json::to_value(&empty.semantic).unwrap(),
            serde_json::to_value(&header.semantic).unwrap()
        );
    }
}

#[cfg(all(test, feature = "compat-json"))]
pub(crate) mod tests {
    use console_core_arithmetic::WithinLimitsSubtract;
    use super::*;
    use crate::{
        ManagedSemanticJson, MermaidConfig, MermaidEngine, ParseOptions, RenderSemanticModel,
        SourcePresentationMetadata,
    };

    fn meta() -> SourcePresentationMetadata {
        SourcePresentationMetadata {
            diagram_type: "treemap".to_string(),
            config: MermaidConfig::empty_object(),
            effective_config: crate::presentation::SourcePresentationConfig::empty_object(),
            title: None,
        }
    }
    use futures::executor::block_on;
    use serde_json::json;

    fn parse(text: &str) -> crate::ManagedSemanticJson {
        let engine = MermaidEngine::new();
        block_on(engine.parse_diagram(text, ParseOptions::default()))
            .unwrap()
            .unwrap()
            .model
    }

    #[test]
    fn treemap_ordinary_projections_do_not_collect_editor_facts() {
        let source = r#"treemap
"Leaf": 1
"#;
        crate::diagrams::langium_common::reset_family_syntax_construction_count("treemap");
        #[cfg(feature = "editor-facts")]
        crate::editor::test_work::reset();
        parse_treemap_model_for_render_controlled(source, &meta(), &crate::OperationControl::new())
            .unwrap()
            .unwrap();
        assert_eq!(
            crate::diagrams::langium_common::family_syntax_construction_count("treemap"),
            1
        );
        #[cfg(feature = "editor-facts")]
        assert_eq!(crate::editor::test_work::read(), Default::default());
        crate::diagrams::langium_common::reset_family_syntax_construction_count("treemap");
        #[cfg(feature = "editor-facts")]
        crate::editor::test_work::reset();
        let projected = crate::ManagedSemanticJson::from(parse_treemap(source, &meta()).unwrap());
        assert!(projected.as_value().is_object());
        assert_eq!(
            crate::diagrams::langium_common::family_syntax_construction_count("treemap"),
            1
        );
        #[cfg(feature = "editor-facts")]
        assert_eq!(crate::editor::test_work::read(), Default::default());
    }

    #[test]
    fn treemap_accepts_treemap_beta_header() {
        let model = parse("treemap-beta\n\"A\"");
        assert_eq!(model["root"]["children"][0]["name"], json!("A"));
    }

    #[test]
    fn treemap_accepts_treemap_header() {
        let model = parse("treemap\n\"A\"");
        assert_eq!(model["root"]["children"][0]["name"], json!("A"));
    }

    #[test]
    fn treemap_render_model_uses_typed_variant_without_changing_json_parse() {
        let engine = MermaidEngine::new();
        let input = r#"treemap
title Treemap Title
accTitle: Treemap accTitle
accDescr: Treemap accDescr
"Root"
  "Leaf": 42
"#;

        let parsed = engine
            .parse_diagram_for_render_model_sync(input, ParseOptions::strict())
            .unwrap()
            .unwrap();
        assert_eq!(parsed.metadata().diagram_type, "treemap");
        match parsed.model() {
            RenderSemanticModel::Treemap(model) => {
                assert_eq!(model.title.as_deref(), Some("Treemap Title"));
                assert_eq!(model.acc_title.as_deref(), Some("Treemap accTitle"));
                assert_eq!(model.acc_descr.as_deref(), Some("Treemap accDescr"));
                assert_eq!(model.root.name, "");
                let root_children = model.root.children.as_ref().unwrap();
                assert_eq!(root_children.len(), 1);
                let root = &model.nodes[root_children[0]];
                assert_eq!(root.name, "Root");
                assert_eq!(model.nodes[root.children.as_ref().unwrap()[0]].name, "Leaf");
            }
            other => panic!("treemap render parse should return typed model, got {other:?}"),
        }

        let parsed_json = engine
            .parse_diagram_sync(input, ParseOptions::strict())
            .unwrap()
            .unwrap();
        assert_eq!(parsed_json.model["type"], json!("treemap"));
        assert_eq!(parsed_json.model["title"], json!("Treemap Title"));
        assert_eq!(parsed_json.model["accTitle"], json!("Treemap accTitle"));
        assert_eq!(
            parsed_json.model["root"]["children"][0]["name"],
            json!("Root")
        );
        assert_eq!(
            parsed_json.model["root"]["children"][0]["children"][0]["value"],
            json!(42)
        );
        assert!(parsed_json.model.get("config").is_some());
    }

    fn parse_error(text: &str) -> String {
        let engine = MermaidEngine::new();
        let err = block_on(engine.parse_diagram(text, ParseOptions::default())).unwrap_err();
        err.to_string()
    }

    fn deep_treemap_chain(depth: usize) -> String {
        let mut input = String::from("treemap\n");
        for level in 0..depth {
            input.push_str(&" ".repeat(level));
            input.push('"');
            input.push_str(&format!("section{level}"));
            input.push_str("\"\n");
        }
        input.push_str(&" ".repeat(depth));
        input.push_str("\"leaf\": 1\n");
        input
    }

    #[test]
    fn treemap_deep_chain_semantic_and_render_model_use_heap_traversal() {
        const DEPTH: usize = 1200;
        let input = deep_treemap_chain(DEPTH);

        let model = parse(&input);
        let nodes = model["nodes"].as_array().expect("nodes array");
        assert_eq!(nodes.len(), DEPTH + 1);
        assert_eq!(nodes[0]["name"], json!("section0"));
        assert_eq!(
            nodes
                .last()
                .and_then(|node| node.get("name"))
                .and_then(Value::as_str),
            Some("leaf")
        );

        let parsed = MermaidEngine::new()
            .parse_diagram_for_render_model_sync(&input, ParseOptions::strict())
            .unwrap()
            .unwrap();
        match parsed.model() {
            RenderSemanticModel::Treemap(model) => {
                assert_eq!(model.nodes.len() + 1, DEPTH + 2);
            }
            other => panic!("treemap render parse should return typed model, got {other:?}"),
        }
    }

    #[test]
    fn treemap_errors_on_trailing_whitespace_only_line() {
        let msg = parse_error("treemap\n\"A\": 1\n    \n");
        assert!(
            msg.contains("unexpected trailing whitespace-only line"),
            "{msg}"
        );
    }

    #[test]
    fn treemap_trailing_comment_is_not_a_whitespace_only_line() {
        let model = parse("treemap\n\"A\": 1\n    %% trailing comment\n");
        assert_eq!(model["root"]["children"][0]["name"], json!("A"));
    }

    #[test]
    fn treemap_rejects_header_with_colon() {
        let msg = parse_error("treemap:\n\"A\": 1\n");
        assert!(msg.contains("expected treemap"), "{msg}");
    }

    #[test]
    fn treemap_rejects_header_with_suffix_tokens() {
        let msg = parse_error("treemap utilities\n\"A\": 1\n");
        assert!(msg.contains("expected treemap"), "{msg}");
    }

    #[test]
    fn treemap_allows_whitespace_only_lines_in_the_middle() {
        let model = parse("treemap\n\"A\": 1\n    \n\"B\": 2\n");
        assert_eq!(model["root"]["children"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn treemap_does_not_treat_unicode_nbsp_as_indentation() {
        let model = parse("treemap\n\"Root\"\n\u{00A0}\"Leaf\": 1\n");
        let children = model["root"]["children"].as_array().unwrap();
        assert_eq!(children.len(), 2);
        assert_eq!(children[0]["name"], json!("Root"));
        assert_eq!(children[1]["name"], json!("Leaf"));
    }

    #[test]
    fn treemap_parses_basic_hierarchy_from_docs() {
        let model = parse(
            r#"treemap-beta
"Section 1"
    "Leaf 1.1": 12
    "Section 1.2"
      "Leaf 1.2.1": 12
"Section 2"
    "Leaf 2.1": 20
    "Leaf 2.2": 25
"#,
        );

        assert_eq!(model["root"]["children"].as_array().unwrap().len(), 2);
        assert_eq!(model["root"]["children"][0]["name"], json!("Section 1"));
        assert_eq!(
            model["root"]["children"][0]["children"][0]["name"],
            json!("Leaf 1.1")
        );
        assert_eq!(
            model["root"]["children"][0]["children"][0]["value"],
            json!(12)
        );
        assert_eq!(model["root"]["children"][1]["name"], json!("Section 2"));
        assert_eq!(
            model["root"]["children"][1]["children"][1]["value"],
            json!(25)
        );
    }

    #[test]
    fn treemap_classdef_applies_compiled_styles() {
        let model = parse(
            r#"treemap-beta
"Main":::important
  "A": 20

classDef important fill:#f96,stroke:#333,stroke-width:2px;
"#,
        );
        assert_eq!(
            model["classes"]["important"]["styles"][0],
            json!("fill:#f96")
        );
        assert_eq!(
            model["root"]["children"][0]["cssCompiledStyles"][0],
            json!("fill:#f96;stroke:#333;stroke-width:2px")
        );
    }

    #[test]
    fn treemap_duplicate_classdefs_append_styles_in_source_order() {
        let model = parse(
            r#"treemap
"Root":::important
classDef important fill:#f96
classDef important stroke:#333
"Leaf": 1:::important
"#,
        );

        assert_eq!(
            model["classes"]["important"]["styles"],
            json!(["fill:#f96", "stroke:#333"])
        );
        assert_eq!(
            model["root"]["children"][0]["cssCompiledStyles"],
            json!(["fill:#f96;stroke:#333"])
        );
    }

    fn model_with_shared_class_styles(
        node_count: usize,
        style_bytes: usize,
    ) -> (TreemapDiagramRenderModel, String) {
        let style = format!("fill:{}", "a".repeat(style_bytes.within_limits_subtract(5)));
        let nodes = (0..node_count)
            .map(|index| TreemapNode {
                name: format!("node-{index}"),
                value: Some(json!(1).into()),
                class_selector: Some("shared".to_string()),
                ..Default::default()
            })
            .collect();
        (
            TreemapDiagramRenderModel::from_semantic_model(TreemapDiagramModel {
                root: TreemapNode {
                    children: Some((0..node_count).collect()),
                    ..Default::default()
                },
                nodes,
                classes: std::collections::BTreeMap::from([(
                    "shared".to_string(),
                    TreemapClassDef {
                        id: "shared".to_string(),
                        styles: vec![style.clone()],
                        text_styles: Vec::new(),
                    },
                )]),
                ..Default::default()
            }),
            style,
        )
    }

    #[test]
    fn treemap_compatibility_projection_accepts_bounded_shared_class_styles() {
        let (model, style) = model_with_shared_class_styles(512, 256);
        let output = render_model_to_compat_json(&model, &meta())
            .expect("bounded repeated classDef styles should remain compatible");

        assert_eq!(output["nodes"].as_array().unwrap().len(), 512);
        assert_eq!(output["nodes"][0]["cssCompiledStyles"], json!([style]));
        assert_eq!(
            output["root"]["children"][511]["cssCompiledStyles"],
            output["nodes"][511]["cssCompiledStyles"]
        );
    }

    #[test]
    fn treemap_compatibility_projection_rejects_repeated_class_styles_before_value_build() {
        let (model, _) = model_with_shared_class_styles(2_048, 4_096);
        let error = render_model_to_compat_json(&model, &meta())
            .expect_err("repeated classDef styles beyond the output budget must fail");
        let Error::DiagramParse { diagnostic, .. } = error else {
            panic!("expected a structured compatibility output budget error");
        };
        assert!(
            diagnostic
                .message()
                .contains("treemap compatibility JSON output budget exceeded"),
            "{}",
            diagnostic.message()
        );
        assert!(diagnostic.message().contains(&format!(
            "maximum is {TREEMAP_COMPATIBILITY_OUTPUT_BUDGET_BYTES}"
        )));
    }

    #[test]
    fn treemap_compatibility_projection_rejects_large_nodes_before_value_build() {
        const NODE_COUNT: usize = 64_000;
        const NAME_BYTES: usize = 128;
        let name_suffix = "x".repeat(NAME_BYTES.within_limits_subtract(12));
        let nodes = (0..NODE_COUNT)
            .map(|index| TreemapNode {
                name: format!("node-{index:06}-{name_suffix}"),
                value: Some(json!(1).into()),
                ..Default::default()
            })
            .collect();
        let model = TreemapDiagramRenderModel::from_semantic_model(TreemapDiagramModel {
            root: TreemapNode {
                children: Some((0..NODE_COUNT).collect()),
                ..Default::default()
            },
            nodes,
            ..Default::default()
        });

        let error = render_model_to_compat_json(&model, &meta())
            .expect_err("large nested and flat node output must fail before Value materialization");
        let Error::DiagramParse { diagnostic, .. } = error else {
            panic!("expected a structured compatibility output budget error");
        };
        assert!(
            diagnostic
                .message()
                .contains("treemap compatibility JSON output budget exceeded"),
            "{}",
            diagnostic.message()
        );
        assert!(diagnostic.message().contains("estimated "));
    }

    #[test]
    fn treemap_compatibility_preflight_observes_cancellation() {
        let (model, _) = model_with_shared_class_styles(512, 256);
        let control = crate::OperationControl::new();
        control.cancel_after_checkpoints(2);

        assert!(matches!(
            render_model_to_compat_json_controlled(&model, &meta(), &control),
            Err(crate::OperationCancelled { .. })
        ));
    }

    #[test]
    fn treemap_compatibility_projection_observes_cancellation_after_preflight() {
        let (model, _) = model_with_shared_class_styles(512, 256);
        let control = crate::OperationControl::new();
        let metadata = meta();
        let projection =
            merman_model::families::treemap::compat::PreparedProjection::new_controlled(
                &model,
                &metadata.compat_json_metadata(),
                &control,
            )
            .expect("preflight control should remain active")
            .expect("bounded model should pass preflight");
        control.cancel();

        assert!(matches!(
            projection.project_controlled(&control),
            Err(crate::OperationCancelled { .. })
        ));
    }

    #[test]
    #[cfg(feature = "editor-facts")]
    fn treemap_combined_compatibility_budget_error_preserves_editor_facts() {
        const NODE_COUNT: usize = 2_048;
        const STYLE_BYTES: usize = 4_096;
        let style = format!("fill:{}", "a".repeat(STYLE_BYTES.within_limits_subtract(5)));
        let mut text = String::from("treemap\n");
        for index in 0..NODE_COUNT {
            text.push_str(&format!("\"node-{index}\": 1:::shared\n"));
        }
        text.push_str("classDef shared ");
        text.push_str(&style);
        text.push('\n');

        let parsed =
            parse_treemap_json_and_editor_facts(&text, &meta(), &crate::OperationControl::new())
                .expect("budget rejection must remain a semantic result");
        let (model, facts) = parsed.into_parts();
        let error = model.expect_err("oversized compatibility output must not be truncated");
        assert!(
            error
                .to_string()
                .contains("treemap compatibility JSON output budget exceeded")
        );
        assert!(facts.symbols.iter().any(|symbol| {
            symbol.name == "shared" && symbol.detail.as_deref() == Some("treemap class definition")
        }));
    }

    #[test]
    fn treemap_explicit_styles_override_shared_class_styles_in_both_projections() {
        let (mut model, _) = model_with_shared_class_styles(1, 32);
        for styles in [Vec::new(), vec!["fill:#123".to_string()]] {
            model.visuals.node_styles = vec![Some(styles.clone())];
            let output = render_model_to_compat_json(&model, &meta()).unwrap();
            assert_eq!(
                output["root"]["children"][0]["cssCompiledStyles"],
                json!(styles)
            );
            assert_eq!(output["nodes"][0]["cssCompiledStyles"], json!(styles));
            assert_eq!(output["nodes"][0]["classSelector"], json!("shared"));
        }
    }

    #[test]
    fn treemap_compatibility_preflight_rejects_repeated_relationships() {
        let (mut model, _) = model_with_shared_class_styles(1, 32);
        model.root.children = Some(vec![0, 0]);
        let error = merman_model::families::treemap::compat::PreparedProjection::new_controlled(
            &model,
            &meta().compat_json_metadata(),
            &crate::OperationControl::new(),
        )
        .unwrap()
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cyclic or repeated treemap child relationship")
        );
    }

    #[test]
    fn treemap_classdef_rejects_bare_label_style_tokens_like_mermaid_parser() {
        let msg = parse_error(
            r#"treemap
classDef c fill:#ff0000, stroke:rgb(1\,2\,3), color;
"Root":::c
  "Leaf": 1000.00:::c
"#,
        );
        assert!(
            msg.contains("invalid classDef style token `color`"),
            "{msg}"
        );
    }

    #[test]
    fn treemap_build_hierarchy_matches_upstream_utils_test() {
        let items = vec![
            FlatItem {
                level: 0,
                name: "Root".to_string(),
                item_type: ItemType::Section,
                value: None,
                class_selector: None,
            },
            FlatItem {
                level: 4,
                name: "Branch 1".to_string(),
                item_type: ItemType::Section,
                value: None,
                class_selector: None,
            },
            FlatItem {
                level: 8,
                name: "Leaf 1.1".to_string(),
                item_type: ItemType::Leaf,
                value: Some(json!(10)),
                class_selector: None,
            },
            FlatItem {
                level: 8,
                name: "Leaf 1.2".to_string(),
                item_type: ItemType::Leaf,
                value: Some(json!(15)),
                class_selector: None,
            },
            FlatItem {
                level: 4,
                name: "Branch 2".to_string(),
                item_type: ItemType::Section,
                value: None,
                class_selector: None,
            },
            FlatItem {
                level: 8,
                name: "Leaf 2.1".to_string(),
                item_type: ItemType::Leaf,
                value: Some(json!(20)),
                class_selector: None,
            },
            FlatItem {
                level: 8,
                name: "Leaf 2.2".to_string(),
                item_type: ItemType::Leaf,
                value: Some(json!(25)),
                class_selector: None,
            },
            FlatItem {
                level: 8,
                name: "Leaf 2.3".to_string(),
                item_type: ItemType::Leaf,
                value: Some(json!(30)),
                class_selector: None,
            },
        ];

        let (arena, roots) = build_hierarchy(&items);
        let model = TreemapDiagramRenderModel::from_semantic_model(TreemapDiagramModel {
            root: TreemapNode {
                children: Some(roots),
                ..Default::default()
            },
            nodes: arena.nodes,
            ..Default::default()
        });
        let projected = render_model_to_compat_json(&model, &meta()).unwrap();
        let root_value = projected["root"]["children"].as_array().unwrap();
        assert_eq!(
            root_value,
            &vec![json!({
                "name": "Root",
                "children": [
                    {
                        "name": "Branch 1",
                        "children": [
                            { "name": "Leaf 1.1", "value": 10 },
                            { "name": "Leaf 1.2", "value": 15 },
                        ]
                    },
                    {
                        "name": "Branch 2",
                        "children": [
                            { "name": "Leaf 2.1", "value": 20 },
                            { "name": "Leaf 2.2", "value": 25 },
                            { "name": "Leaf 2.3", "value": 30 },
                        ]
                    }
                ]
            })]
        );
    }

    #[cfg(feature = "all-diagrams")]
    pub(crate) fn run_lifecycle_child(test: &'static str, worker: impl FnOnce() + Send + 'static) {
        const CASE_ENV: &str = "MERMAN_CORE_TREE_UNIT_LIFECYCLE_CASE";
        if std::env::var(CASE_ENV).as_deref() == Ok(test) {
            std::thread::Builder::new()
                .stack_size(2 * 1024 * 1024)
                .spawn(move || {
                    println!("phase=tree-worker status=begin case={test} stack_bytes=2097152");
                    worker();
                    println!("phase=tree-worker status=done case={test}");
                })
                .expect("spawn 2 MiB tree worker")
                .join()
                .expect("tree lifecycle worker completes");
            return;
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env(CASE_ENV, test)
            .spawn()
            .expect("spawn tree lifecycle child");
        let started = std::time::Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("tree child observation failed: {error}");
                }
            }
            if started.elapsed() > console_core_time::Duration::from_secs(60) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("tree lifecycle child timed out: {test}");
            }
            std::thread::sleep(console_core_time::Duration::from_millis(10));
        };
        assert!(
            status.success(),
            "tree lifecycle child failed: {test}, status={status}"
        );
    }

    #[cfg(feature = "all-diagrams")]
    pub(crate) fn assert_in_progress_export_deadline(json: &crate::ManagedSemanticJson) {
        struct Writer {
            control: crate::OperationControl,
            written: usize,
        }
        impl std::io::Write for Writer {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.written += bytes.len();
                if self.written >= 1_024 {
                    self.control.set_deadline(console_core_time::Duration::ZERO);
                }
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let control = crate::OperationControl::new();
        let mut writer = Writer {
            control: control.clone(),
            written: 0,
        };
        assert!(matches!(
            json.write_json_controlled(&mut writer, &control),
            Err(crate::OperationCancelled {
                reason: crate::CancelReason::DeadlineExceeded,
                ..
            })
        ));
        assert!(
            writer.written >= 1_024,
            "deadline is installed after useful export work"
        );
    }

    #[cfg(feature = "all-diagrams")]
    #[test]
    fn treemap_deep_clone_drop_export_child() {
        run_lifecycle_child(
            "diagrams::treemap::tests::treemap_deep_clone_drop_export_child",
            || {
                let source = deep_treemap_chain(5_000);
                let parsed = MermaidEngine::new()
                    .parse_diagram_for_render_model_sync(&source, ParseOptions::strict())
                    .unwrap()
                    .unwrap();
                let RenderSemanticModel::Treemap(model) = parsed.model() else {
                    panic!("typed treemap");
                };
                assert_eq!(model.nodes.len(), 5_001);
                let json =
                    ManagedSemanticJson::from(render_model_to_compat_json(model, &meta()).unwrap());
                let mut output = Vec::new();
                json.write_json(&mut output).unwrap();
                assert_in_progress_export_deadline(&json);
                assert!(output.windows(10).any(|bytes| bytes == b"\"value\":1}"));
                drop(json.clone());
                drop(json);
                drop(parsed.clone());
                drop(parsed);
                assert!(
                    MermaidEngine::new()
                        .parse_diagram_sync("treemap\n\"leaf\": 1\n", ParseOptions::strict())
                        .is_ok()
                );
            },
        );
    }

    #[cfg(feature = "all-diagrams")]
    #[test]
    fn treemap_projection_cancels_after_deep_completed_subtree_child() {
        run_lifecycle_child(
            "diagrams::treemap::tests::treemap_projection_cancels_after_deep_completed_subtree_child",
            || {
                const DEPTH: usize = 3_000;
                let mut source = deep_treemap_chain(DEPTH);
                source.push_str("\"sibling\": 2\n");
                let model = parse_treemap_model_for_render(&source, &meta()).unwrap();
                let control = crate::OperationControl::new();
                let metadata = meta();
                let projection =
                    merman_model::families::treemap::compat::PreparedProjection::new_controlled(
                        &model,
                        &metadata.compat_json_metadata(),
                        &control,
                    )
                    .unwrap()
                    .unwrap();

                control.cancel_after_checkpoints(4 * DEPTH + 6);
                assert!(matches!(
                    projection.project_controlled(&control),
                    Err(crate::OperationCancelled { .. })
                ));
                let projection =
                    render_model_to_compat_json(&model, &meta()).map(ManagedSemanticJson::from);
                assert!(projection.is_ok());
                let mut invalid = model.clone();
                let sibling = invalid.root.children.as_ref().unwrap()[1];
                invalid.nodes[sibling].children = Some(vec![usize::MAX]);
                assert!(render_model_to_compat_json(&invalid, &meta()).is_err());
                drop(invalid);
                drop(model);
            },
        );
    }

    #[test]
    fn treemap_projection_handles_deep_canonical_records() {
        let boundary = parse_treemap_model_for_render(&deep_treemap_chain(62), &meta()).unwrap();
        let json =
            ManagedSemanticJson::from(render_model_to_compat_json(&boundary, &meta()).unwrap());
        let mut output = Vec::new();
        json.write_json(&mut output).unwrap();
        assert!(!output.is_empty());
        let manual = TreemapDiagramRenderModel::default();
        let projected = render_model_to_compat_json(&manual, &meta()).unwrap();
        assert_eq!(projected["type"], "treemap");
        assert_eq!(projected["root"]["name"], "");
        assert_eq!(projected["nodes"], json!([]));
        let empty = TreemapDiagramRenderModel::from_parts(
            manual.semantic,
            manual.visuals,
            TreemapOutputPresence::Empty,
        );
        assert_eq!(
            render_model_to_compat_json(&empty, &meta()).unwrap(),
            json!({})
        );
    }

    #[test]
    fn treemap_projection_rejects_invalid_ids_and_cycles() {
        let mut model = TreemapDiagramRenderModel::from_semantic_model(TreemapDiagramModel {
            root: TreemapNode {
                children: Some(vec![0]),
                ..Default::default()
            },
            ..Default::default()
        });
        assert!(render_model_to_compat_json(&model, &meta()).is_err());
        model.nodes.push(TreemapNode {
            name: "cycle".to_string(),
            children: Some(vec![0]),
            ..Default::default()
        });
        assert!(render_model_to_compat_json(&model, &meta()).is_err());
    }

    #[test]
    fn treemap_parser_can_cancel_between_rows() {
        let mut text = String::from("treemap\n");
        for index in 0..512 {
            text.push_str(&format!("\"item-{index}\": 1\n"));
        }
        let control = crate::OperationControl::new();
        control.cancel_after_checkpoints(4);

        assert!(matches!(
            parse_treemap_outcome_controlled(
                &text,
                #[cfg(feature = "editor-facts")]
                EditorFactsDemand::Omit,
                &control
            ),
            Err(crate::OperationCancelled { .. })
        ));
    }

    #[test]
    #[cfg(feature = "editor-facts")]
    fn treemap_combined_parse_constructs_source_once_and_preserves_projections() {
        let text = concat!(
            "treemap\n",
            "title Product Map\n",
            "accTitle: Product areas\n",
            "accDescr: Product hierarchy\n",
            "\"Root\":::important\n",
            "  \"Leaf\": 42\n",
            "classDef important fill:#f96,stroke:#333;\n",
        );
        let meta = meta();

        crate::diagrams::langium_common::reset_family_syntax_construction_count("treemap");
        let (combined_json, combined_editor) = crate::family::test_support::into_result(
            parse_treemap_json_and_editor_facts(text, &meta, &crate::OperationControl::new()),
        )
        .unwrap();
        assert_eq!(
            crate::diagrams::langium_common::family_syntax_construction_count("treemap"),
            1,
            "one combined request must construct Treemap syntax once"
        );

        let standalone_json = parse_treemap(text, &meta).unwrap();
        assert_eq!(combined_json, standalone_json);
        assert!(!combined_editor.symbols.is_empty());
    }

    #[test]
    fn treemap_typed_and_json_projections_share_the_same_semantics() {
        let text = concat!(
            "treemap\n",
            "title Product Map\n",
            "\"Root\":::important\n",
            "  \"Leaf\": 42\n",
            "classDef important fill:#f96,stroke:#333;\n",
            "classDef unused fill:#abc;\n",
        );
        let meta = meta();

        let compat = parse_treemap(text, &meta).unwrap();
        let typed = parse_treemap_model_for_render(text, &meta).unwrap();

        assert_eq!(render_model_to_compat_json(&typed, &meta).unwrap(), compat);
        assert_eq!(compat["title"], json!(typed.title));
        assert_eq!(compat["accTitle"], json!(typed.acc_title));
        assert_eq!(compat["accDescr"], json!(typed.acc_descr));
        let first = typed.root.children.as_ref().unwrap()[0];
        assert!(typed.compiled_styles(Some(first)).is_none());
        assert_eq!(
            typed.nodes[first].class_selector.as_deref(),
            Some("important")
        );
        assert_eq!(
            compat["root"]["children"][0]["cssCompiledStyles"][0],
            json!("fill:#f96;stroke:#333")
        );
        assert_eq!(compat["type"], json!("treemap"));
        assert!(compat["config"].is_object());
        assert_eq!(compat["accTitle"], Value::Null);
        assert_eq!(compat["accDescr"], Value::Null);
        assert!(compat["classes"].get("unused").is_some());
        assert!(typed.classes.contains_key("unused"));

        let empty = parse_treemap_model_for_render("", &meta).unwrap();
        assert_eq!(
            render_model_to_compat_json(&empty, &meta).unwrap(),
            json!({})
        );
    }

    #[test]
    #[cfg(feature = "editor-facts")]
    fn treemap_editor_projection_uses_exact_statement_spans() {
        let text = "treemap\n\"Leaf\": 42 :::hot\nclassDef hot fill:#f96;\n";
        let facts = crate::family::test_support::editor_facts(
            parse_treemap_json_and_editor_facts,
            text,
            &meta(),
        );

        for (name, detail) in [
            ("Leaf", "treemap leaf"),
            ("42", "treemap value"),
            ("hot", "treemap class selector"),
            ("fill:#f96", "treemap class style"),
        ] {
            let start = text.find(name).unwrap();
            assert!(facts.symbols.iter().any(|symbol| {
                symbol.name == name
                    && symbol.detail.as_deref() == Some(detail)
                    && symbol.selection == SourceSpan::new(start, start + name.len())
            }));
        }

        let class_definition_start = text.rfind("hot").expect("classDef name");
        let class_definition = facts
            .symbols
            .iter()
            .find(|symbol| {
                symbol.name == "hot"
                    && symbol.detail.as_deref() == Some("treemap class definition")
                    && symbol.selection.start == class_definition_start
            })
            .expect("treemap class definition fact");
        assert_eq!(
            class_definition.role,
            crate::EditorSemanticRole::ClassDefinition
        );
    }

    #[test]
    fn treemap_incomplete_statement_recovers_prior_facts_with_exact_error_span() {
        let text = "treemap\n\"Root\"\n  \"Broken\":\n";
        let meta = meta();

        let error = parse_treemap(text, &meta).expect_err("strict parse must reject the leaf");
        assert!(error.to_string().contains("expected number"));
        #[cfg(feature = "editor-facts")]
        {
            let facts = crate::family::test_support::editor_facts(
                parse_treemap_json_and_editor_facts,
                text,
                &meta,
            );

            assert_eq!(
                facts.completeness,
                crate::EditorSemanticCompleteness::Recovered
            );
            assert!(facts.symbols.iter().any(|symbol| symbol.name == "Root"));
            let diagnostic = facts
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.message.contains("expected number"))
                .expect("recovery diagnostic");
            assert!(diagnostic.message.contains("expected number"));
            let start = text.find("\"Broken\":").unwrap();
            assert_eq!(
                diagnostic.span,
                Some(SourceSpan::new(start, start + "\"Broken\":".len()))
            );
        }
    }

    #[test]
    fn treemap_recoverable_outcome_keeps_error_prefix_and_later_safe_lines() {
        let text = concat!(
            "treemap\r\n",
            "\"Before\": 1\r\n",
            "  \"Broken\": 12 :::\r\n",
            "classDef hot fill:#f00; trailing\r\n",
            "\"After\": 2\r\n",
        );
        let meta = meta();

        let error = parse_treemap(text, &meta).expect_err("strict parse must use the first error");
        assert!(error.to_string().contains("expected class selector"));

        #[cfg(feature = "editor-facts")]
        {
            let facts = crate::family::test_support::editor_facts(
                parse_treemap_json_and_editor_facts,
                text,
                &meta,
            );
            assert_eq!(
                facts.completeness,
                crate::EditorSemanticCompleteness::Recovered
            );
            assert!(
                facts
                    .diagnostics
                    .iter()
                    .any(|diagnostic| { diagnostic.message.contains("expected class selector") })
            );
            assert!(facts.diagnostics.iter().any(|diagnostic| {
                diagnostic
                    .message
                    .contains("unexpected tokens after classDef")
            }));

            assert!(facts.symbols.iter().any(|symbol| symbol.name == "After"));
        }
    }

    #[test]
    fn treemap_multiline_acc_descr_uses_common_syntax_and_recovers_when_unterminated() {
        let complete = "treemap\naccDescr {\nline one\nline two\n}\n\"Root\"\n";
        let meta = meta();
        #[cfg(feature = "editor-facts")]
        let (json, facts) = crate::family::test_support::into_result(
            parse_treemap_json_and_editor_facts(complete, &meta, &crate::OperationControl::new()),
        )
        .unwrap();
        #[cfg(not(feature = "editor-facts"))]
        let json = parse_treemap(complete, &meta).unwrap();
        assert_eq!(json["accDescr"], json!("line one\nline two"));
        #[cfg(feature = "editor-facts")]
        {
            let payload_start = complete.find("line one").unwrap();
            let payload = facts
                .symbols
                .iter()
                .find(|symbol| symbol.name == "line one\nline two")
                .expect("multiline accessibility payload");
            assert_eq!(
                payload.selection,
                SourceSpan::new(payload_start, payload_start + "line one\nline two".len())
            );
        }

        let incomplete = "treemap\naccDescr {\nline one\n";
        assert!(parse_treemap(incomplete, &meta).is_err());
        #[cfg(feature = "editor-facts")]
        {
            let recovered = crate::family::test_support::editor_facts(
                parse_treemap_json_and_editor_facts,
                incomplete,
                &meta,
            );
            assert_eq!(
                recovered.completeness,
                crate::EditorSemanticCompleteness::Recovered
            );
            assert!(recovered.diagnostics.iter().any(|diagnostic| {
                diagnostic.message.contains("unterminated accDescr block")
                    && diagnostic.span == Some(SourceSpan::new(incomplete.len(), incomplete.len()))
            }));
        }
    }
}

#[cfg(test)]
mod semantic_tests {
    use super::*;

    fn metadata() -> crate::SemanticMetadata {
        crate::SemanticMetadata {
            diagram_type: "treemap".to_string(),
            config: crate::MermaidConfig::empty_object(),
            semantic_config: crate::MermaidConfig::empty_object(),
            title: None,
        }
    }

    #[test]
    fn treemap_semantics_preserve_hierarchy_and_authored_styles_without_editor_work() {
        crate::diagrams::langium_common::reset_family_syntax_construction_count("treemap");
        #[cfg(feature = "editor-facts")]
        crate::editor::test_work::reset();
        let model = parse_treemap_semantic_model_controlled(
            r#"treemap
title Inventory
"Group"
  "Leaf": 42:::hot
classDef hot fill:red
"#,
            &metadata(),
            #[cfg(feature = "editor-facts")]
            EditorFactsDemand::Omit,
            &crate::OperationControl::new(),
        )
        .unwrap()
        .model
        .unwrap();
        assert_eq!(model.title.as_deref(), Some("Inventory"));
        assert_eq!(model.root.children.as_deref(), Some([0usize].as_slice()));
        assert_eq!(model.nodes[0].name, "Group");
        assert_eq!(
            model.nodes[0].children.as_deref(),
            Some([1usize].as_slice())
        );
        assert_eq!(model.nodes[1].value.as_ref().unwrap().as_i64(), Some(42));
        assert_eq!(model.nodes[1].class_selector.as_deref(), Some("hot"));
        assert_eq!(model.classes["hot"].styles, ["fill:red"]);
        assert_eq!(
            crate::diagrams::langium_common::family_syntax_construction_count("treemap"),
            1
        );
        #[cfg(feature = "editor-facts")]
        assert_eq!(crate::editor::test_work::read(), Default::default());
    }

    #[test]
    fn treemap_semantics_keep_empty_state_and_exact_errors_without_projection() {
        for source in [
            "", "treemap
",
        ] {
            let model = parse_treemap_semantic_model_controlled(
                source,
                &metadata(),
                #[cfg(feature = "editor-facts")]
                EditorFactsDemand::Omit,
                &crate::OperationControl::new(),
            )
            .unwrap()
            .model
            .unwrap();
            assert_eq!(model.root.children.as_deref(), Some([].as_slice()));
            assert!(model.nodes.is_empty());
        }
        #[cfg(feature = "editor-facts")]
        crate::editor::test_work::reset();
        let error = parse_treemap_semantic_model_controlled(
            "wrong
",
            &metadata(),
            #[cfg(feature = "editor-facts")]
            EditorFactsDemand::Omit,
            &crate::OperationControl::new(),
        )
        .unwrap()
        .model
        .unwrap_err();
        let Error::DiagramParse { diagnostic, .. } = error else {
            panic!("structured error");
        };
        assert_eq!(diagnostic.span(), Some(SourceSpan::new(0, 5)));
        assert_eq!(
            diagnostic.span_kind(),
            crate::ParseDiagnosticSpanKind::Exact
        );
        #[cfg(feature = "editor-facts")]
        assert_eq!(crate::editor::test_work::read(), Default::default());
        let control = crate::OperationControl::new();
        control.cancel_after_checkpoints(2);
        assert!(
            parse_treemap_semantic_model_controlled(
                r#"treemap
"Leaf": 1
"#,
                &metadata(),
                #[cfg(feature = "editor-facts")]
                EditorFactsDemand::Omit,
                &control,
            )
            .is_err()
        );
    }
}
