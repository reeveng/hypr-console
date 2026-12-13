// compile-flags: --crate-type=lib

pub fn input_and_diagnostics() {
    let _ = std::env::args_os();
    eprintln!("a diagnostic");
    dbg!("debugging");
}
