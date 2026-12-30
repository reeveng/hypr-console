//! Declare transition authority, ownership, limits and recovery.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/machine.rs"]
mod machine;

use rustc_hir::{
  Expr, ExprKind, Item, Node, Pat, PatExpr, PatExprKind, PatKind,
  def::{DefKind, Res},
  def_id::DefId,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::impl_late_lint! {
    /// EXPLICIT121: Declare transition authority, ownership, limits and recovery.
    pub EXPLICIT121_TRANSITION_CONTRACT,
    Warn,
    "Declare transition authority, ownership, limits and recovery.",
    Explicit121TransitionContract::default()
}

type Permissions = BTreeMap<String, BTreeSet<String>>;

#[derive(Default)]
struct Explicit121TransitionContract {
  permissions: HashMap<DefId, Permissions>,
}

fn cases(cx: &LateContext<'_>, id: DefId, name: &str) -> BTreeSet<String> {
  match machine::associated(cx, id, name) {
    Some(adt) if adt.is_enum() => adt
      .variants()
      .iter()
      .map(|variant| variant.name.to_string())
      .collect(),
    Some(adt) => BTreeSet::from([cx.tcx.item_name(adt.did()).to_string()]),
    None => BTreeSet::from([name.to_owned()]),
  }
}

fn bound(value: &str) -> bool {
  value.split_once(' ').is_some_and(|(amount, unit)| {
    amount.parse::<std::num::NonZeroU64>().is_ok() && !unit.trim().is_empty()
  })
}

#[allow(
  deprecated,
  reason = "read every line of the implementation's documentation"
)]
fn missing(cx: &LateContext<'_>, id: DefId, permissions: &mut Permissions) -> Vec<String> {
  let mut requests = cases(cx, id, "Request");
  requests.insert("Initialize".into());
  let effects = cases(cx, id, "Effect");
  let mut unused = effects.clone();
  let mut forbidden = BTreeSet::new();
  let mut obligations = BTreeSet::from([
    "Owner",
    "Lifetime",
    "Cost",
    "Failure",
    "Recovery",
    "Late events",
  ]);
  let mut errors = Vec::new();
  for doc in cx
    .tcx
    .get_all_attrs(id)
    .iter()
    .filter_map(|attr| attr.doc_str())
  {
    for line in doc.as_str().lines().map(str::trim) {
      if let Some(rule) = line.strip_prefix("Authorize ") {
        let Some((request, rest)) = rule.split_once(" by ") else {
          errors.push(line.to_owned());
          continue;
        };
        let Some((who, outputs)) = rest.split_once(" -> ") else {
          errors.push(line.to_owned());
          continue;
        };
        if !requests.remove(request) || who.trim().is_empty() {
          errors.push(line.to_owned());
        }
        let allowed = permissions.entry(request.to_owned()).or_default();
        if outputs != "none" {
          for effect in outputs.split(',').map(str::trim) {
            if !effects.contains(effect) {
              errors.push(format!("unknown effect {effect}"));
            }
            unused.remove(effect);
            allowed.insert(effect.to_owned());
          }
        }
      } else if let Some(list) = line.strip_prefix("Forbid ") {
        for effect in list.split(',').map(str::trim) {
          if !effects.contains(effect) || !forbidden.insert(effect.to_owned()) {
            errors.push(format!("invalid forbidden effect {effect}"));
          }
        }
      } else if let Some((key, value)) = line.split_once(" = ")
        && !value.trim().is_empty()
        && (!matches!(key, "Lifetime" | "Cost") || bound(value))
      {
        obligations.remove(key);
      }
    }
  }
  for effect in forbidden {
    if !unused.remove(&effect) {
      errors.push(format!("authorized forbidden effect {effect}"));
    }
  }
  errors.extend(obligations.into_iter().map(str::to_owned));
  errors.extend(
    requests
      .into_iter()
      .map(|request| format!("authorize {request}")),
  );
  errors.extend(
    unused
      .into_iter()
      .map(|effect| format!("unassigned effect {effect}")),
  );
  errors
}

