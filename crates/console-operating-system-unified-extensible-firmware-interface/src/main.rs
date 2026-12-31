//! Native firmware entry point and hosted capability walkthrough.
//!
//! Built for `x86_64-unknown-uefi` this is a UEFI program: the firmware starts
//! it, `serial` says its lines on COM1 and `display` draws the same lines on
//! the panel, which is the only place a handheld has, `firmware` lends the pool until the
//! memory map is read and boot services are exited, and `allocator` moves onto
//! the kernel's own heap from then on. `exceptions` loads the kernel's own
//! segments and interrupt gates as soon as there is a heap to keep them in,
//! so a fault from there on is a line and a failure rather than a reset, and
//! `timer` counts a few interrupts to show they arrive. In QEMU an attached
//! USB boot keyboard can feed the diagnostic input loop after the demo.
//! Escape exits the QEMU preview. On a real machine the kernel halts with
//! its output on the panel.
//!
//! Hosted builds run the browser isolation walkthrough. Firmware checks
//! memory sharing with user tasks and presents their frame directly.

#![cfg_attr(target_os = "uefi", no_std, no_main)]

cfg_select! {
  target_os = "uefi" => {
    extern crate alloc;

    mod acpi;
    mod allocator;
    mod amd_vi;
    mod boot;
    #[cfg(feature = "installed-generation")]
    mod background;
    mod display;
    mod exceptions;
    mod firmware;
    mod generation;
    #[cfg(any(feature = "native-ipc-benchmark", feature = "native-interaction-benchmark", feature = "installed-generation"))]
    mod high_precision_timer;
    mod input;
    #[cfg(feature = "native-interaction-benchmark")]
    mod interaction;
    mod ivrs;
    mod pci;
    mod serial;
    mod timer;
    #[cfg(feature = "installed-generation")]
    mod transfer;
    mod userspace;
    #[cfg(feature = "virtio-block-smoke")]
    #[path = "virtio_block/io.rs"]
    mod virtio;
    #[cfg(feature = "virtio-block-smoke")]
    mod virtio_block;
    #[cfg(feature = "native-network")]
    mod virtio_network;
    mod xhci;
  }
  _ => {
    fn main() -> std::process::ExitCode {
      use console_browser_site_isolation::walkthrough::{Exit, HOSTED_MEMORY, run};

      let Ok(run) = run(HOSTED_MEMORY);

      for line in &run.log {
        println!("console-kernel: {line}");
      }

      match run.exit {
        Exit::Success => {
          println!("console-kernel: every step held");

          std::process::ExitCode::SUCCESS
        }
        Exit::Failure(error) => {
          eprintln!("console-kernel: stopped: {error}");

          std::process::ExitCode::FAILURE
        }
      }
    }
  }
}
