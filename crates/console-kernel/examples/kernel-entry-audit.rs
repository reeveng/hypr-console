//! Check the stack and call boundaries in the linked x86-64 UEFI image.

use console_core_computer_concepts::Equality;
use std::io;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program};
use console_core_number_conversion::fixed_index;
use console_program_lifetime::{Effect, capture_output};

fn require(code: &[String], name: &str, expected: &[&str]) -> io::Result<()> {
  let _first = expected
    .first()
    .ok_or_else(|| io::Error::other("an instruction sequence must contain an instruction"))?;
  let matching = code
    .iter()
    .enumerate()
    .flat_map(|(offset, _)| code.get(offset..))
    .flat_map(|tail| tail.get(..expected.len()))
    .flat_map(|tail| {
      tail
        .iter()
        .zip(expected)
        .try_for_each(|(instruction, pattern)| match pattern.split_once('*') {
          Some((prefix, suffix)) => {
            instruction.strip_prefix(prefix)?;
            instruction.strip_suffix(suffix)?;
            Some(())
          }
          None => match Equality::from(instruction == pattern) {
            Equality::Equal => Some(()),
            Equality::Unequal => None,
          },
        })
    });
  let Ok(matches) = fixed_index(matching.count());

  check_instruction_count(name, matches)
}

fn check_instruction_count(name: &str, matches: u64) -> Result<(), io::Error> {
  match matches {
    1 => {
      println!("Checked {name}");
      Ok(())
    }
    _ => Err(io::Error::other(format!(
      "{name}: expected one instruction sequence, found {matches}"
    ))),
  }
}

fn disassemble_image() -> io::Result<Vec<String>> {
  let image = std::env::args_os()
    .nth(1)
    .ok_or_else(|| io::Error::other("expected the path to the linked UEFI image"))?;
  let mut command = LocalPrograms::run(Program::LlvmObjdump.provide())?;
  command.args(["-d", "--no-show-raw-insn"]).arg(image);
  let output = capture_output().run(&mut command)?;

  decode_disassembly(output)
}

fn decode_disassembly(output: std::process::Output) -> Result<Vec<String>, io::Error> {
  match output.status.code() {
    Some(0) => {}
    Some(_) | None => {
      let stderr = String::from_utf8(output.stderr).map_err(io::Error::other)?;
      return Err(io::Error::other(stderr));
    }
  }

  instructions_from_output(output)
}

fn instructions_from_output(output: std::process::Output) -> Result<Vec<String>, io::Error> {
  let disassembly = String::from_utf8(output.stdout).map_err(io::Error::other)?;
  let instructions: Vec<_> = disassembly
    .lines()
    .flat_map(|line| {
      let (address, remainder) = line.split_once(':')?;

      match u64::from_str_radix(address.trim(), 16) {
        Ok(_address) => {}
        Err(_not_an_instruction) => return None,
      }

      let instruction = remainder.split('#').next()?;
      Some(instruction.split_whitespace().collect::<Vec<_>>().join(" "))
    })
    .collect();
  Ok(instructions)
}

fn main() -> io::Result<()> {
  let instructions = disassemble_image()?;
  require(
    &instructions,
    "interrupt stack alignment and Rust dispatch",
    &[
      "leaq 0x78(%rsp), %rdi",
      "movq %rsp, %rbp",
      "subq $0x200, %rsp",
      "andq $-0x10, %rsp",
      "fxsave64 (%rsp)",
      "cld",
      "callq *",
      "fxrstor64 (%rsp)",
      "movq %rbp, %rsp",
    ],
  )?;
  require(
    &instructions,
    "ring-3 entry stack layout and clean state",
    &[
      "pushq %rbp",
      "pushq %rbx",
      "pushq %r12",
      "pushq %r13",
      "pushq %r14",
      "pushq %r15",
      "pushfq",
      "cli",
      "movq %cr4, %rax",
      "pushq %rax",
      "andq $-0x50081, %rax",
      "movq %rax, %cr4",
      "subq $0x208, %rsp",
      "fxsave64 (%rsp)",
      "fxrstor64 *(%rip)",
      "movq %rsp, (%rcx)",
    ],
  )?;
  require(
    &instructions,
    "ring-3 return restores the kernel stack and state",
    &[
      "cld",
      "movq 0x40(%rsp), %rcx",
      "movq %rcx, %cr3",
      "movq 0x38(%rsp), %rsp",
      "fxrstor64 (%rsp)",
      "addq $0x208, %rsp",
      "popq %rcx",
      "movq %rcx, %cr4",
    ],
  )?;

  audit_scheduled_entries(instructions)
}

fn audit_scheduled_entries(instructions: Vec<String>) -> Result<(), io::Error> {
  match std::env::args_os().nth(2) {
    Some(mode) => match Equality::from(mode == "--scheduled") {
      Equality::Equal => scheduled_entries(&instructions),
      Equality::Unequal => Err(io::Error::other(format!("unknown audit mode {mode:?}"))),
    },
    None => Ok(()),
  }
}

fn scheduled_entries(instructions: &[String]) -> io::Result<()> {
  require(
    instructions,
    "scheduled return restores the kernel without changing the scoped processor controls",
    &[
      "cld",
      "movq 0x40(%rsp), %rcx",
      "movq %rcx, %cr3",
      "movq 0x38(%rsp), %rsp",
      "fxrstor64 (%rsp)",
      "addq $0x210, %rsp",
      "jmp *",
    ],
  )?;
  require(
    instructions,
    "scheduled trap checks the origin and uses the installed continuation",
    &[
      "testb $0x3, 0x18(%rsp)",
      "je *",
      "cmpq $0x8, (%rsp)",
      "je *",
      "cmpq $0x2, (%rsp)",
      "je *",
      "cmpq $0x12, (%rsp)",
      "je *",
      "cmpq $0x0, 0x48(%rsp)",
      "jne *",
    ],
  )?;
  require(
    instructions,
    "scheduled trap saves the general registers, interrupt frame and floating-point state",
    &[
      "cld",
      "movq %rsp, %rsi",
      "movq 0xc0(%rsp), %rdi",
      "movl $0xf, %ecx",
      "rep movsq (%rsi), %es:(%rdi)",
      "addq $0x78, %rsp",
      "movq 0x10(%rsp), %rax",
      "movq %rax, (%rdi)",
      "movq 0x20(%rsp), %rax",
      "movq %rax, 0x8(%rdi)",
      "movq 0x28(%rsp), %rax",
      "movq %rax, 0x10(%rdi)",
      "fxsave64 0x18(%rdi)",
    ],
  )?;
  require(
    instructions,
    "scheduled entry restores the selected address space and return frame",
    &[
      "movq %rdx, 0x10(%rsi)",
      "movq %rdi, %cr3",
      "fxrstor64 0x90(%rdx)",
      "pushq $0x33",
      "pushq 0x88(%rdx)",
      "pushq 0x80(%rdx)",
      "pushq $0x2b",
      "pushq 0x78(%rdx)",
    ],
  )
}
