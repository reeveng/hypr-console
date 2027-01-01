//! Check the service declarations of locally interpreted effects.
//! Only literal service slices and statically resolved calls are evidence.
//! Another effect dispatch owns its own operations, as do deferred closures.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/host.rs"]
mod host;
#[path = "../../shared/machine_contract.rs"]
mod machine_contract;

use clippy_utils::diagnostics::span_lint_hir_and_then;
use rustc_hir::def::{DefKind, Res};
use rustc_hir::def_id::{DefId, LocalDefId};
use rustc_hir::intravisit::{self, FnKind, Visitor};
use rustc_hir::{Arm, Body, Expr, ExprKind, FnDecl, Pat, PatExpr, PatExprKind, PatKind};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_middle::ty::{TyCtxt, TypeckResults};
use rustc_span::Span;
use std::collections::{HashMap, HashSet};

dylint_linting::impl_late_lint! {
    /// EXPLICIT111: an interpreted effect must name the services it uses.
    pub EXPLICIT111_UNDECLARED_SERVICE,
    Deny,
    "effect reaches an undeclared service",
    Explicit111UndeclaredService::default()
}

#[derive(Default)]
struct Explicit111UndeclaredService {
  declarations: HashMap<DefId, (Span, Vec<String>)>,
}

fn variant(tcx: TyCtxt<'_>, types: &TypeckResults<'_>, pat: &Pat<'_>) -> Option<DefId> {
  let (path, node) = match pat.kind {
    PatKind::TupleStruct(ref path, ..) | PatKind::Struct(ref path, ..) => (path, pat.hir_id),
    PatKind::Expr(PatExpr {
      kind: PatExprKind::Path(path),
      hir_id,
      ..
    }) => (path, *hir_id),
    _ => return None,
  };
  match types.qpath_res(path, node) {
    Res::Def(DefKind::Variant, id) => Some(id),
    Res::Def(DefKind::Ctor(..), id) if tcx.def_kind(tcx.parent(id)) == DefKind::Variant => {
      Some(tcx.parent(id))
    }
    _ => None,
  }
}

fn services(tcx: TyCtxt<'_>, types: &TypeckResults<'_>, slice: &Expr<'_>) -> Option<Vec<String>> {
  let ExprKind::AddrOf(_, _, list) = slice.kind else {
    return None;
  };
  let ExprKind::Array(entries) = list.kind else {
    return None;
  };
  entries
    .iter()
    .map(|entry| {
      let ExprKind::Path(ref path) = entry.kind else {
        return None;
      };
      let Res::Def(DefKind::Ctor(..), ctor) = types.qpath_res(path, entry.hir_id) else {
        return None;
      };
      Some(tcx.item_name(tcx.parent(ctor)).to_string())
    })
    .collect()
}

// Only attribute declarations from the returned Ok to the implementing enum.
// A match on some other value in the method is not a service declaration.
fn declarations<'tcx>(
  tcx: TyCtxt<'tcx>,
  types: &'tcx TypeckResults<'tcx>,
  body: &'tcx Expr<'tcx>,
  owner: rustc_middle::ty::AdtDef<'tcx>,
  declared: &mut HashMap<DefId, (Span, Vec<String>)>,
) {
  let ExprKind::Block(block, _) = body.kind else {
    return;
  };
  let Some(tail) = block.expr else { return };
  let ExprKind::Call(_, [value]) = tail.kind else {
    return;
  };
  if let Some(names) = services(tcx, types, value) {
    for case in owner.variants().iter() {
      declared.insert(case.def_id, (value.span, names.clone()));
    }
    return;
  }
  let ExprKind::Match(_, arms, _) = value.kind else {
    return;
  };
  let mut seen = HashSet::new();
  for arm in arms {
    let patterns = match arm.pat.kind {
      PatKind::Or(patterns) => patterns,
      _ => std::slice::from_ref(arm.pat),
    };
    for pat in patterns {
      let Some(id) = variant(tcx, types, pat) else {
        continue;
      };
      if tcx.parent(id) != owner.did() {
        continue;
      }
      // Payload-dependent services cannot be summarized as a single slice.
      if !seen.insert(id) {
        declared.remove(&id);
      } else if arm.guard.is_none()
        && let Some(names) = services(tcx, types, arm.body)
      {
        declared.insert(id, (arm.body.span, names));
      }
    }
  }
}

