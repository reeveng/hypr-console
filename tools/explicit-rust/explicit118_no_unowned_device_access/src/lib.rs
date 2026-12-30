//! Keep raw device operations inside their designated adapters.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/operation.rs"]
mod operation;

use rustc_hir::{
  Expr, ExprKind, HirId, Item, Node,
  def_id::{DefId, LOCAL_CRATE},
};
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_span::Span;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT118: Keep raw device operations inside their designated adapters.
    pub EXPLICIT118_NO_UNOWNED_DEVICE_ACCESS,
    Deny,
    "Keep raw device operations inside their designated adapters."
}

enum Access {
  Port,
  Volatile,
  Control,
  Mapping,
  Queue,
}

fn access(cx: &LateContext<'_>, id: DefId) -> Option<Access> {
  let name = cx.tcx.item_name(id);
  let krate = cx.tcx.crate_name(id.krate);
  match (krate.as_str(), name.as_str()) {
    ("core", "read_volatile" | "write_volatile" | "volatile_load" | "volatile_store") => {
      Some(Access::Volatile)
    }
    ("rustix" | "libc", "ioctl") => Some(Access::Control),
    (_, "ioctl") if cx.tcx.is_foreign_item(id) => Some(Access::Control),
    ("console_kernel", "user_leaf" | "user_branch" | "install")
      if with_no_trimmed_paths!(cx.tcx.def_path_str(id)).contains("frame_mappings::") =>
    {
      Some(Access::Mapping)
    }
    ("console_kernel", "publish" | "activate_queue" | "submit")
      if with_no_trimmed_paths!(cx.tcx.def_path_str(id)).contains("virtio_block::") =>
    {
      Some(Access::Queue)
    }
    _ => None,
  }
}

fn owns(cx: &LateContext<'_>, site: HirId, access: Access) -> bool {
  let krate = cx.tcx.crate_name(LOCAL_CRATE);
  let module = cx.tcx.parent_module(site).to_def_id();
  let path = with_no_trimmed_paths!(cx.tcx.def_path_str(module));
  let path = path.strip_prefix(&format!("{krate}::")).unwrap_or(&path);
  match access {
    Access::Port => {
      krate.as_str() == "console_kernel"
        && matches!(path, "boot" | "pci" | "serial" | "timer" | "virtio")
    }
    Access::Control => matches!(
      (krate.as_str(), path),
      ("console_operating_system_linux_input", "kernel")
        | ("console_operating_system_linux_vulkan", "dma")
        | ("console_operating_system_linux_login", "display" | "system")
        | (
          "console_operating_system_linux_camera",
          "console_operating_system_linux_camera" | ""
        )
    ),
    Access::Volatile => {
      krate.as_str() == "console_kernel"
        && matches!(
          path,
          "frame_mappings"
            | "screen"
            | "amd_vi"
            | "background::startup"
            | "high_precision_timer"
            | "timer"
            | "virtio"
            | "virtio_block::interrupts"
            | "userspace::paging"
            | "xhci"
            | "xhci::ring"
        )
    }
    Access::Mapping => {
      krate.as_str() == "console_kernel" && matches!(path, "frame_mappings" | "userspace::paging")
    }
    Access::Queue => {
      krate.as_str() == "console_kernel"
        && (path == "virtio_block" || path.starts_with("virtio_block::"))
    }
  }
}

fn port_instruction(template: &str) -> bool {
  template.split(['\n', ';']).any(|line| {
    line.split_whitespace().next().is_some_and(|instruction| {
      matches!(
        instruction.to_ascii_lowercase().as_str(),
        "in" | "out" | "inb" | "inw" | "inl" | "outb" | "outw" | "outl"
      )
    })
  })
}

// Clearing a borrowed byte in Drop does not require a device adapter.
fn zeroizes(cx: &LateContext<'_>, site: HirId) -> bool {
  let Node::Expr(parent) = cx.tcx.parent_hir_node(site) else {
    return false;
  };
  let ExprKind::Call(_, [byte, value]) = parent.kind else {
    return false;
  };
  let method = cx.tcx.hir_enclosing_body_owner(site).to_def_id();
  cx.tcx
    .trait_impl_of_assoc(method)
    .is_some_and(|implementation| {
      Some(cx.tcx.impl_trait_ref(implementation).skip_binder().def_id)
        == cx.tcx.lang_items().drop_trait()
    })
    && cx.typeck_results().expr_ty(byte).is_ref()
    && cx.typeck_results().expr_ty(value) == cx.tcx.types.u8
    && clippy_utils::consts::ConstEvalCtxt::new(cx).eval(value)
      == Some(clippy_utils::consts::Constant::Int(0))
}

fn check(cx: &LateContext<'_>, id: DefId, site: Option<HirId>, span: Span) {
  let Some(access) = access(cx, id) else { return };
  if cx.tcx.item_name(id).as_str() == "write_volatile"
    && site.is_some_and(|site| zeroizes(cx, site))
  {
    return;
  }
  if site.is_some_and(|site| owns(cx, site, access)) {
    return;
  }
  span_lint_and_help(
    cx,
    EXPLICIT118_NO_UNOWNED_DEVICE_ACCESS,
    span,
    format!(
      "raw device operation `{}` escapes its owner",
      cx.tcx.item_name(id)
    ),
    None,
    "request a typed effect from the owning driver and keep register, mapping and queue access private to that adapter",
  );
}

impl<'tcx> LateLintPass<'tcx> for Explicit118NoUnownedDeviceAccess {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if let ExprKind::InlineAsm(asm) = expr.kind
      && asm
        .template_strs
        .iter()
        .any(|(template, ..)| port_instruction(template.as_str()))
      && !owns(cx, expr.hir_id, Access::Port)
    {
      span_lint_and_help(
        cx,
        EXPLICIT118_NO_UNOWNED_DEVICE_ACCESS,
        expr.span.source_callsite(),
        "raw port I/O escapes its owner",
        None,
        "request port I/O through the owning device adapter",
      );
    }
    if !expr.span.in_external_macro(cx.sess().source_map())
      && let Some(id) = operation::reference(cx, expr)
    {
      check(cx, id, Some(expr.hir_id), expr.span);
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let Some(id) = operation::exported(cx, item) {
      check(cx, id, None, item.span);
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
