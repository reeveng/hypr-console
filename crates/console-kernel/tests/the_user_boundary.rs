use console_kernel::frame_mappings::FrameAccess::{Read, Write};
use console_kernel::interrupts::scheduled::{InvalidReturn, UserReturn, check_return};
use console_kernel::user_buffers::{BufferError, UserRange, UserWindow};

#[test]
fn permissions_follow_the_bytes_touched_on_either_side_of_a_page() -> Result<(), BufferError> {
  const DENIED: Result<(), BufferError> = Err(BufferError::Permission);

  for (entries, access, expected) in [
    ([7, 0], Read, [Ok(()), DENIED, DENIED]),
    ([0, 7], Read, [DENIED, DENIED, Ok(())]),
    ([5, 7], Read, [const { Ok(()) }; 3]),
    ([5, 7], Write, [DENIED, DENIED, Ok(())]),
    ([7, 5], Write, [Ok(()), DENIED, DENIED]),
    ([7, 7], Write, [const { Ok(()) }; 3]),
    ([3, 3], Read, [DENIED; 3]),
  ] {
    let window = UserWindow::new(0x1000, &entries)?;

    for ((start, length), result) in [(0x1fff, 1), (0x1fff, 2), (0x2000, 1)]
      .into_iter()
      .zip(expected)
    {
      assert_eq!(
        window
          .authorize(UserRange { start, length }, access)
          .map(|_| ()),
        result
      );
    }
  }

  Ok(())
}

#[test]
fn range_errors_precede_permissions_even_at_the_last_legal_window() -> Result<(), BufferError> {
  let base = 0x7fff_ffff_e000;
  let window = UserWindow::new(base, &[0, 0])?;

  for (start, length) in [
    (base, 0),
    (0x7fff_ffff_dfff, 1),
    (base, 8193),
    (base, u64::MAX),
  ] {
    assert_eq!(
      window
        .authorize(UserRange { start, length }, Read)
        .map(|_| ()),
      Err(BufferError::Range)
    );
  }

  for invalid in [0, 1, 0x7fff_ffff_f000, u64::MAX] {
    assert_eq!(
      UserWindow::new(invalid, &[7, 7]).map(|_| ()),
      Err(BufferError::Range)
    );
  }

  Ok(())
}

#[test]
fn a_user_return_reports_instruction_then_stack_then_flags() {
  let limit = 0x8000_0000_0000_u64;

  for (instruction, stack, flags, result) in [
    (limit, limit, 0, Err(InvalidReturn::InstructionAddress)),
    (0, limit, 0, Err(InvalidReturn::StackAddress)),
    (0, 0, 2, Err(InvalidReturn::Flags)),
    (0, 0, 0x200, Err(InvalidReturn::Flags)),
    (0, 0, 0x3202, Err(InvalidReturn::Flags)),
    (0x7fff_ffff_ffff, 0x7fff_ffff_ffff, 0x202, Ok(())),
  ] {
    assert_eq!(
      check_return(UserReturn {
        instruction,
        stack,
        flags
      }),
      result
    );
  }
}
