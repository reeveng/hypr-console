#[path = "../src/input/diagnostics.rs"]
mod diagnostics;

#[test]
fn diagnostics_follow_publication_and_overflow_never_splits_a_line() {
  let mut port = String::new();
  let Ok(log) = diagnostics::Diagnostics::new();
  let Ok(()) = log.begin();
  let Ok(()) = log.write_line(&mut port, format_args!("first"));
  let Ok(()) = log.begin();
  let Ok(()) = log.write_line(&mut port, format_args!("second"));
  assert!(port.is_empty());
  let Ok(()) = log.flush(&mut port);
  assert_eq!(port, "console-kernel: first\r\nconsole-kernel: second\r\n");
  port.clear();
  let large = "é".repeat(600);
  let Ok(()) = log.begin();
  let Ok(()) = log.write_line(&mut port, format_args!("queued"));
  let Ok(()) = log.write_line(&mut port, format_args!("large {large}"));
  let Ok(()) = log.write_line(&mut port, format_args!("direct"));
  let Ok(()) = log.flush(&mut port);
  assert_eq!(
    port,
    format!(
      "console-kernel: queued\r\nconsole-kernel: large {large}\r\nconsole-kernel: direct\r\n"
    )
  );
}
