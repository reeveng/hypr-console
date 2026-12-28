//! Entry shim for one freestanding ConsoleOS test.
#![no_std]

mod program {
  include!(env!("CONSOLE_TEST_SOURCE"));
}

// The scheduler provides an aligned stack. Use the x86-64 System V calling
// convention for the Rust function and the native EXIT call for its result.
core::arch::global_asm!(
  ".section .text.entry,\"ax\"",
  ".global _start",
  "_start:",
  "call console_test",
  "mov rdi, rax",
  "xor eax, eax",
  "int 0x80",
  "ud2",
);

#[unsafe(no_mangle)]
pub extern "C" fn console_test() -> u64 {
  program::test()
}
