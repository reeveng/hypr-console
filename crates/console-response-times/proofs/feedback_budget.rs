use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use super::{
  BudgetOutcome, Buffer, EndToEndFeedback, FeedbackTimestamps, Frames, INPUT_FEEDBACK_BUDGET,
  Painting,
};
use console_core_time::Duration;

#[kani::proof]
fn earliest_input_timestamp_is_never_masked_by_later_input() {
  let first_ns: u64 = kani::any();
  let delta_ns: u64 = kani::any();
  let commit_delta_ns: u64 = kani::any();
  kani::assume(first_ns <= 10_000_000_000);
  kani::assume(delta_ns <= 10_000_000);
  kani::assume(commit_delta_ns <= 10_000_000);

  let first = Duration::from_nanos(first_ns);
  let later = Duration::from_nanos(first_ns.within_limits_add(delta_ns));
  let commit = Duration::from_nanos(
    first_ns
      .within_limits_add(delta_ns)
      .within_limits_add(commit_delta_ns),
  );

  let Ok(mut frames) = Frames::shown_at("ui", None);
  let Ok(()) = frames.handled_input_at(Some(first));
  let Ok(()) = frames.handled_input_at(Some(later));
  let Ok(committed) = frames.committed_at(Painting(Some(later)), Buffer::Released, Some(commit));
  let Ok(summary) = frames.feedback_summary();

  assert_eq!(committed.and_then(|frame| frame.input), Some(first));
  assert_eq!(summary.commits, 1);
  assert_eq!(summary.slowest, commit.within_limits_subtract(first));
  assert_eq!(
    summary.over_budget == 1,
    commit.within_limits_subtract(first) > INPUT_FEEDBACK_BUDGET
  );
}

#[kani::proof]
#[kani::unwind(6)]
fn every_input_turn_is_conserved_as_feedback_or_unanswered() {
  let Ok(mut frames) = Frames::shown_at("ui", None);
  let mut now_ns: u64 = 0;
  let mut opened_turns: u64 = 0;
  let mut turn_open = false;

  for _ in 0..4 {
    let step: u64 = kani::any();
    kani::assume(step <= 2_000_000);
    now_ns = now_ns.within_limits_add(step);
    let now = Duration::from_nanos(now_ns);
    let action: u8 = kani::any();
    kani::assume(action < 4);

    match action {
      0 => {
        if !turn_open {
          opened_turns = opened_turns.within_limits_add(1);
          turn_open = true;
        }
        let Ok(()) = frames.handled_input_at(Some(now));
      }
      1 => {
        let Ok(_committed) =
          frames.committed_at(Painting(Some(now)), Buffer::Released, Some(now));
        turn_open = false;
      }
      2 => {
        let Ok(()) = frames.dismissed_at(Some(now));
        turn_open = false;
      }
      _ => {
        let Ok(()) = frames.end_input_turn();
        turn_open = false;
      }
    }
  }

  let Ok(()) = frames.end_input_turn();
  let Ok(summary) = frames.feedback_summary();

  assert_eq!(
    summary.commits.within_limits_add(summary.without_frame),
    opened_turns
  );
  assert!(summary.over_budget <= summary.commits);

  if summary.commits > 0 {
    assert_eq!(
      summary.over_budget == 0,
      summary.slowest <= INPUT_FEEDBACK_BUDGET
    );
  } else {
    assert_eq!(summary.over_budget, 0);
    assert_eq!(summary.slowest, Duration::ZERO);
  }
}

#[kani::proof]
fn first_feedback_in_a_turn_is_measured_once() {
  let start_ns: u64 = kani::any();
  let first_delta_ns: u64 = kani::any();
  let second_delta_ns: u64 = kani::any();
  kani::assume(start_ns <= 10_000_000_000);
  kani::assume(first_delta_ns <= 5_000_000);
  kani::assume(second_delta_ns <= 5_000_000);

  let start = Duration::from_nanos(start_ns);
  let first = Duration::from_nanos(start_ns.within_limits_add(first_delta_ns));
  let second = Duration::from_nanos(
    start_ns
      .within_limits_add(first_delta_ns)
      .within_limits_add(second_delta_ns),
  );
  let dismiss_first: bool = kani::any();

  let Ok(mut frames) = Frames::shown_at("ui", None);
  let Ok(()) = frames.handled_input_at(Some(start));

  if dismiss_first {
    let Ok(()) = frames.dismissed_at(Some(first));
    let Ok(()) = frames.dismissed_at(Some(second));
    let Ok(second_commit) =
      frames.committed_at(Painting(Some(first)), Buffer::Released, Some(second));
    assert_eq!(second_commit.and_then(|frame| frame.input), None);
  } else {
    let Ok(first_commit) =
      frames.committed_at(Painting(Some(start)), Buffer::Released, Some(first));
    let Ok(second_commit) =
      frames.committed_at(Painting(Some(first)), Buffer::Released, Some(second));
    let Ok(()) = frames.dismissed_at(Some(second));
    assert_eq!(first_commit.and_then(|frame| frame.input), Some(start));
    assert_eq!(second_commit.and_then(|frame| frame.input), None);
  }

  let Ok(()) = frames.end_input_turn();
  let Ok(summary) = frames.feedback_summary();

  assert_eq!(summary.commits, 1);
  assert_eq!(summary.without_frame, 0);
  assert_eq!(summary.slowest, Duration::from_nanos(first_delta_ns));
  assert_eq!(
    summary.over_budget == 0,
    Duration::from_nanos(first_delta_ns) <= INPUT_FEEDBACK_BUDGET
  );
}

#[kani::proof]
fn end_to_end_stages_partition_total_under_1ms_budget() {
  let input_ns: u64 = kani::any();
  let delivery_ns: u64 = kani::any();
  let client_ns: u64 = kani::any();
  let compositing_ns: u64 = kani::any();
  kani::assume(input_ns <= 10_000_000_000);
  kani::assume(delivery_ns <= 5_000_000);
  kani::assume(client_ns <= 5_000_000);
  kani::assume(compositing_ns <= 5_000_000);

  let input = Duration::from_nanos(input_ns);
  let dispatched = Duration::from_nanos(input_ns + delivery_ns);
  let committed = Duration::from_nanos(input_ns + delivery_ns + client_ns);
  let output = Duration::from_nanos(input_ns + delivery_ns + client_ns + compositing_ns);

  let Ok(parsed) = EndToEndFeedback::from_timestamps(FeedbackTimestamps {
    input,
    dispatched,
    committed,
    output,
  });
  let stages = parsed.unwrap();
  let Ok(total) = stages.total();
  let Ok(outcome) = stages.outcome();

  assert_eq!(stages.delivery, Duration::from_nanos(delivery_ns));
  assert_eq!(stages.client, Duration::from_nanos(client_ns));
  assert_eq!(stages.compositing, Duration::from_nanos(compositing_ns));
  assert_eq!(total, output.within_limits_subtract(input));

  match outcome {
    BudgetOutcome::WithinBudget => {
      assert!(total <= INPUT_FEEDBACK_BUDGET);
      assert!(stages.delivery <= INPUT_FEEDBACK_BUDGET);
      assert!(stages.client <= INPUT_FEEDBACK_BUDGET);
      assert!(stages.compositing <= INPUT_FEEDBACK_BUDGET);
    }
    BudgetOutcome::OverBudget => {
      assert!(total > INPUT_FEEDBACK_BUDGET);
    }
  }
}
