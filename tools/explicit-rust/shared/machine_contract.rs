//! Rust reports the defining crate even when callers use the state machine facade.

pub fn is_owner(name: &str) -> bool {
  matches!(name, "console_core_state_machine" | "console_core_state_machine_contract")
}
