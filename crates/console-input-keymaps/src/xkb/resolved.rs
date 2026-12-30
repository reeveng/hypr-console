use crate::Keycode;
use crate::Keysym;
use crate::ModifierIndex;
use crate::ModifierMask;
use crate::builder::Redirect;
use crate::by_variant::Variant;
use crate::xkb::controls::ControlMask;
use crate::xkb::group::GroupChange;
use crate::xkb::group::GroupIdx;
use crate::xkb::group::GroupMask;
use crate::xkb::group_component::GroupComponent;
use crate::xkb::indicator::IndicatorIdx;
use crate::xkb::interner::Interned;
use crate::xkb::keymap::KeyOverlay;
use crate::xkb::keymap::RadioSelection;
use crate::xkb::keymap::actions::{Affect, ClearLocks, SecondLatch};
use crate::xkb::level::Level;
use crate::xkb::mod_component::ModComponentMask;
use crate::xkb::modmap::ModifierTree;
use crate::xkb::modmap::Vmodmap;
use crate::xkb::radio_group::RadioGroup;
use crate::xkb::span::Span;
use crate::xkb::span::Spanned;
use console_core_arithmetic::WithinLimitsSubtract;
use console_core_iteration::Emptiness;
use console_core_never::Never;
use hashbrown::DefaultHashBuilder;
use hashbrown::HashMap;
use indexmap::IndexMap;

