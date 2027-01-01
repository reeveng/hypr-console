//! Only substitute operations with an existing provider and the original result type.

use clippy_utils::ty::implements_trait;
use rustc_hir::{Expr, ExprKind, HirId, Node, PatKind, def::DefKind, def_id::DefId};
use rustc_lint::{LateContext, LintContext};
use rustc_middle::ty;
use rustc_span::{Span, Symbol};

#[path = "../../shared/provider.rs"]
mod provider;

use provider::{dependency, exported};

fn call<'tcx>(cx: &LateContext<'tcx>, site: HirId) -> Option<&'tcx Expr<'tcx>> {
  let Node::Expr(expr) = cx.tcx.hir_node(site) else {
    return None;
  };
  match expr.kind {
    ExprKind::MethodCall(..) => Some(expr),
    ExprKind::Path(_) => match cx.tcx.parent_hir_node(site) {
      Node::Expr(parent) if matches!(parent.kind, ExprKind::Call(callee, _) if callee.hir_id == site) => {
        Some(parent)
      }
      _ => None,
    },
    _ => None,
  }
}

fn snippet(cx: &LateContext<'_>, span: Span) -> Option<String> {
  let text = cx.sess().source_map().span_to_snippet(span).ok()?;
  (!text.contains("//") && !text.contains("/*")).then_some(text)
}

// A matching parameter takes precedence over the host. Ambiguity, a
// different associated type, or a possible shadow leaves a manual diagnostic.
enum Provider {
  Injected(String),
  Host,
}

fn provider<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  interface: Option<DefId>,
  instant: Option<ty::Ty<'tcx>>,
  hosted: bool,
) -> Option<Provider> {
  let owner = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
  if !matches!(cx.tcx.def_kind(owner), DefKind::Fn | DefKind::AssocFn) {
    return None;
  }
  let body = cx.tcx.hir_body_owned_by(owner);
  let mut found = None;
  if let Some(interface) = interface {
    for param in body.params {
      let parameter = cx.typeck_results().pat_ty(param.pat);
      let target = parameter.peel_refs();
      if !implements_trait(cx, target, interface, &[]) {
        continue;
      }
      let ty::Ref(_, inner, access) = *parameter.kind() else {
        return None;
      };
      let PatKind::Binding(_, _, name, None) = param.pat.kind else {
        return None;
      };
      if found.is_some()
        || inner != target
        || !target.is_sized(cx.tcx, cx.typing_env())
        || param.pat.span.from_expansion()
      {
        return None;
      }
      if let Some(expected) = instant {
        if cx.get_associated_type(target, interface, Symbol::intern("Instant"))? != expected {
          return None;
        }
      } else if !access.is_mut() {
        return None;
      }
      let prefix = body.value.span.with_hi(expr.span.lo());
      let source = cx.sess().source_map().span_to_snippet(prefix).ok()?;
      if source
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == name.as_str())
      {
        return None;
      }
      found = Some(Provider::Injected(snippet(cx, name.span)?));
    }
  }
  found.or_else(|| hosted.then_some(Provider::Host))
}

fn hosted_clock(cx: &LateContext<'_>) -> Option<()> {
  let root = dependency(cx, "console_operating_system_waiting")?;
  let module = exported(cx, root, "clock", DefKind::Mod)?;
  exported(cx, module, "SystemMonotonicClock", DefKind::Struct)?;
  Some(())
}

fn clock_fix<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  hosted: bool,
) -> Option<(Span, String)> {
  let (instant, start) = match expr.kind {
    ExprKind::Call(_, []) => (cx.typeck_results().expr_ty(expr), None),
    ExprKind::MethodCall(_, receiver, [], _) => {
      let ty = cx.typeck_results().expr_ty(receiver);
      if !matches!(receiver.kind, ExprKind::Path(_)) || ty.is_ref() {
        return None;
      }
      (ty, Some(snippet(cx, receiver.span)?))
    }
    _ => return None,
  };
  let ty::Adt(value, _) = instant.kind() else {
    return None;
  };
  if !cx
    .tcx
    .is_diagnostic_item(Symbol::intern("Instant"), value.did())
  {
    return None;
  }
  let clock = dependency(cx, "console_core_time")
    .and_then(|root| exported(cx, root, "MonotonicClock", DefKind::Trait));
  let read = match provider(cx, expr, clock, Some(instant), hosted)? {
    Provider::Injected(source) => {
      let effect = format!(
        "::console_core_time::Effect::run(::console_core_time::monotonic_time(), &mut &*{source})"
      );
      match start {
        None => effect,
        Some(start) => {
          if start.trim_start_matches("r#") == "now" {
            return None;
          }
          let root = dependency(cx, "console_core_time")?;
          exported(cx, root, "ElapsedTime", DefKind::Trait)?;
          format!(
            "{effect}.map(|now| ::console_core_time::ElapsedTime::time_since_or_zero(now, {start}))"
          )
        }
      }
    }
    Provider::Host => {
      hosted_clock(cx)?;
      let method = match start {
        Some(start) => format!("elapsed_since({start})"),
        None => "observe()".to_owned(),
      };
      format!("::console_operating_system_waiting::clock::SystemMonotonicClock::{method}")
    }
  };
  if let Node::LetStmt(local) = cx.tcx.parent_hir_node(expr.hir_id)
    && local.init.is_some_and(|init| init.hir_id == expr.hir_id)
    && local.ty.is_none()
    && local.els.is_none()
    && matches!(local.pat.kind, PatKind::Binding(_, _, _, None))
    && !local.pat.span.from_expansion()
  {
    let span = local.pat.span.to(expr.span);
    snippet(cx, span)?;
    let binding = snippet(cx, local.pat.span)?;
    return Some((
      span,
      format!("::core::result::Result::Ok({binding}) = {read}"),
    ));
  }
  let owner = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
  if cx
    .sess()
    .source_map()
    .span_to_snippet(cx.tcx.def_span(owner))
    .ok()?
    .contains("observed")
  {
    return None;
  }
  Some((
    expr.span,
    format!("{{ let ::core::result::Result::Ok(observed) = {read}; observed }}"),
  ))
}

