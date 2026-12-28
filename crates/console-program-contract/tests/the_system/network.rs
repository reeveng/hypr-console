use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_core_state_machine::prompt::{self, Answer};
use console_program_contract::services::admission::{self, Action, Activity, Admitted, Inbox};
use console_program_contract::services::connectivity::Peers;
use console_program_contract::services::control::{
  Access, Attachment, Candidate, Consent, Cursor, Directory, Fault, Frame, Lease, RemoteDesktop,
  Scope, SequenceNumber, Target,
};
use console_program_contract::services::feed::{Feed, Follower, Notice, Sequence, Watch};
use console_program_contract::services::identity::{Device, Grant, Operation, Session, Surface};
use console_program_contract::services::registration::{Close, Name, Sight, Stack};
use console_program_contract::services::work::{Progress, WorkQueue};
use console_program_contract::services::{Delivery, Events, Subscription, Terminal, deliver};

pub const FIRST: Target = Target {
  device: Device(11),
  session: Session(12),
  surface: Surface(13),
};
pub const SECOND: Target = Target {
  device: Device(21),
  session: Session(22),
  surface: Surface(23),
};
pub const WORK: Name = Name(1);

pub fn desktop_name() -> Result<Name, Never> {
  Ok(Name(FIRST.surface.0))
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Button {
  Press,
  Release,
}

pub struct Network {
  pub paired: Vec<Device>,
  pub permissions: Vec<(Grant, Scope)>,
  pub focused: Option<Lease>,
  pub held: Option<Device>,
  pub last_input: Option<SequenceNumber>,
  pub result: Option<Session>,
  pub job: Option<Operation>,
  feed: Feed<u8, 4, 4, 2>,
  watches: [Option<Watch>; 4],
  inbox: admission::State<Device, 4>,
  grants: Stack<8>,
  answers: Vec<Answer<u8, &'static str>>,
  asked: u32,
  failed: Option<Operation>,
}

impl Default for Network {
  fn default() -> Self {
    let Ok(feed) = Feed::new();
    let Ok(opened) = Inbox::<Device, 4>::initialize(&(), None);
    let Ok(grants) = Stack::new();

    Self {
      paired: Vec::new(),
      permissions: Vec::new(),
      focused: None,
      held: None,
      last_input: None,
      result: None,
      job: None,
      feed,
      watches: [None; 4],
      inbox: opened.state,
      grants,
      answers: Vec::new(),
      asked: 0,
      failed: None,
    }
  }
}

impl Network {
  #[must_use = "keep the scripted answer for the next prompt"]
  pub fn answer(&mut self, answer: Answer<u8, &'static str>) -> Result<(), Never> {
    self.answers.push(answer);
    Ok(())
  }

  fn authorize(&self, request: Attachment) -> Result<(), Fault> {
    self
      .paired
      .contains(&request.target.device)
      .then_some(())
      .ok_or(Fault::Denied)?;
    let scope = Scope::Desktop(request.target, request.access);
    self
      .permissions
      .iter()
      .find(|permission| **permission == (request.grant, scope))
      .map(|_| ())
      .ok_or(Fault::Denied)
  }

  fn current(&self, lease: Lease) -> Result<(), Fault> {
    (self.focused == Some(lease))
      .then_some(())
      .ok_or(Fault::Stale)?;
    self.authorize(lease.attachment)
  }

  fn follower(subscription: Subscription) -> Result<Follower, Fault> {
    let id = u32::try_from(subscription.0).map_err(|_| Fault::Stale)?;
    let Ok(follower) = Follower::from_slot(id);

    Ok(follower)
  }

  fn watch_of(&self, follower: Follower) -> Result<Watch, Fault> {
    let Ok(slot) = follower.slot();
    let Ok(at) = console_core_number_conversion::index(slot);

    match self.watches.get(at) {
      Some(Some(watch)) => Ok(*watch),
      Some(None) | None => Err(Fault::Stale),
    }
  }

  fn remember(&mut self, follower: Follower, watch: Watch) -> Result<(), Fault> {
    let Ok(slot) = follower.slot();
    let Ok(at) = console_core_number_conversion::index(slot);

    match self.watches.get_mut(at) {
      Some(held) => {
        *held = Some(watch);
        Ok(())
      }
      None => Err(Fault::Stale),
    }
  }

  fn admitted(&self, operation: Operation) -> Result<Admitted<Device>, Fault> {
    let Ok(activity) = self.inbox.activity();

    match activity {
      Activity::Running(record) | Activity::Stopping(record) => {
        let Ok(fit) = same(record.operation, operation);

        match fit {
          Fit::Same => Ok(record),
          Fit::Other => self.waiting(operation),
        }
      }
      Activity::Idle => self.waiting(operation),
    }
  }

  fn waiting(&self, operation: Operation) -> Result<Admitted<Device>, Fault> {
    let Ok(next) = self.inbox.next_admission();

    match next {
      Some(record) => queued(record, operation),
      None => held_job(self.job, operation),
    }
  }

  fn apply_inbox(
    &mut self,
    event: admission::Event<Device>,
  ) -> Result<Option<Action<Device>>, Fault> {
    let Ok(turn) = Inbox::<Device, 4>::handle(self.inbox, event);
    self.inbox = turn.state;

    Ok(turn.effect)
  }

  fn observe_live(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    let record = self.admitted(operation)?;
    let Ok(activity) = self.inbox.activity();

    match (activity, self.result) {
      (Activity::Running(current), Some(session)) => {
        self.complete_or_accept(current, operation, session, record)
      }
      (Activity::Running(current), None) => running_or_accept(current, operation, record),
      (Activity::Idle | Activity::Stopping(_), _) => Ok(Progress::Accepted(record.body)),
    }
  }

  fn complete_or_accept(
    &mut self,
    current: Admitted<Device>,
    operation: Operation,
    session: Session,
    record: Admitted<Device>,
  ) -> Result<Progress<Session, Fault>, Fault> {
    let Ok(fit) = same(current.operation, operation);

    match fit {
      Fit::Same => {
        self.apply_inbox(admission::Event::Finished(operation))?;
        Ok(Progress::Complete(session))
      }
      Fit::Other => Ok(Progress::Accepted(record.body)),
    }
  }
}

fn desktop_permission(device: Device, target: Target, access: Access) -> Result<Grant, Fault> {
  (target.device == device)
    .then_some(())
    .ok_or(Fault::Denied)?;

  Ok(match access {
    Access::Interactive => Grant(target.surface.0),
    Access::View => Grant(31),
  })
}

fn permission(device: Device, scope: Scope) -> Result<Grant, Fault> {
  match scope {
    Scope::Desktop(target, access) => desktop_permission(device, target, access),
    Scope::Work(_) => Ok(Grant(32)),
    Scope::Collection(_) => Ok(Grant(33)),
  }
}

fn name_of(scope: Scope) -> Result<Name, Never> {
  Ok(match scope {
    Scope::Work(_) => WORK,
    Scope::Collection(_) => Name(2),
    Scope::Desktop(target, _) => Name(target.surface.0),
  })
}

impl Peers for Network {
  type Identity = Consent;
  type Scope = Scope;
  type Error = Fault;

  fn confirm_peer(&mut self, identity: Consent) -> Result<Device, Fault> {
    (identity.confirmation == Grant(30))
      .then_some(())
      .ok_or(Fault::Denied)?;
    let device = Device(identity.candidate.0);
    self.paired.push(device);
    Ok(device)
  }

  fn share(&mut self, device: Device, grant: Grant, scope: Scope) -> Result<Grant, Fault> {
    (grant == super::boot::LOGIN.access)
      .then_some(())
      .ok_or(Fault::Denied)?;
    self
      .paired
      .iter()
      .find(|peer| **peer == device)
      .ok_or(Fault::Denied)?;
    let derived = permission(device, scope)?;
    self.permissions.push((derived, scope));
    let Ok(name) = name_of(scope);
    self
      .grants
      .register(name, derived)
      .map_err(|_| Fault::Denied)?;
    Ok(derived)
  }

  fn revoke(&mut self, grant: Grant) -> Result<(), Fault> {
    let named = self.permissions.iter().find_map(|(current, scope)| {
      let Ok(name) = name_of(*scope);
      (*current == grant).then_some(name)
    });
    self.permissions.retain(|(current, _)| *current != grant);

    match named {
      Some(name) => {
        let Ok(_) = self.grants.close(name);
        Ok(())
      }
      None => Ok(()),
    }
  }

  fn effective(&mut self, name: Name) -> Result<Sight, Fault> {
    let Ok(sight) = self.grants.effective(name);

    Ok(sight)
  }

  fn release(&mut self, name: Name) -> Result<Close, Fault> {
    let Ok(closed) = self.grants.close(name);

    Ok(closed)
  }
}

impl Directory for Network {
  fn discover(&mut self, cursor: Cursor) -> Result<Option<(Candidate, Cursor)>, Fault> {
    Ok(match cursor {
      Cursor(0) => Some((Candidate(FIRST.device.0), Cursor(1))),
      Cursor(1) => Some((Candidate(SECOND.device.0), Cursor(2))),
      Cursor(2..=u64::MAX) => None,
    })
  }

  fn reconnect(&mut self, device: Device) -> Result<Grant, Fault> {
    self
      .paired
      .iter()
      .find(|peer| **peer == device)
      .ok_or(Fault::Denied)?;
    Ok(Grant(34))
  }

  fn targets(&mut self, peer: Grant, _: Cursor) -> Result<Option<(Target, Cursor)>, Fault> {
    Ok(
      self
        .permissions
        .iter()
        .find_map(|(grant, scope)| match scope {
          Scope::Desktop(target, _) => (*grant == peer).then_some((*target, Cursor(1))),
          Scope::Work(_) | Scope::Collection(_) => None,
        }),
    )
  }

  fn forget(&mut self, device: Device) -> Result<(), Fault> {
    self.paired.retain(|peer| *peer != device);
    Ok(())
  }
}

impl RemoteDesktop for Network {
  type Frame = Surface;
  type Input = Button;

  fn attach(&mut self, request: Attachment) -> Result<Grant, Fault> {
    self.authorize(request)?;
    self.held.is_none().then_some(()).ok_or(Fault::Busy)?;
    self.focused.is_none().then_some(()).ok_or(Fault::Busy)?;
    let channel = Grant(40);
    self.last_input = None;
    self.focused = Some(Lease {
      attachment: request,
      channel,
    });
    Ok(channel)
  }

  fn release(&mut self, request: Attachment) -> Result<(), Fault> {
    let active = self.focused.ok_or(Fault::Stale)?;
    (active.attachment == request)
      .then_some(())
      .ok_or(Fault::Stale)?;
    self.held = None;
    self.focused = None;
    Ok(())
  }

  fn renew(&mut self, lease: Lease) -> Result<(), Fault> {
    self.current(lease)
  }

  fn frame(&mut self, lease: Lease, _: SequenceNumber) -> Result<Frame<Surface>, Fault> {
    self.current(lease)?;
    Ok(Frame {
      lease,
      sequence: SequenceNumber(1),
      contents: lease.attachment.target.surface,
    })
  }

  fn forward(
    &mut self,
    lease: Lease,
    sequence: SequenceNumber,
    input: Button,
  ) -> Result<(), Fault> {
    self.current(lease)?;
    (lease.attachment.access == Access::Interactive)
      .then_some(())
      .ok_or(Fault::Denied)?;
    self
      .last_input
      .is_none_or(|last| last.0 < sequence.0)
      .then_some(())
      .ok_or(Fault::Stale)?;
    self.last_input = Some(sequence);
    self.held = match input {
      Button::Press => Some(lease.attachment.target.device),
      Button::Release => None,
    };
    Ok(())
  }

  fn route_result(&mut self, _: Grant, session: Session) -> Result<(), Fault> {
    self.result = Some(session);
    Ok(())
  }
}

impl WorkQueue for Network {
  type Work = Device;
  type Output = Session;
  type Fault = Fault;
  type Error = Fault;

  fn submit(
    &mut self,
    operation: Operation,
    grant: Grant,
    work: Device,
  ) -> Result<Progress<Session, Fault>, Fault> {
    (grant == Grant(32)).then_some(()).ok_or(Fault::Denied)?;
    let record = Admitted {
      operation,
      body: work,
    };
    self.apply_inbox(admission::Event::Admit(record))?;
    let Ok(notice) = self.inbox.notice();

    match notice {
      admission::Notice::Accepted(_) | admission::Notice::Repeated(_) => {
        self.job = Some(operation);
        self.failed = None;
        Ok(Progress::Accepted(work))
      }
      admission::Notice::Mismatched(_)
      | admission::Notice::Full(_)
      | admission::Notice::Quiet
      | admission::Notice::Awake
      | admission::Notice::Coalesced
      | admission::Notice::Interrupted(_)
      | admission::Notice::Started(_)
      | admission::Notice::Joined(_)
      | admission::Notice::Finished(_) => Err(Fault::Denied),
    }
  }

  fn wake(&mut self) -> Result<(), Fault> {
    self.apply_inbox(admission::Event::Wake)?;
    Ok(())
  }

  fn resume(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    let record = self.admitted(operation)?;
    let effect = self.apply_inbox(admission::Event::Resume)?;

    let Ok(activity) = self.inbox.activity();

    resumed(effect, activity, operation, record)
  }

  fn interrupt(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    let record = self.admitted(operation)?;
    let effect = self.apply_inbox(admission::Event::Interrupt)?;

    match effect {
      Some(Action::Stop(stopped)) => {
        self.apply_inbox(admission::Event::Stopped(stopped.operation))?;
        Ok(Progress::Accepted(record.body))
      }
      Some(Action::Run(_)) | None => Ok(Progress::Accepted(record.body)),
    }
  }

  fn restore(&mut self) -> Result<(), Fault> {
    let Ok(activity) = self.inbox.activity();
    let Ok(opened) = Inbox::<Device, 4>::initialize(&(), Some(self.inbox));
    self.inbox = opened.state;

    match activity {
      Activity::Running(record) | Activity::Stopping(record) => {
        self.failed = Some(record.operation);
        Ok(())
      }
      Activity::Idle => Ok(()),
    }
  }

  fn observe(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    let Ok(fit) = same_job(self.failed, operation);

    match fit {
      Fit::Same => Ok(Progress::Failed(Fault::Lost)),
      Fit::Other => self.observe_live(operation),
    }
  }

  fn cancel(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    self.interrupt(operation)?;
    self.job = None;
    Ok(Progress::Withdrawn)
  }
}

impl Events for Network {
  type Error = Fault;
  type Group = ();
  type Change = u8;

  fn subscribe(&mut self, (): (), watch: Watch) -> Result<Subscription, Fault> {
    let follower = self.feed.subscribe(watch).map_err(|_| Fault::Denied)?;
    self.remember(follower, watch)?;
    let Ok(slot) = follower.slot();

    Ok(Subscription(u64::from(slot)))
  }

  fn receive(&mut self, subscription: Subscription) -> Result<Delivery<u8>, Fault> {
    let follower = Self::follower(subscription)?;
    let watch = self.watch_of(follower)?;
    let Ok(read) = match watch {
      Watch::Durable { .. } => self.feed.replay(follower),
      Watch::Live { .. } => self.feed.pull(follower),
    };
    let Ok(delivered) = deliver(read);

    delivered.ok_or(Fault::Stale)
  }

  fn rescan(&mut self, subscription: Subscription) -> Result<Sequence, Fault> {
    let follower = Self::follower(subscription)?;

    self.feed.rescan(follower).map_err(|_| Fault::Stale)
  }

  fn unsubscribe(&mut self, subscription: Subscription) -> Result<(), Fault> {
    let follower = Self::follower(subscription)?;
    self.feed.close(follower).map_err(|_| Fault::Stale)?;
    let Ok(slot) = follower.slot();
    let Ok(at) = console_core_number_conversion::index(slot);

    match self.watches.get_mut(at) {
      Some(held) => {
        *held = None;
        Ok(())
      }
      None => Err(Fault::Stale),
    }
  }

  fn publish(&mut self, notice: Notice<u8>) -> Result<(), Fault> {
    let Ok(_) = self.feed.publish(notice);

    Ok(())
  }
}

impl Terminal<&'static str, u8, &'static str> for Network {
  type Error = Fault;

  fn prompt(&mut self, _: &&'static str) -> Result<Answer<u8, &'static str>, Fault> {
    let Ok(at) = console_core_number_conversion::index(self.asked);

    match self.answers.get(at).copied() {
      Some(answer) => {
        self.asked = self.asked.within_limits_add(1);
        Ok(answer)
      }
      None => Ok(prompt::Answer::Ended),
    }
  }
}

#[derive(Clone, Copy)]
enum Fit {
  Same,
  Other,
}

impl From<bool> for Fit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Other,
    }
  }
}