#[derive(Debug)]
pub(crate) struct Resolved {
  pub(crate) name: Option<Spanned<Interned>>,
  pub(crate) mods: Vmodmap,
  pub(crate) keycodes: ResolvedKeycodes,
  pub(crate) types: ResolvedTypes,
  pub(crate) compat: ResolvedCompat,
  pub(crate) symbols: ResolvedSymbols,
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub(crate) struct Filter {
  pub(crate) predicate: Predicate,
  pub(crate) mask: Spanned<ModifierMask>,
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub(crate) enum Predicate {
  NoneOf,
  AnyOfOrNone,
  AnyOf,
  AllOf,
  Exactly,
}

#[derive(Default, Debug)]
pub(crate) struct ResolvedKeycodes {
  pub(crate) indicators: Vec<Indicator>,
  pub(crate) keycode_to_name: HashMap<Keycode, Interned>,
  pub(crate) name_to_key: HashMap<Interned, ResolvedKey>,
}

#[derive(Debug)]
pub(crate) struct ResolvedKey {
  pub(crate) name: Spanned<Interned>,
  pub(crate) kind: ResolvedKeyKind,
}

#[derive(Copy, Clone, Debug)]
pub(crate) enum ResolvedKeyKind {
  Real(Spanned<Keycode>),
  Alias(Spanned<Interned>, Keycode, Option<Spanned<Interned>>),
}

#[derive(Debug)]
pub(crate) struct Indicator {
  pub(crate) idx: Spanned<IndicatorIdx>,
  pub(crate) name: Spanned<Interned>,
  pub(crate) virt: Option<Span>,
}

#[derive(Default, Debug)]
pub(crate) struct ResolvedTypes {
  pub(crate) default: ResolvedKeyType,
  pub(crate) key_types: HashMap<Interned, ResolvedKeyTypeWithName>,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedKeyTypeWithName {
  pub(crate) name: Spanned<Interned>,
  pub(crate) ty: ResolvedKeyType,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct ResolvedKeyType {
  pub(crate) modifiers: Option<Spanned<ModifierTree>>,
  pub(crate) map: Vec<(ModifierTree, Spanned<Level>)>,
  pub(crate) preserved: Vec<(ModifierTree, Spanned<ModifierTree>)>,
  pub(crate) map_preserve: Vec<(ModifierMask, Spanned<Level>, Option<Spanned<ModifierMask>>)>,
  pub(crate) names: HashMap<Level, Spanned<Interned>>,
  pub(crate) num_levels: u32,
}

#[derive(Default, Debug)]
pub(crate) struct ResolvedCompat {
  pub(crate) interp_default: Interp,
  pub(crate) interps:
    IndexMap<(Option<Keysym>, Option<Filter>), InterpWithKey, DefaultHashBuilder>,
  pub(crate) interps_sorted: Vec<InterpWithKey>,
  pub(crate) indicator_map_default: IndicatorMap,
  pub(crate) indicator_maps: IndexMap<Interned, IndicatorMapWithKey, DefaultHashBuilder>,
  pub(crate) action_defaults: ActionDefaults,
}

#[derive(Default, Debug)]
pub(crate) struct ActionDefaults {
  pub(crate) no_action: ResolvedNoAction,
  pub(crate) void_action: ResolvedVoidAction,
  pub(crate) mods_set: ResolvedModsSet,
  pub(crate) mods_latch: ResolvedModsLatch,
  pub(crate) mods_lock: ResolvedModsLock,
  pub(crate) group_set: ResolvedGroupSet,
  pub(crate) group_latch: ResolvedGroupLatch,
  pub(crate) group_lock: ResolvedGroupLock,
  pub(crate) redirect_key: ResolvedRedirectKey,
  pub(crate) set_controls: ResolvedSetControls,
  pub(crate) lock_controls: ResolvedLockControls,
}

#[derive(Debug)]
pub(crate) struct InterpWithKey {
  pub(crate) keysym: Option<Spanned<Keysym>>,
  pub(crate) filter: Option<Spanned<Filter>>,
  pub(crate) interp: Interp,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum RepeatSetting {
  LayoutDefault,
  Enabled,
  Disabled,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum Locking {
  Enabled,
  Disabled,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Interp {
  pub(crate) actions: Option<Spanned<Vec<Spanned<ResolvedAction>>>>,
  pub(crate) virtual_modifier: Option<Spanned<ModifierIndex>>,
  pub(crate) repeat: Option<Spanned<RepeatSetting>>,
  pub(crate) reachability: Option<Spanned<Reachability>>,
  pub(crate) locking: Option<Spanned<Locking>>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum Reachability {
  LevelOne,
  EveryLevel,
}

impl Interp {
  pub(crate) fn reach(&self) -> Result<Reachability, Never> {
    Ok(match self.reachability {
      Some(setting) => setting.val,
      None => Reachability::EveryLevel,
    })
  }
}

#[derive(Debug)]
pub(crate) struct IndicatorMapWithKey {
  pub(crate) name: Spanned<Interned>,
  pub(crate) indicator_map: IndicatorMap,
}

#[derive(Copy, Clone, Debug)]
pub(crate) enum IndicatorSlot {
  Physical(IndicatorIdx),
  Virtual(IndicatorIdx),
}

#[derive(Clone, Default, Debug)]
pub(crate) struct IndicatorMap {
  pub(crate) slot: Option<IndicatorSlot>,
  pub(crate) modifiers: Option<Spanned<ModifierTree>>,
  pub(crate) groups: Option<Spanned<GroupMask>>,
  pub(crate) controls: Option<Spanned<ControlMask>>,
  pub(crate) which_modifier_state: Option<Spanned<ModComponentMask>>,
  pub(crate) which_group_state: Option<Spanned<GroupComponent>>,
}

#[derive(Default, Clone, Debug)]
pub(crate) struct SymbolsKey {
  pub(crate) groups: Vec<SymbolsKeyGroup>,
  pub(crate) default_key_type: Option<Spanned<KeyTypeRef>>,
  pub(crate) virtualmodifiers: Option<Spanned<ModifierMask>>,
  pub(crate) repeating: Option<Spanned<RepeatSetting>>,
  pub(crate) groups_redirect: Option<Spanned<GroupsRedirect>>,
  pub(crate) modmap: ModifierMask,
  pub(crate) behavior: Option<Spanned<SymbolsKeyBehavior>>,
  pub(crate) allow_none: u32,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum SymbolsKeyBehavior {
  Locks(Locking),
  Overlay((KeyOverlay, Interned, Keycode)),
  RadioGroup(RadioSelection, RadioGroup),
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum GroupsRedirect {
  Wrap,
  Clamp,
  Redirect(GroupIdx),
}

#[derive(Default, Clone, Debug)]
pub(crate) struct SymbolsKeyGroup {
  pub(crate) levels: Vec<SymbolsKeyLevel>,
  pub(crate) reachable_levels: u32,
  pub(crate) key_type: Option<KeyTypeRef>,
  pub(crate) symbols_written: Written,
  pub(crate) actions_written: Written,
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Written {
  Explicitly,
  #[default]
  Implicitly,
}

impl Written {
  pub(crate) fn either(self, other: Self) -> Result<Self, Never> {
    Ok(match self {
      Written::Explicitly => Written::Explicitly,
      Written::Implicitly => other,
    })
  }
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  allow(
    explicit080_macro_budget,
    reason = "A single list keeps the built-in key types, their positions and their XKB names together."
  )
)]
macro_rules! built_in_keytypes {
  ($($kind:ident => ($position:literal, $name:literal)),+ $(,)?) => {
    #[derive(Copy, Clone, Debug, Eq, PartialEq)]
    pub(crate) enum BuiltInKeytype {
      $($kind,)+
    }

    impl Variant for BuiltInKeytype {
      const ALL: &'static [Self] = &[$(Self::$kind,)+];

      fn position(self) -> u32 {
        match self {
          $(Self::$kind => $position,)+
        }
      }
    }

    impl BuiltInKeytype {
      pub(crate) const fn name(self) -> Result<&'static str, Never> {
        Ok(match self {
          $(Self::$kind => $name,)+
        })
      }
    }
  };
}

built_in_keytypes! {
  OneLevel => (0, "ONE_LEVEL"),
  Alphabetic => (1, "ALPHABETIC"),
  Keypad => (2, "KEYPAD"),
  TwoLevel => (3, "TWO_LEVEL"),
  FourLevelAlphabetic => (4, "FOUR_LEVEL_ALPHABETIC"),
  FourLevelSemialphabetic => (5, "FOUR_LEVEL_SEMIALPHABETIC"),
  FourLevelKeypad => (6, "FOUR_LEVEL_KEYPAD"),
  FourLevel => (7, "FOUR_LEVEL"),
}

#[derive(Copy, Clone, Debug)]
pub(crate) enum KeyTypeRef {
  BuiltIn(BuiltInKeytype),
  Named(Spanned<Interned>),
}

#[derive(Default, Clone, Debug)]
pub(crate) struct SymbolsKeyLevel {
  pub(crate) symbols: Vec<Spanned<Keysym>>,
  pub(crate) actions: Vec<Spanned<ResolvedAction>>,
}

#[derive(Debug)]
pub(crate) struct SymbolsKeyWithKey {
  pub(crate) name: Spanned<Interned>,
  pub(crate) code: Keycode,
  pub(crate) key: SymbolsKey,
}

#[derive(Debug)]
pub(crate) struct ModMapEntryWithKey {
  pub(crate) key: Spanned<ModMapField>,
  pub(crate) modifier: Option<Spanned<ModifierIndex>>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum ModMapField {
  Keysym(Keysym, Option<Keycode>),
  Keycode(Keycode),
}

#[derive(Default, Debug)]
pub(crate) struct ResolvedSymbols {
  pub(crate) mod_map_entries: IndexMap<ModMapField, ModMapEntryWithKey, DefaultHashBuilder>,
  pub(crate) action_defaults: ActionDefaults,
  pub(crate) key_default: SymbolsKey,
  pub(crate) keys: HashMap<Keycode, SymbolsKeyWithKey>,
  pub(crate) group_names: Vec<Option<(GroupIdx, Spanned<Interned>)>>,
}

#[expect(
  clippy::enum_variant_names,
  reason = "every resolved action is named for the action it resolves"
)]
#[derive(Clone, Debug)]
pub(crate) enum ResolvedAction {
  ResolvedNoAction(ResolvedNoAction),
  ResolvedVoidAction(ResolvedVoidAction),
  ResolvedModsSet(ResolvedModsSet),
  ResolvedModsLatch(ResolvedModsLatch),
  ResolvedModsLock(ResolvedModsLock),
  ResolvedGroupSet(ResolvedGroupSet),
  ResolvedGroupLatch(ResolvedGroupLatch),
  ResolvedGroupLock(ResolvedGroupLock),
  ResolvedRedirectKey(ResolvedRedirectKey),
  ResolvedSetControls(ResolvedSetControls),
  ResolvedLockControls(ResolvedLockControls),
}

#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct ResolvedNoAction;

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ResolvedVoidAction;

#[derive(Clone, Debug)]
pub(crate) enum ResolvedActionMods {
  ModMap,
  Explicit(ModifierTree),
}

#[derive(Clone, Default, Debug)]
pub(crate) struct ResolvedModsSet {
  pub(crate) clear_locks: Option<Spanned<ClearLocks>>,
  pub(crate) modifiers: Option<Spanned<ResolvedActionMods>>,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct ResolvedModsLatch {
  pub(crate) clear_locks: Option<Spanned<ClearLocks>>,
  pub(crate) latch_to_lock: Option<Spanned<SecondLatch>>,
  pub(crate) modifiers: Option<Spanned<ResolvedActionMods>>,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct ResolvedModsLock {
  pub(crate) modifiers: Option<Spanned<ResolvedActionMods>>,
  pub(crate) affect: Option<Spanned<Affect>>,
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ResolvedGroupSet {
  pub(crate) group: Option<Spanned<GroupChange>>,
  pub(crate) clear_locks: Option<Spanned<ClearLocks>>,
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ResolvedGroupLatch {
  pub(crate) group: Option<Spanned<GroupChange>>,
  pub(crate) clear_locks: Option<Spanned<ClearLocks>>,
  pub(crate) latch_to_lock: Option<Spanned<SecondLatch>>,
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ResolvedGroupLock {
  pub(crate) group: Option<Spanned<GroupChange>>,
}

impl GroupsRedirect {
  pub(crate) fn to_redirect(self) -> Result<Redirect, Never> {
    Ok(match self {
      GroupsRedirect::Wrap => Redirect::Wrap,
      GroupsRedirect::Clamp => Redirect::Clamp,
      GroupsRedirect::Redirect(r) => {
        let Ok(raw) = r.raw();
        Redirect::Fixed(raw.within_limits_subtract(1))
      }
    })
  }
}

#[derive(Clone, Default, Debug)]
pub(crate) struct ResolvedRedirectKey {
  pub(crate) keycode: Option<Spanned<(Interned, Keycode)>>,
  pub(crate) mods_to_set: Option<Spanned<ResolvedActionMods>>,
  pub(crate) mods_to_clear: Option<Spanned<ResolvedActionMods>>,
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ResolvedSetControls {
  pub(crate) controls: Option<Spanned<ControlMask>>,
}

#[derive(Copy, Clone, Default, Debug)]
pub(crate) struct ResolvedLockControls {
  pub(crate) controls: Option<Spanned<ControlMask>>,
  pub(crate) affect: Option<Spanned<Affect>>,
}

pub(crate) fn without_trailing<T>(
  entries: &mut Vec<T>,
  contents: impl Fn(&T) -> Emptiness,
) -> Result<(), Never> {
  let trailing = entries
    .iter()
    .rev()
    .map_while(|entry| match contents(entry) {
      Emptiness::Empty => Some(()),
      Emptiness::NonEmpty => None,
    });
  entries.truncate(entries.len().within_limits_subtract(trailing.count()));
  Ok(())
}

pub(crate) fn level_contents<S, A>(symbols: &[S], actions: &[A]) -> Result<Emptiness, Never> {
  Ok(match (symbols, actions) {
    ([], []) => Emptiness::Empty,
    ([_, ..], _) | (_, [_, ..]) => Emptiness::NonEmpty,
  })
}