enum Requirements {
  Pure,
  Services(Vec<String>),
  Unknown(String),
}

#[allow(
  deprecated,
  reason = "service policy is exported as documentation metadata"
)]
fn strict(tcx: TyCtxt<'_>, id: DefId) -> bool {
  tcx.get_all_attrs(id).iter().any(|attr| {
    attr
      .doc_str()
      .is_some_and(|s| s.as_str().trim() == "Reject unknown services.")
  })
}

fn classify(tcx: TyCtxt<'_>, function: DefId) -> Requirements {
  let path = with_no_trimmed_paths!(tcx.def_path_str(function));
  let krate = tcx.crate_name(function.krate);
  if let Some((_, Some(service))) = host::operation(krate.as_str(), &path) {
    return Requirements::Services(vec![service.to_owned()]);
  }
  let promise = limit(tcx, function).or_else(|| {
    let contract = tcx.opt_associated_item(function)?.trait_item_def_id()?;
    limit(tcx, contract)
  });
  if let Some(names) = promise {
    return if names.is_empty() {
      Requirements::Pure
    } else {
      Requirements::Services(names)
    };
  }
  match path.as_str() {
    "core::bool::<impl bool>::then_some"
    | "std::string::String::len"
    | "std::vec::Vec::<T>::new"
    | "std::vec::Vec::<T, A>::push"
    | "alloc::vec::Vec::<T, A>::push"
    | "alloc::vec::Vec::<T>::new"
    | "core::str::<impl str>::len"
    | "std::fs::OpenOptions::new"
    | "std::fs::OpenOptions::read"
    | "std::process::Command::new"
    | "alloc::vec::Vec::push"
    | "alloc::vec::Vec::new" => Requirements::Pure,
    _ => Requirements::Unknown(path),
  }
}

impl Explicit111UndeclaredService {
  fn effects(
    &self,
    tcx: TyCtxt<'_>,
    types: &TypeckResults<'_>,
    pat: &Pat<'_>,
    found: &mut Vec<DefId>,
  ) {
    match pat.kind {
      PatKind::Or(patterns) => {
        for case in patterns {
          self.effects(tcx, types, case, found);
        }
      }
      PatKind::Binding(_, _, _, Some(inner)) => self.effects(tcx, types, inner, found),
      _ => {
        let Some(id) = variant(tcx, types, pat) else {
          return;
        };
        if self.declarations.contains_key(&id) {
          if !found.contains(&id) {
            found.push(id);
          }
        } else if let PatKind::TupleStruct(_, [inner], _) = pat.kind
          && tcx.crate_name(id.krate).as_str() == "console_program_contract"
          && tcx.item_name(id).as_str() == "Custom"
        {
          self.effects(tcx, types, inner, found);
        }
      }
    }
  }
}

struct Calls<'a, 'tcx> {
  tcx: TyCtxt<'tcx>,
  types: &'tcx TypeckResults<'tcx>,
  pass: Option<&'a Explicit111UndeclaredService>,
  calls: Vec<(Option<DefId>, Span)>,
}

impl<'tcx> Visitor<'tcx> for Calls<'_, 'tcx> {
  fn visit_arm(&mut self, arm: &'tcx Arm<'tcx>) {
    let mut nested = Vec::new();
    if let Some(pass) = self.pass {
      pass.effects(self.tcx, self.types, arm.pat, &mut nested);
    }
    if nested.is_empty() {
      intravisit::walk_arm(self, arm);
    }
  }

  fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
    let call = match expr.kind {
      ExprKind::MethodCall(..) => self.types.type_dependent_def_id(expr.hir_id),
      ExprKind::Call(callee, _) => match callee.kind {
        ExprKind::Path(ref path) => self.types.qpath_res(path, callee.hir_id).opt_def_id(),
        _ => None,
      },
      _ => None,
    };
    match call {
      Some(id) if matches!(self.tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn) => {
        self.calls.push((Some(id), expr.span));
      }
      Some(id) if matches!(self.tcx.def_kind(id), DefKind::Ctor(..)) => {}
      _ if matches!(expr.kind, ExprKind::Call(..) | ExprKind::MethodCall(..)) => {
        self.calls.push((None, expr.span));
      }
      _ => {}
    }
    intravisit::walk_expr(self, expr);
  }
}

