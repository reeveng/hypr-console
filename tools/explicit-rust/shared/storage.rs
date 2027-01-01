//! Optional hosted and allocating adapters may own collections. The audit also
//! builds freestanding libraries with both features disabled.
use rustc_hir::def_id::CRATE_DEF_ID;
use rustc_lint::{LateContext, LintContext};
use rustc_middle::ty::{Ty, TyKind};
use rustc_span::{Symbol, sym};

pub fn minimum(cx: &LateContext<'_>) -> bool {
  rustc_hir::find_attr!(cx.tcx, CRATE_DEF_ID, NoStd)
    && !cx.sess().opts.test
    && (dylint_linting::config_or_default::<bool>("minimum-storage")
      || !["alloc", "std"].iter().any(|name| {
        cx.sess()
          .config
          .contains(&(sym::feature, Some(Symbol::intern(name))))
      }))
}

pub fn collection(cx: &LateContext<'_>, ty: Ty<'_>) -> Option<Symbol> {
  let TyKind::Adt(adt, _) = ty.kind() else {
    return None;
  };
  let id = adt.did();
  let name = cx.tcx.item_name(id);
  match (cx.tcx.crate_name(id.krate).as_str(), name.as_str()) {
    (
      "alloc",
      "Vec" | "String" | "Box" | "Rc" | "Arc" | "VecDeque" | "LinkedList" | "BTreeMap"
      | "BTreeSet" | "BinaryHeap",
    )
    | ("std" | "hashbrown", "HashMap" | "HashSet") => Some(name),
    _ => None,
  }
}
