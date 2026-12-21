//! Fixed capacities of the native networking engine.

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "these constants size arrays, and the language measures an array in usize"
  )
)]
pub const ASSEMBLER_SEGMENT_CAPACITY: usize = 4;
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "these constants size arrays, and the language measures an array in usize"
  )
)]
pub const INTERFACE_ADDRESS_CAPACITY: usize = 8;
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "these constants size arrays, and the language measures an array in usize"
  )
)]
pub const INTERFACE_ROUTE_CAPACITY: usize = 8;
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "these constants size arrays, and the language measures an array in usize"
  )
)]
pub const NEIGHBOR_CACHE_CAPACITY: usize = 8;
#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  allow(
    explicit051_no_machine_width,
    reason = "these constants size arrays, and the language measures an array in usize"
  )
)]
pub const VERSION_6_HOP_BY_HOP_OPTION_CAPACITY: usize = 4;