// A function's public upper bound travels in ordinary Rust metadata, including
// for non-inline functions. Module limits constrain definitions only.
#[allow(deprecated, reason = "read the complete list of doc strings")]
fn limit(tcx: TyCtxt<'_>, id: DefId) -> Option<Vec<String>> {
  tcx.get_all_attrs(id).iter().find_map(|attr| {
    let line = attr.doc_str()?;
    let line = line.as_str().trim();
    if line == "Uses no services." {
      return Some(Vec::new());
    }
    let names = line.strip_prefix("Uses services ")?.strip_suffix('.')?;
    Some(
      names
        .split(',')
        .map(|s| s.trim().trim_matches('`').to_owned())
        .collect(),
    )
  })
}

fn requirements<'tcx>(
  tcx: TyCtxt<'tcx>,
  expr: &'tcx Expr<'tcx>,
  guard: Option<&'tcx Expr<'tcx>>,
  types: &'tcx TypeckResults<'tcx>,
  pass: Option<&Explicit111UndeclaredService>,
  mut report: impl FnMut(Result<&str, &str>, &[Span], Span),
) {
  let mut pending = vec![(expr, types, Vec::new())];
  if let Some(guard) = guard {
    pending.push((guard, types, Vec::new()));
  }
  let mut visited = HashSet::from([expr.hir_id.owner.def_id]);
  let mut reported = HashSet::new();
  while let Some((expr, types, chain)) = pending.pop() {
    let mut found = Calls {
      tcx,
      types,
      pass,
      calls: Vec::new(),
    };
    found.visit_expr(expr);
    for (function, span) in found.calls {
      let Some(function) = function else {
        report(Err("indirect call"), &chain, span);
        continue;
      };
      match classify(tcx, function) {
        Requirements::Pure => {}
        Requirements::Services(names) => {
          for required in names {
            if reported.insert(required.clone()) {
              report(Ok(&required), &chain, span);
            }
          }
        }
        Requirements::Unknown(name) => {
          if let Some(local) = function.as_local()
            && let Some(body) = tcx.hir_maybe_body_owned_by(local)
            && tcx.trait_of_assoc(function).is_none()
          {
            if visited.insert(local) {
              let mut path = chain.clone();
              path.push(span);
              pending.push((body.value, tcx.typeck_body(body.id()), path));
            }
          } else if reported.insert(name.clone()) {
            report(Err(&name), &chain, span);
          }
        }
      }
    }
  }
}

fn unknown(cx: &LateContext<'_>, node: rustc_hir::HirId, name: &str, chain: &[Span], span: Span) {
  span_lint_hir_and_then(
    cx,
    EXPLICIT111_UNDECLARED_SERVICE,
    node,
    chain.first().copied().unwrap_or(span),
    format!("unknown service requirements for `{name}`"),
    |diagnostic| {
      for &step in chain {
        diagnostic.span_note(step, "through this call");
      }
      diagnostic.span_note(
        span,
        "declare the service limit on the callee or its trait method",
      );
    },
  );
}

impl<'tcx> LateLintPass<'tcx> for Explicit111UndeclaredService {
  fn check_crate(&mut self, cx: &LateContext<'tcx>) {
    let tcx = cx.tcx;
    for id in tcx.hir_body_owners() {
      if tcx.def_kind(id) == DefKind::AssocFn
        && tcx.item_name(id.to_def_id()).as_str() == "services"
        && let Some(implementation) = tcx.trait_impl_of_assoc(id.to_def_id())
        && let reference = tcx.impl_trait_ref(implementation).skip_binder()
        && let interface = reference.def_id
        && machine_contract::is_owner(tcx.crate_name(interface.krate).as_str())
        && tcx.item_name(interface).as_str() == "EffectDependencies"
        && let Some(owner) = reference.self_ty().ty_adt_def()
        && owner.is_enum()
        && let Some(body) = tcx.hir_maybe_body_owned_by(id)
      {
        declarations(
          tcx,
          tcx.typeck_body(body.id()),
          body.value,
          owner,
          &mut self.declarations,
        );
      }
    }
  }

