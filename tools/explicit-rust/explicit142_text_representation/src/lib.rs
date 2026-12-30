//! Keep the spelling of structured values at the conversion boundary.
#![feature(rustc_private)]

extern crate rustc_ast;
extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::{
  consts::{ConstEvalCtxt, Constant},
  diagnostics::span_lint_and_help,
  get_parent_expr, is_lang_item_or_ctor, peel_blocks,
  res::MaybeDef,
  sym,
};
use rustc_hir::{
  Expr, ExprKind, LangItem, MatchSource, PatExpr, PatExprKind, PatKind,
  def::{CtorKind, CtorOf, DefKind, Res},
};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty;

dylint_linting::declare_late_lint! {
    /// EXPLICIT142: Give structured text a schema and keep the decoded value.
    pub EXPLICIT142_TEXT_REPRESENTATION,
    Warn,
    "structured data is being represented as text outside its schema"
}

fn in_schema(cx: &LateContext<'_>, expr: &Expr<'_>) -> bool {
  let item = expr.hir_id.owner.to_def_id();
  if cx.tcx.def_kind(item) != DefKind::AssocFn {
    return false;
  }
  let Some(implementation) = cx.tcx.trait_impl_of_assoc(item) else {
    return false;
  };
  let owner = cx.tcx.impl_trait_ref(implementation).skip_binder().def_id;
  cx.tcx.crate_name(owner.krate).as_str() == "console_core_schema"
    && cx.tcx.item_name(owner).as_str() == "Schema"
}

fn copies_path<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  input: &'tcx Expr<'tcx>,
  copy: &Expr<'_>,
) -> bool {
  let types = cx.typeck_results();
  if let ty::Adt(option, args) = types.expr_ty(expr).kind()
    && option.is_diag_item(cx, sym::Option)
    && args.type_at(0).is_lang_item(cx, LangItem::String)
    && let Some((id, _, [])) = call::resolve(cx, input)
    && cx.tcx.item_name(id).as_str() == "to_str"
    && let Some(owner) = cx.tcx.inherent_impl_of_assoc(id)
    && let source = cx.tcx.type_of(owner).instantiate_identity().skip_norm_wip()
    && matches!(source.opt_diag_name(cx), Some(sym::Path | sym::OsStr))
    && let ty::FnDef(convert, _) = *types.expr_ty(copy).kind()
    && matches!(
      cx.tcx.trait_of_assoc(convert).opt_diag_name(cx),
      Some(sym::ToOwned | sym::ToString | sym::From | sym::Into)
    )
  {
    return !matches!(get_parent_expr(cx, expr).and_then(|parent| call::resolve(cx, parent)),
      Some((id, Some(receiver), _)) if receiver.hir_id == expr.hir_id
        && matches!(cx.tcx.item_name(id).as_str(), "ok_or" | "ok_or_else"));
  }
  false
}

fn fields<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>, input: &'tcx Expr<'tcx>) -> bool {
  let ty::Adt(collection, args) = cx.typeck_results().expr_ty(expr).kind() else {
    return false;
  };
  if !collection.is_diag_item(cx, sym::Vec) {
    return false;
  }
  let element = args.type_at(0).peel_refs();
  if !element.is_str() && !element.is_lang_item(cx, LangItem::String) {
    return false;
  }
  let Some((id, Some(source), [arg])) = call::resolve(cx, input) else {
    return false;
  };
  let (split, separator) = if cx.tcx.item_name(id).as_str() == "map"
    && cx.tcx.trait_of_assoc(id).is_diag_item(cx, sym::Iterator)
  {
    let Some((split, _, [separator])) = call::resolve(cx, source) else {
      return false;
    };
    (split, separator)
  } else {
    (id, arg)
  };
  if cx.tcx.item_name(split).as_str() == "split"
    && let Some(owner) = cx.tcx.inherent_impl_of_assoc(split)
    && cx
      .tcx
      .type_of(owner)
      .instantiate_identity()
      .skip_norm_wip()
      .is_str()
  {
    return match ConstEvalCtxt::new(cx).eval(separator) {
      Some(Constant::Char(c)) => matches!(c, ',' | ';' | '|' | '\t'),
      Some(Constant::Str(s)) => matches!(s.as_str(), "," | ";" | "|" | "\t"),
      _ => false,
    };
  }
  false
}

fn variant(cx: &LateContext<'_>, value: &Expr<'_>) -> bool {
  let mut value = peel_blocks(value);
  if let ExprKind::Call(callee, [inner]) = value.kind
    && let ExprKind::Path(ref path) = callee.kind
    && let Some(id) = cx.qpath_res(path, callee.hir_id).opt_def_id()
    && (is_lang_item_or_ctor(cx, id, LangItem::OptionSome)
      || is_lang_item_or_ctor(cx, id, LangItem::ResultOk))
  {
    value = peel_blocks(inner);
  }
  matches!(value.kind, ExprKind::Path(ref path)
    if matches!(cx.qpath_res(path, value.hir_id), Res::Def(DefKind::Ctor(CtorOf::Variant, CtorKind::Const), _)))
}

fn vocabulary(cx: &LateContext<'_>, expr: &Expr<'_>) -> bool {
  let ExprKind::Match(input, arms, MatchSource::Normal) = expr.kind else {
    return false;
  };
  if !cx.typeck_results().expr_ty(input).peel_refs().is_str() {
    return false;
  }
  let mut words = 0;
  for arm in arms {
    if arm.guard.is_some() {
      return false;
    }
    match arm.pat.kind {
      PatKind::Wild => continue,
      PatKind::Expr(PatExpr {
        kind: PatExprKind::Lit { lit, .. },
        ..
      }) if matches!(lit.node, rustc_ast::LitKind::Str(..)) && variant(cx, arm.body) => {
        words += 1
      }
      _ => return false,
    }
  }
  words >= 2
}

impl<'tcx> LateLintPass<'tcx> for Explicit142TextRepresentation {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map()) {
      return;
    }
    let (message, help) = if vocabulary(cx, expr) {
      (
        "this match decodes a fixed vocabulary from text",
        "derive `console_core_words::Words` with `#[schema(key)]` on a fieldless enum or use `console_core_schema::Choices` and handle unknown spellings at the boundary",
      )
    } else if let Some((id, Some(input), args)) = call::resolve(cx, expr) {
      match (cx.tcx.item_name(id).as_str(), args) {
        ("map", [copy])
          if cx.tcx.crate_name(id.krate).as_str() == "core"
            && copies_path(cx, expr, input, copy) =>
        {
          (
            "copying a path as optional text makes a non-UTF-8 name indistinguishable from absence",
            "keep the PathBuf or OsString. For a text boundary use a reversible schema or report invalid UTF-8 explicitly",
          )
        }
        ("collect", [])
          if cx.tcx.trait_of_assoc(id).is_diag_item(cx, sym::Iterator)
            && fields(cx, expr, input) =>
        {
          (
            "this split interprets text as a list of fields",
            "pass a typed collection or decode the format once in a `console_core_schema::Schema` implementation that handles delimiters and validates the fields",
          )
        }
        _ => return,
      }
    } else {
      return;
    };
    if !in_schema(cx, expr) {
      span_lint_and_help(
        cx,
        EXPLICIT142_TEXT_REPRESENTATION,
        expr.span,
        message,
        None,
        help,
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