fn same(left: Operation, right: Operation) -> Result<Fit, Never> {
  Ok(Fit::from(left == right))
}

fn same_job(held: Option<Operation>, operation: Operation) -> Result<Fit, Never> {
  match held {
    Some(current) => same(current, operation),
    None => Ok(Fit::Other),
  }
}

fn queued(record: Admitted<Device>, operation: Operation) -> Result<Admitted<Device>, Fault> {
  let Ok(fit) = same(record.operation, operation);

  match fit {
    Fit::Same => Ok(record),
    Fit::Other => Err(Fault::Stale),
  }
}

fn held_job(job: Option<Operation>, operation: Operation) -> Result<Admitted<Device>, Fault> {
  let Ok(fit) = same_job(job, operation);

  match fit {
    Fit::Same => Ok(Admitted {
      operation,
      body: FIRST.device,
    }),
    Fit::Other => Err(Fault::Stale),
  }
}

fn resumed(
  effect: Option<Action<Device>>,
  activity: Activity<Device>,
  operation: Operation,
  record: Admitted<Device>,
) -> Result<Progress<Session, Fault>, Fault> {
  match effect {
    Some(Action::Run(started)) => Ok(Progress::Running(started.body)),
    Some(Action::Stop(_)) | None => joined(activity, operation, record),
  }
}

fn joined(
  activity: Activity<Device>,
  operation: Operation,
  record: Admitted<Device>,
) -> Result<Progress<Session, Fault>, Fault> {
  match activity {
    Activity::Running(current) => running_or_accept(current, operation, record),
    Activity::Idle | Activity::Stopping(_) => Ok(Progress::Accepted(record.body)),
  }
}

fn running_or_accept(
  current: Admitted<Device>,
  operation: Operation,
  record: Admitted<Device>,
) -> Result<Progress<Session, Fault>, Fault> {
  let Ok(fit) = same(current.operation, operation);

  match fit {
    Fit::Same => Ok(Progress::Running(current.body)),
    Fit::Other => Ok(Progress::Accepted(record.body)),
  }
}
