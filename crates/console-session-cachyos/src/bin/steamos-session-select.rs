//! Compatibility entry point for Steam's session switcher.

fn main() -> Result<(), console_session_cachyos::Failure> {
  let arguments = std::env::args_os().skip(1).collect();
  console_session_cachyos::LocalSwitch::run(console_session_cachyos::switch(arguments))
}
