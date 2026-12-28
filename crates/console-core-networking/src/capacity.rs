//! Fixed capacities of the native networking engine.

use console_core_application_programming_interface_compatibility::NativeSize;

pub const ASSEMBLER_SEGMENT_CAPACITY: NativeSize = 4;
pub const INTERFACE_ADDRESS_CAPACITY: NativeSize = 8;
pub const INTERFACE_ROUTE_CAPACITY: NativeSize = 8;
pub const NEIGHBOR_CACHE_CAPACITY: NativeSize = 8;
pub const VERSION_6_HOP_BY_HOP_OPTION_CAPACITY: NativeSize = 4;