// The file itself is the issued capability. Reuse it even in a library
// that has no ambient filesystem provider.
fn file_fix<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  operation: &str,
) -> Option<(Span, String)> {
  let ExprKind::MethodCall(_, receiver, arguments, _) = expr.kind else {
    return None;
  };
  // run_shared takes the effect first. Only move a plain value ahead of
  // borrowing the handle, never an expression that could change the file.
  let argument = match arguments {
    [] => String::new(),
    [value]
      if !value.span.from_expansion()
        && matches!(value.kind, ExprKind::Path(_) | ExprKind::Lit(_)) =>
    {
      snippet(cx, value.span)?
    }
    _ => return None,
  };
  if !matches!(receiver.kind, ExprKind::Path(_)) || receiver.span.from_expansion() {
    return None;
  }
  let root = dependency(cx, "console_operating_system_atomic_writes")?;
  exported(cx, root, "run_shared", DefKind::Fn)?;
  let module = exported(cx, root, "filesystem", DefKind::Mod)?;
  exported(cx, module, operation, DefKind::Fn)?;
  let file = snippet(cx, receiver.span)?;
  let ty = cx.typeck_results().expr_ty(receiver);
  let ty::Adt(value, _) = ty.peel_refs().kind() else {
    return None;
  };
  if cx.tcx.def_path_str(value.did()) != "std::fs::File" {
    return None;
  }
  let borrow = if ty.is_ref() { "" } else { "&" };
  Some((
    expr.span,
    format!(
      "::console_operating_system_atomic_writes::run_shared(::console_operating_system_atomic_writes::filesystem::{operation}({argument}), {borrow}{file})"
    ),
  ))
}

pub(super) fn replacement<'tcx>(
  cx: &LateContext<'tcx>,
  site: HirId,
  path: &str,
  hosted: bool,
) -> Option<(Span, String)> {
  let expr = call(cx, site)?;
  if expr.span.from_expansion() || cx.sess().opts.externs.get("core").is_some() {
    return None;
  }
  let original = snippet(cx, expr.span)?;
  let operation = match path {
    "std::time::Instant::now" | "std::time::Instant::elapsed" => {
      return clock_fix(cx, expr, hosted);
    }
    "std::fs::metadata" | "std::path::Path::metadata" => "metadata",
    "std::fs::symlink_metadata" | "std::path::Path::symlink_metadata" => "link_metadata",
    "std::fs::read_link" | "std::path::Path::read_link" => "read_link",
    "std::fs::canonicalize" | "std::path::Path::canonicalize" => "canonicalize",
    "std::fs::File::open" => "open_read_only",
    "std::fs::File::metadata" => return file_fix(cx, expr, "file_metadata"),
    "std::fs::File::sync_all" => return file_fix(cx, expr, "sync_file"),
    "std::fs::File::set_len" => return file_fix(cx, expr, "set_file_length"),
    "std::fs::File::set_modified" => return file_fix(cx, expr, "set_file_modified"),
    "std::fs::File::set_permissions" => return file_fix(cx, expr, "set_file_permissions"),
    _ => return None,
  };
  let arguments = match expr.kind {
    ExprKind::Call(callee, [_]) if !callee.span.from_expansion() => {
      let arguments = original
        .strip_prefix(&snippet(cx, callee.span)?)?
        .trim_start();
      if !arguments.starts_with('(') || !arguments.ends_with(')') {
        return None;
      }
      arguments.to_owned()
    }
    ExprKind::MethodCall(_, receiver, [], _) if matches!(receiver.kind, ExprKind::Path(_)) => {
      let ty::Adt(value, _) = cx.typeck_results().expr_ty(receiver).peel_refs().kind() else {
        return None;
      };
      if !matches!(
        cx.tcx.def_path_str(value.did()).as_str(),
        "std::path::Path" | "std::path::PathBuf"
      ) {
        return None;
      }
      format!("(&{})", snippet(cx, receiver.span)?)
    }
    _ => return None,
  };
  let root = dependency(cx, "console_operating_system_atomic_writes")?;
  let module = exported(cx, root, "filesystem", DefKind::Mod)?;
  exported(cx, module, operation, DefKind::Fn)?;
  let files = exported(cx, module, "FileSystem", DefKind::Trait);
  let provider = provider(cx, expr, files, None, hosted)?;
  let effect = format!("::console_operating_system_atomic_writes::filesystem::{operation}{arguments}");
  let replacement = match provider {
    Provider::Injected(source) => {
      format!("::console_operating_system_atomic_writes::Effect::run({effect}, &mut *{source})")
    }
    Provider::Host => {
      exported(cx, root, "LocalFiles", DefKind::Struct)?;
      format!("::console_operating_system_atomic_writes::LocalFiles::run({effect})")
    }
  };
  Some((expr.span, replacement))
}
