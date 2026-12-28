//! The session watch and the service exit helper must agree on which work can
//! be retried automatically. File operations also share a bounded worker pool.
//! A killed worker can still be in the middle of a serialized control request.

use super::{Intent, Never, Request, ServiceExit, StartDenied, WorkPolicy};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Recovery {
  Skip,
  Resume,
  CheckNetwork,
  QueueFile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Completion {
  Record(Request),
  RecordAndDispatchFiles(Request),
}

pub(super) fn recovery(policy: WorkPolicy, intent: Intent) -> Result<Recovery, Never> {
  Ok(match intent.permit_start() {
    Err(StartDenied::Suspended | StartDenied::RequiresAttention) => Recovery::Skip,
    Ok(()) => match policy {
      WorkPolicy::Local => Recovery::Resume,
      WorkPolicy::Installation | WorkPolicy::Network => Recovery::CheckNetwork,
      WorkPolicy::File => Recovery::QueueFile,
    },
  })
}

pub(super) fn completion(policy: WorkPolicy, exit: ServiceExit) -> Result<Completion, Never> {
  let request = match exit {
    ServiceExit::Killed => return Ok(Completion::Record(Request::Interrupted)),
    ServiceExit::Succeeded => Request::Succeeded,
    ServiceExit::Failed => {
      let Ok(request) = on_failure(policy);
      request
    }
  };

  Ok(match policy {
    WorkPolicy::File => Completion::RecordAndDispatchFiles(request),
    WorkPolicy::Installation | WorkPolicy::Network | WorkPolicy::Local => {
      Completion::Record(request)
    }
  })
}

fn on_failure(policy: WorkPolicy) -> Result<Request, Never> {
  Ok(match policy {
    WorkPolicy::File | WorkPolicy::Installation => Request::RequiresAttention,
    WorkPolicy::Local | WorkPolicy::Network => Request::Failed,
  })
}

#[cfg(test)]
mod tests {
  use super::super::{BuiltInJob, SingleEffectMachine, Task, Work};
  use super::super::{DownloadJob, FileOperation, Media};
  use super::*;

  #[test]
  fn every_kind_of_work_has_a_restart_and_failure_policy() {
    let cases = [
      (Work::BuiltIn(BuiltInJob::AnalyzeMusic), WorkPolicy::Local),
      (Work::BuiltIn(BuiltInJob::ConvertMusic), WorkPolicy::Local),
      (
        Work::BuiltIn(BuiltInJob::DictationModel),
        WorkPolicy::Network,
      ),
      (
        Work::BuiltIn(BuiltInJob::DictationEngine),
        WorkPolicy::Network,
      ),
      (
        Work::Artwork {
          album: String::new(),
          lookup: String::new(),
        },
        WorkPolicy::Network,
      ),
      (
        Work::Download(DownloadJob::Media {
          media: Media::Audio,
          url: String::new(),
          title: String::new(),
        }),
        WorkPolicy::Network,
      ),
      (
        Work::Download(DownloadJob::Browser {
          id: String::new(),
          address: String::new(),
          filename: String::new(),
        }),
        WorkPolicy::Network,
      ),
      (
        Work::File {
          path: String::new(),
          operation: FileOperation::ConvertFolder,
        },
        WorkPolicy::File,
      ),
      (
        Work::Install {
          package: String::new(),
          title: String::new(),
        },
        WorkPolicy::Installation,
      ),
    ];

    for (work, policy) in cases {
      assert_eq!(WorkPolicy::from(&work), policy);
    }
  }

  #[test]
  fn only_runnable_work_may_consult_network_or_workers() {
    use Recovery::{CheckNetwork, QueueFile, Resume, Skip};
    let policies = [
      WorkPolicy::Local,
      WorkPolicy::Network,
      WorkPolicy::Installation,
      WorkPolicy::File,
    ];
    let runnable = [Resume, CheckNetwork, CheckNetwork, QueueFile];

    for (intent, row) in [
      (Intent::Ready, runnable),
      (Intent::Retry, runnable),
      (Intent::LastAttempt, runnable),
      (Intent::Paused, [Skip; 4]),
      (Intent::Failed, [Skip; 4]),
      (Intent::Removed, [Skip; 4]),
    ] {
      for (policy, expected) in policies.into_iter().zip(row) {
        assert_eq!(recovery(policy, intent), Ok(expected));
      }
    }
  }

  #[test]
  fn only_terminal_file_exits_release_a_worker_and_unsafe_retries_need_review() {
    use Completion::{Record, RecordAndDispatchFiles};
    let policies = [
      WorkPolicy::Local,
      WorkPolicy::Network,
      WorkPolicy::Installation,
      WorkPolicy::File,
    ];
    let success = Record(Request::Succeeded);
    let retry = Record(Request::Failed);

    for (exit, row) in [
      (ServiceExit::Killed, [Record(Request::Interrupted); 4]),
      (
        ServiceExit::Succeeded,
        [
          success,
          success,
          success,
          RecordAndDispatchFiles(Request::Succeeded),
        ],
      ),
      (
        ServiceExit::Failed,
        [
          retry,
          retry,
          Record(Request::RequiresAttention),
          RecordAndDispatchFiles(Request::RequiresAttention),
        ],
      ),
    ] {
      for (policy, expected) in policies.into_iter().zip(row) {
        assert_eq!(completion(policy, exit), Ok(expected));
      }
    }
  }

  #[test]
  fn worker_reports_update_durable_intent_without_starting_another_attempt() {
    use Intent::{Failed, LastAttempt, Paused, Ready, Removed, Retry};
    let states = [Ready, Retry, LastAttempt, Paused, Failed, Removed];
    let retries = [Retry, LastAttempt, Failed, Paused, Failed, Removed];
    let attention = [Failed, Failed, Failed, Paused, Failed, Removed];

    for (policy, failure) in [
      (WorkPolicy::Local, retries),
      (WorkPolicy::Network, retries),
      (WorkPolicy::File, attention),
      (WorkPolicy::Installation, attention),
    ] {
      for (exit, row) in [
        (ServiceExit::Succeeded, [Removed; 6]),
        (ServiceExit::Killed, states),
        (ServiceExit::Failed, failure),
      ] {
        let Ok(action) = completion(policy, exit);
        let request = match action {
          Completion::Record(event) | Completion::RecordAndDispatchFiles(event) => event,
        };

        for (intent, expected) in states.into_iter().zip(row) {
          let Ok(turn) = Task::handle(intent, request);
          assert_eq!((turn.state, turn.effect), (expected, None));
        }
      }
    }
  }
}
