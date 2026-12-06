use rustc_hir::attrs::AttributeKind;
use rustc_hir::def::{CtorKind, CtorOf, DefKind, Res};
use rustc_hir::def_id::LocalDefId;
use rustc_hir::{Attribute, Expr, ExprKind, MatchSource, PatKind};
use rustc_lint::{LateContext, LintContext};
use rustc_span::{Symbol, sym};

pub(crate) fn outcomes(cx: &LateContext<'_>, expression: &Expr<'_>) -> Option<[Symbol; 2]> {
    let owner = expression.hir_id.owner.def_id;
    let implementation = cx.tcx.trait_impl_of_assoc(owner.to_def_id())?;
    let trait_ref = cx.tcx.impl_trait_ref(implementation).skip_binder();
    if !cx.tcx.is_diagnostic_item(sym::From, trait_ref.def_id)
        || !trait_ref.args.type_at(1).is_bool()
    {
        return None;
    }

    let ExprKind::Match(input, [first, second], MatchSource::Normal) = expression.kind else {
        return None;
    };
    let body = cx.tcx.hir_body_owned_by(owner);
    let ExprKind::Block(block, None) = body.value.kind else {
        return None;
    };
    let [argument] = body.params else {
        return None;
    };
    let PatKind::Binding(_, binding, _, None) = argument.pat.kind else {
        return None;
    };
    let ExprKind::Path(ref path) = input.kind else {
        return None;
    };
    if cx.qpath_res(path, input.hir_id) != Res::Local(binding)
        || !block.stmts.is_empty()
        || block.expr?.hir_id != expression.hir_id
        || first.guard.is_some()
        || second.guard.is_some()
    {
        return None;
    }

    let map = cx.sess().source_map();
    let first_pattern = map.span_to_snippet(first.pat.span).ok()?;
    let second_pattern = map.span_to_snippet(second.pat.span).ok()?;
    let [yes, no] = match (first_pattern.as_str(), second_pattern.as_str()) {
        ("true", "false") => [first, second],
        ("false", "true") => [second, first],
        _ => return None,
    };
    let variant_name = |arm: &rustc_hir::Arm<'_>| {
        let ExprKind::Path(ref path) = arm.body.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(CtorOf::Variant, CtorKind::Const), ctor) =
            cx.qpath_res(path, arm.body.hir_id)
        else {
            return None;
        };
        Some(cx.tcx.item_name(cx.tcx.parent(ctor)))
    };
    let names = [variant_name(yes)?, variant_name(no)?];
    (names[0] != names[1]).then_some(names)
}

#[allow(
    dead_code,
    reason = "only the boolean API fixers need to look up an existing conversion"
)]
pub(crate) fn has_outcomes(
    cx: &LateContext<'_>,
    definition: LocalDefId,
    yes: &str,
    no: &str,
) -> bool {
    let Some(from) = cx.tcx.get_diagnostic_item(sym::From) else {
        return false;
    };
    let Some(method) = cx
        .tcx
        .associated_items(from)
        .in_definition_order()
        .find(|item| item.name() == sym::from)
    else {
        return false;
    };
    let ty = cx
        .tcx
        .type_of(definition)
        .instantiate_identity()
        .skip_norm_wip();
    let mut found = false;
    cx.tcx.for_each_relevant_impl(from, ty, |implementation| {
        let trait_ref = cx.tcx.impl_trait_ref(implementation).skip_binder();
        if trait_ref.self_ty() != ty || !trait_ref.args.type_at(1).is_bool() {
            return;
        }
        let Some(method) = cx
            .tcx
            .impl_item_implementor_ids(implementation)
            .get(&method.def_id)
            .and_then(|id| id.as_local())
        else {
            return;
        };
        let span = cx.tcx.def_span(implementation);
        let method_id = cx.tcx.local_def_id_to_hir_id(method);
        if span.from_expansion()
            || std::iter::once(method_id)
                .chain(cx.tcx.hir_parent_id_iter(method_id))
                .flat_map(|id| cx.tcx.hir_attrs(id))
                .any(|attr| {
                    matches!(
                        attr,
                        Attribute::Parsed(
                            AttributeKind::CfgTrace(..) | AttributeKind::CfgAttrTrace
                        )
                    )
                })
            || !cx
                .sess()
                .source_map()
                .span_to_snippet(span)
                .is_ok_and(|text| !text.contains('#'))
        {
            return;
        }
        let Some(body) = cx.tcx.hir_maybe_body_owned_by(method) else {
            return;
        };
        if let ExprKind::Block(block, None) = body.value.kind
            && let Some(tail) = block.expr
            && let Some([when_true, when_false]) = outcomes(cx, tail)
        {
            found = when_true.as_str() == yes && when_false.as_str() == no;
        }
    });
    found
}
