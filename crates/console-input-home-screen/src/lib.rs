//! Forward controller input and track home-screen wake state.
pub mod homeward;
pub use homeward::{Hand, PadInput, WakeState, homeward, send_to_home, set_awake, set_hand};
