use clippy_utils::{is_lang_item_or_ctor, peel_hir_pat_refs};
use rustc_hir::{Arm, LangItem, Pat, PatExpr, PatExprKind, PatKind};
use rustc_lint::LateContext;

fn ignores_field(cx: &LateContext<'_>, pattern: &Pat<'_>) -> bool {
    let (pattern, _) = peel_hir_pat_refs(pattern);
    match pattern.kind {
        PatKind::Wild => true,
        PatKind::Tuple(fields, _) | PatKind::Or(fields) => {
            fields.iter().all(|field| ignores_field(cx, field))
        }
        _ => cx.typeck_results().pat_ty(pattern).is_unit(),
    }
}

pub(crate) fn is_presence_pattern(cx: &LateContext<'_>, pattern: &Pat<'_>) -> bool {
    let (pattern, _) = peel_hir_pat_refs(pattern);
    let (path, id, variant) = match pattern.kind {
        PatKind::TupleStruct(ref path, fields, _)
            if fields.iter().all(|field| ignores_field(cx, field)) =>
        {
            (path, pattern.hir_id, LangItem::OptionSome)
        }
        PatKind::Struct(ref path, fields, _)
            if fields.iter().all(|field| ignores_field(cx, field.pat)) =>
        {
            let Some(id) = cx.qpath_res(path, pattern.hir_id).opt_def_id() else {
                return false;
            };
            return is_lang_item_or_ctor(cx, id, LangItem::OptionSome)
                || is_lang_item_or_ctor(cx, id, LangItem::OptionNone);
        }
        PatKind::Expr(PatExpr {
            kind: PatExprKind::Path(path),
            hir_id,
            ..
        }) => (path, *hir_id, LangItem::OptionNone),
        PatKind::Or(patterns) => {
            return patterns
                .iter()
                .all(|pattern| is_presence_pattern(cx, pattern));
        }
        _ => return false,
    };
    cx.qpath_res(path, id)
        .opt_def_id()
        .is_some_and(|id| is_lang_item_or_ctor(cx, id, variant))
}

#[allow(dead_code, reason = "the let-else fixer only inspects one pattern")]
pub(crate) fn is_presence_match(cx: &LateContext<'_>, arms: &[Arm<'_>]) -> bool {
    arms.len() >= 2
        && arms.iter().any(|arm| is_presence_pattern(cx, arm.pat))
        && arms.iter().all(|arm| {
            matches!(peel_hir_pat_refs(arm.pat).0.kind, PatKind::Wild)
                || is_presence_pattern(cx, arm.pat)
        })
}