fn variant(cx: &LateContext<'_>, resolution: Res) -> Option<DefId> {
  match resolution {
    Res::Def(DefKind::Variant, id) => Some(id),
    Res::Def(DefKind::Ctor(..), id) if cx.tcx.def_kind(cx.tcx.parent(id)) == DefKind::Variant => {
      Some(cx.tcx.parent(id))
    }
    _ => None,
  }
}

fn request_variant(cx: &LateContext<'_>, pattern: &Pat<'_>, request: DefId) -> Option<String> {
  let (path, node) = match pattern.kind {
    PatKind::TupleStruct(ref path, ..) | PatKind::Struct(ref path, ..) => (path, pattern.hir_id),
    PatKind::Expr(PatExpr {
      kind: PatExprKind::Path(path),
      hir_id,
      ..
    }) => (path, *hir_id),
    _ => return None,
  };
  let id = variant(cx, cx.qpath_res(path, node))?;
  (cx.tcx.parent(id) == request).then(|| cx.tcx.item_name(id).to_string())
}

impl<'tcx> LateLintPass<'tcx> for Explicit121TransitionContract {
  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if item.span.in_external_macro(cx.sess().source_map()) {
      return;
    }
    let Some(id) = machine::implementation(cx, item) else {
      return;
    };
    let mut permissions = Permissions::new();
    let gaps = missing(cx, id, &mut permissions);
    if gaps.is_empty() {
      self.permissions.insert(id, permissions);
    } else {
      span_lint_and_help(
        cx,
        EXPLICIT121_TRANSITION_CONTRACT,
        cx.tcx.def_span(id),
        format!("incomplete transition contract ({})", gaps.join(", ")),
        None,
        "declare the owner, finite lifetime and cost, failure, recovery and late events, then authorize initialization and each request with its permitted effects",
      );
    }
  }

  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if self.permissions.is_empty() {
      return;
    }
    let path = match expr.kind {
      ExprKind::Path(ref path) => path,
      ExprKind::Struct(path, ..) => path,
      _ => return,
    };
    let method = cx.tcx.hir_enclosing_body_owner(expr.hir_id).to_def_id();
    let Some(owner) = cx.tcx.trait_impl_of_assoc(method) else {
      return;
    };
    let Some(permissions) = self.permissions.get(&owner) else {
      return;
    };
    let Some(effect) = variant(cx, cx.qpath_res(path, expr.hir_id)) else {
      return;
    };
    if machine::associated(cx, owner, "Effect")
      .is_none_or(|adt| adt.did() != cx.tcx.parent(effect))
    {
      return;
    }
    let request = match cx.tcx.item_name(method).as_str() {
      "initialize" => Some("Initialize".to_owned()),
      "handle" => {
        let Some(request) = machine::associated(cx, owner, "Request") else {
          return;
        };
        cx.tcx
          .hir_parent_iter(expr.hir_id)
          .find_map(|(_, node)| match node {
            Node::Arm(arm) => request_variant(cx, arm.pat, request.did()),
            _ => None,
          })
      }
      _ => None,
    };
    let effect = cx.tcx.item_name(effect);
    let effect = effect.as_str();
    if !permissions.values().any(|allowed| allowed.contains(effect)) {
      span_lint_and_help(
        cx,
        EXPLICIT121_TRANSITION_CONTRACT,
        expr.span,
        format!("transition contract forbids `{effect}`"),
        None,
        "remove the forbidden effect or authorize it for the specific request",
      );
    } else if let Some(request) = request
      && permissions
        .get(&request)
        .is_some_and(|allowed| !allowed.contains(effect))
    {
      span_lint_and_help(
        cx,
        EXPLICIT121_TRANSITION_CONTRACT,
        expr.span,
        format!("transition `{request}` is not authorized to produce `{effect}`"),
        None,
        "remove the effect or review the initiator and update the transition's permitted effects",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