  fn check_fn(
    &mut self,
    cx: &LateContext<'tcx>,
    _: FnKind<'tcx>,
    _: &'tcx FnDecl<'tcx>,
    body: &'tcx Body<'tcx>,
    _: Span,
    item: LocalDefId,
  ) {
    let tcx = cx.tcx;
    let mut bounds = Vec::new();
    // A caller through the trait can see only the trait's promise. Check it
    // independently of any limits on the implementation or its module.
    let contract = tcx
      .opt_associated_item(item.to_def_id())
      .and_then(|method| method.trait_item_def_id());
    if let Some(method) = contract
      && let Some(allowed) = limit(tcx, method)
    {
      bounds.push((method, allowed));
    }
    let mut reject_unknown = contract.is_some_and(|id| strict(tcx, id));
    let mut current = Some(item.to_def_id());
    while let Some(id) = current {
      if id == item.to_def_id() || matches!(tcx.def_kind(id), DefKind::Mod | DefKind::Impl { .. })
      {
        reject_unknown |= strict(tcx, id);
        if let Some(allowed) = limit(tcx, id) {
          bounds.push((id, allowed));
        }
      }
      current = tcx.opt_parent(id);
    }
    if bounds.is_empty() && !reject_unknown {
      return;
    }
    requirements(
      tcx,
      body.value,
      None,
      tcx.typeck_body(body.id()),
      None,
      |required, chain, span| {
        let required = match required {
          Ok(name) => name,
          Err(name) => {
            if reject_unknown {
              unknown(cx, body.value.hir_id, name, chain, span);
            }
            return;
          }
        };
        if let Some((owner, _)) = bounds
          .iter()
          .find(|(_, names)| !names.iter().any(|name| name == required))
        {
          span_lint_hir_and_then(
            cx,
            EXPLICIT111_UNDECLARED_SERVICE,
            body.value.hir_id,
            chain.first().copied().unwrap_or(span),
            format!("service limit excludes `Service::{required}`"),
            |diagnostic| {
              if Some(*owner) == contract {
                diagnostic.note(format!(
                  "required by trait method `{}`",
                  tcx.def_path_str(*owner)
                ));
              } else {
                diagnostic.span_note(tcx.def_span(*owner), "limit declared here");
              }
              for &step in chain {
                diagnostic.span_note(step, "through this call");
              }
              if !chain.is_empty() {
                diagnostic.span_note(span, "service used here");
              }
            },
          );
        }
      },
    );
  }

  fn check_arm(&mut self, cx: &LateContext<'tcx>, arm: &'tcx Arm<'tcx>) {
    if self.declarations.is_empty() || arm.span.from_expansion() {
      return;
    }
    let tcx = cx.tcx;
    let mut effects = Vec::new();
    self.effects(tcx, cx.typeck_results(), arm.pat, &mut effects);
    if effects.is_empty() {
      return;
    }
    requirements(
      tcx,
      arm.body,
      arm.guard,
      cx.typeck_results(),
      Some(self),
      |required, chain, span| {
        let Ok(required) = required else { return };
        for id in &effects {
          let (declaration, allowed) = &self.declarations[id];
          if allowed.iter().any(|name| name == required) {
            continue;
          }
          span_lint_hir_and_then(
            cx,
            EXPLICIT111_UNDECLARED_SERVICE,
            arm.hir_id,
            arm.pat.span,
            format!(
              "effect `{}` uses undeclared service `Service::{required}`",
              tcx.item_name(*id)
            ),
            |diagnostic| {
              diagnostic.span_note(*declaration, "services declared here");
              for &step in chain {
                diagnostic.span_note(step, "through this call");
              }
              diagnostic.span_note(span, "service used here");
            },
          );
        }
      },
    );
  }
}

#[test]
fn ui() {
  dylint_testing::ui_test_example(env!("CARGO_PKG_NAME"), "services");
}
