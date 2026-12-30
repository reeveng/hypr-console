use rustc_lint::LateContext;
use rustc_middle::ty::{Ty, TyKind};

pub(crate) fn boolean_state(cx: &LateContext<'_>, value: Ty<'_>) -> bool {
  match value.peel_refs().kind() {
    TyKind::Bool => true,
    TyKind::Array(element, _) | TyKind::Slice(element) => boolean_state(cx, *element),
    TyKind::Tuple(elements) => elements.iter().any(|element| boolean_state(cx, element)),
    TyKind::Adt(adt, arguments) => {
      let id = adt.did();
      let name = cx.tcx.item_name(id);
      match (cx.tcx.crate_name(id.krate).as_str(), name.as_str()) {
        ("core", "AtomicBool") => true,
        ("core", "Option" | "Result" | "Cell" | "RefCell" | "Atomic")
        | ("alloc", "Box" | "Arc" | "Rc" | "Vec")
        | ("std", "Mutex" | "RwLock" | "Sender" | "SyncSender" | "Receiver")
        | ("atomig", "Atomic")
        | ("console_core_video_decoding_aomedia_video_1", "RelaxedAtomic") => {
          arguments.types().any(|inner| boolean_state(cx, inner))
        }
        _ => false,
      }
    }
    _ => false,
  }
}
