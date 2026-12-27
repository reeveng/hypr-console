use crate::{EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
  Pause,
  Resume,
  Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Idle,
  Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Intent {
  Ready,
  Retry,
  LastAttempt,
  Paused,
  Failed,
  Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
  Recover(Activity),
  Manage(Control),
  Succeeded,
  Interrupted,
  RequiresAttention,
  Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Operation {
  Start,
  Stop,
}

impl EffectDependencies for Operation {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::FileSystem, Service::Process])
  }
}

pub struct Task;

type Turn = SingleTransition<Intent, Operation>;

#[doc = "Reject unknown services."]
impl SingleEffectMachine for Task {
  type Input = ();
  type State = Intent;
  type Request = Request;
  type Effect = Operation;

  fn initialize((): &(), previous: Option<Intent>) -> Result<Turn, Never> {
    Ok(Turn {
      state: match previous {
        Some(intent) => intent,
        None => Intent::Ready,
      },
      effect: None,
    })
  }

  fn handle(state: Intent, request: Request) -> Result<Turn, Never> {
    match request {
      Request::Succeeded | Request::Interrupted => finish(state, request),
      Request::Manage(control) => manage(state, control),
      Request::Recover(activity) => recover(state, activity),
      Request::RequiresAttention | Request::Failed => fault(state, request),
    }
  }
}

fn finish(state: Intent, request: Request) -> Result<Turn, Never> {
  match request {
    Request::Succeeded => Ok(Turn {
      state: Intent::Removed,
      effect: None,
    }),
    Request::Interrupted
    | Request::Manage(_)
    | Request::Recover(_)
    | Request::RequiresAttention
    | Request::Failed => stay(state),
  }
}

fn fault(state: Intent, request: Request) -> Result<Turn, Never> {
  match request {
    Request::RequiresAttention => attention(state),
    Request::Failed => failed(state),
    Request::Succeeded
    | Request::Interrupted
    | Request::Manage(_)
    | Request::Recover(_) => stay(state),
  }
}

fn stay(state: Intent) -> Result<Turn, Never> {
  Ok(Turn {
    state,
    effect: None,
  })
}

fn manage(state: Intent, control: Control) -> Result<Turn, Never> {
  match control {
    Control::Cancel => cancel(state),
    Control::Pause => pause(state),
    Control::Resume => resume(state),
  }
}

fn cancel(state: Intent) -> Result<Turn, Never> {
  match state {
    Intent::Removed => stay(Intent::Removed),
    Intent::Ready | Intent::Retry | Intent::LastAttempt | Intent::Paused | Intent::Failed => {
      Ok(Turn {
        state: Intent::Removed,
        effect: Some(Operation::Stop),
      })
    }
  }
}

fn pause(state: Intent) -> Result<Turn, Never> {
  match state {
    Intent::Removed => stay(Intent::Removed),
    Intent::Ready | Intent::Retry | Intent::LastAttempt => Ok(Turn {
      state: Intent::Paused,
      effect: Some(Operation::Stop),
    }),
    Intent::Paused | Intent::Failed => stay(state),
  }
}

fn resume(state: Intent) -> Result<Turn, Never> {
  match state {
    Intent::Removed => stay(Intent::Removed),
    Intent::Paused | Intent::Failed | Intent::Retry | Intent::LastAttempt => Ok(Turn {
      state: Intent::Ready,
      effect: Some(Operation::Start),
    }),
    Intent::Ready => stay(state),
  }
}

fn recover(state: Intent, activity: Activity) -> Result<Turn, Never> {
  match (state, activity) {
    (Intent::Removed, Activity::Idle | Activity::Running) => stay(Intent::Removed),
    (Intent::Ready | Intent::Retry | Intent::LastAttempt, Activity::Idle) => Ok(Turn {
      state,
      effect: Some(Operation::Start),
    }),
    (Intent::Ready | Intent::Retry | Intent::LastAttempt, Activity::Running) => stay(state),
    (Intent::Paused | Intent::Failed, Activity::Idle | Activity::Running) => stay(state),
  }
}

fn attention(state: Intent) -> Result<Turn, Never> {
  match state {
    Intent::Removed => stay(Intent::Removed),
    Intent::Ready | Intent::Retry | Intent::LastAttempt => stay(Intent::Failed),
    Intent::Paused | Intent::Failed => stay(state),
  }
}

fn failed(state: Intent) -> Result<Turn, Never> {
  match state {
    Intent::Removed => stay(Intent::Removed),
    Intent::Ready => stay(Intent::Retry),
    Intent::Retry => stay(Intent::LastAttempt),
    Intent::LastAttempt => stay(Intent::Failed),
    Intent::Paused | Intent::Failed => stay(state),
  }
}
