use console_core_arithmetic::WithinLimitsAdd;
use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_never::Never;
use console_core_state_machine::SingleEffectMachine;
use console_core_state_machine::prompt::{self, Answer};
use console_program_contract::services::admission::{self, Action, Activity, Admitted, Inbox};
use console_program_contract::services::connectivity::{
  GrantDelegation, GrantInspection, GrantRevocation, PeerConfirmation, RegistrationRelease,
};
use console_program_contract::services::control::{
  Access, Attachment, Candidate, Consent, Cursor, Fault, Frame, Lease, PeerDiscovery,
  PeerReconnection, PeerRemoval, RemoteInput, RemoteViewing, ResultRouting, Scope,
  SequenceNumber, SessionAttachment, Target, TargetDiscovery,
};
use console_program_contract::services::feed::{Feed, Follower, Notice, Sequence, Watch};
use console_program_contract::services::identity::{Device, Grant, Operation, Session, Surface};
use console_program_contract::services::registration::{Close, Name, Sight, Stack};
use console_program_contract::services::work::{
  Progress, WorkCancellation, WorkExecution, WorkNotification, WorkObservation, WorkRecovery,
  WorkSubmission,
};
use console_program_contract::services::{
  Delivery, EventPublication, EventSubscription, Subscription, Terminal, deliver,
};
use core::cmp::Ordering;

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

#[derive(Clone, Copy)]
enum Settlement {
  Complete(Session),
  Lost(Device),
  Withdrawn,
}

pub struct Network {
  pub paired: Vec<Device>,
  pub permissions: Vec<(Grant, Scope)>,
  pub focused: Option<Lease>,
  pub held: Option<Device>,
  pub last_input: Option<SequenceNumber>,
  receipt: Option<(Operation, Settlement)>,
  feed: Feed<u8, 4, 4, 2>,
  watches: [Option<Watch>; 4],
  inbox: admission::State<Device, 4>,
  grants: Stack<8>,
  answers: Vec<Answer<u8, &'static str>>,
  asked: u32,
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
      receipt: None,
      feed,
      watches: [None; 4],
      inbox: opened.state,
      grants,
      answers: Vec::new(),
      asked: 0,
    }
  }
}

impl Network {
  #[must_use = "keep the scripted answer for the next prompt"]
  pub fn answer(&mut self, answer: Answer<u8, &'static str>) -> Result<(), Never> {
    self.answers.push(answer);
    Ok(())
  }

  fn require_peer(&self, device: Device) -> Result<(), Fault> {
    self
      .paired
      .contains(&device)
      .then_some(())
      .ok_or(Fault::Denied)
  }

  fn authorize(&self, request: Attachment) -> Result<(), Fault> {
    self.require_peer(request.target.device)?;
    let scope = Scope::Desktop(request.target, request.access);
    self
      .permissions
      .contains(&(request.grant, scope))
      .then_some(())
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
        let Ok(fit) = Identity::SCHEMA.equivalent(&record.operation, &operation);

        match fit {
          Equivalence::Equal => Ok(record),
          Equivalence::Different => self.waiting(operation),
        }
      }
      Activity::Idle => self.waiting(operation),
    }
  }

  fn waiting(&self, operation: Operation) -> Result<Admitted<Device>, Fault> {
    let Ok(next) = self.inbox.next_admission();

    match next {
      Some(record) => queued(record, operation),
      None => Err(Fault::Stale),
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

  fn working(&self, operation: Operation) -> Result<Admitted<Device>, Fault> {
    let Ok(activity) = self.inbox.activity();

    match activity {
      Activity::Running(record) => queued(record, operation),
      Activity::Idle | Activity::Stopping(_) => Err(Fault::Stale),
    }
  }

  fn active_session(&self, session: Session) -> Result<(), Fault> {
    let lease = self.focused.ok_or(Fault::Stale)?;
    self.current(lease)?;
    (lease.attachment.target.session == session)
      .then_some(())
      .ok_or(Fault::Denied)
  }

  fn work_grant(&self, grant: Grant) -> Result<(), Fault> {
    let Ok(current) = self.grants.effective(WORK);
    (current == Sight::Grant(grant))
      .then_some(())
      .ok_or(Fault::Denied)
  }

  fn settlement(&self, operation: Operation) -> Result<Option<Settlement>, Never> {
    Ok(
      self
        .receipt
        .and_then(|(owner, settled)| (owner == operation).then_some(settled)),
    )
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

impl PeerConfirmation for Network {
  type Identity = Consent;
  type Error = Fault;

  fn confirm_peer(&mut self, identity: Consent) -> Result<Device, Fault> {
    (identity.confirmation == Grant(30))
      .then_some(())
      .ok_or(Fault::Denied)?;
    let device = Device(identity.candidate.0);
    self.paired.push(device);
    Ok(device)
  }
}

impl GrantDelegation for Network {
  type Scope = Scope;
  type Error = Fault;

  fn share(&mut self, device: Device, grant: Grant, scope: Scope) -> Result<Grant, Fault> {
    (grant == super::boot::LOGIN.access)
      .then_some(())
      .ok_or(Fault::Denied)?;
    self.require_peer(device)?;
    let derived = permission(device, scope)?;
    let Ok(name) = name_of(scope);
    self
      .grants
      .register(name, derived)
      .map_err(|_| Fault::Denied)?;
    self.permissions.push((derived, scope));
    Ok(derived)
  }
}

impl GrantRevocation for Network {
  type Error = Fault;

  fn revoke(&mut self, grant: Grant) -> Result<(), Fault> {
    let Ok(withdrawn) = withdraw(&mut self.permissions, grant, |(current, _)| *current);

    match withdrawn {
      Some((_, scope)) => {
        let Ok(name) = name_of(scope);
        let Ok(_) = self.grants.close(name);
        Ok(())
      }
      None => Ok(()),
    }
  }
}

impl GrantInspection for Network {
  type Error = Fault;

  fn effective(&mut self, name: Name) -> Result<Sight, Fault> {
    let Ok(sight) = self.grants.effective(name);

    Ok(sight)
  }
}

impl RegistrationRelease for Network {
  type Error = Fault;

  fn release(&mut self, name: Name) -> Result<Close, Fault> {
    let Ok(closed) = self.grants.close(name);

    Ok(closed)
  }
}

impl PeerDiscovery for Network {
  fn discover(&mut self, cursor: Cursor) -> Result<Option<(Candidate, Cursor)>, Fault> {
    Ok(match cursor {
      Cursor(0) => Some((Candidate(FIRST.device.0), Cursor(1))),
      Cursor(1) => Some((Candidate(SECOND.device.0), Cursor(2))),
      Cursor(2..=u64::MAX) => None,
    })
  }
}

impl PeerReconnection for Network {
  fn reconnect(&mut self, device: Device) -> Result<Grant, Fault> {
    self.require_peer(device)?;
    Ok(Grant(34))
  }
}

impl TargetDiscovery for Network {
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
}

impl PeerRemoval for Network {
  fn forget(&mut self, device: Device) -> Result<(), Fault> {
    let Ok(_forgotten) = withdraw(&mut self.paired, device, |peer| *peer);
    Ok(())
  }
}

impl SessionAttachment for Network {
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
}

impl RemoteViewing for Network {
  type Frame = Surface;

  fn frame(&mut self, lease: Lease, _: SequenceNumber) -> Result<Frame<Surface>, Fault> {
    self.current(lease)?;
    Ok(Frame {
      lease,
      sequence: SequenceNumber(1),
      contents: lease.attachment.target.surface,
    })
  }
}

impl RemoteInput for Network {
  type Input = Button;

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
    let last = self.last_input.map(|previous| previous.0);
    let Ok(order) = Identity::SCHEMA.compare(&last, &Some(sequence.0));

    match order {
      Ordering::Less => {}
      Ordering::Equal | Ordering::Greater => return Err(Fault::Stale),
    }

    self.last_input = Some(sequence);
    self.held = match input {
      Button::Press => Some(lease.attachment.target.device),
      Button::Release => None,
    };
    Ok(())
  }
}

impl ResultRouting for Network {
  fn route_result(
    &mut self,
    operation: Operation,
    peer: Grant,
    session: Session,
  ) -> Result<(), Fault> {
    let record = self.working(operation)?;
    self.work_grant(peer)?;
    self.active_session(session)?;
    self.apply_inbox(admission::Event::Finished(operation))?;
    self.receipt = Some((record.operation, Settlement::Complete(session)));
    Ok(())
  }
}

impl WorkSubmission for Network {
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
    self.work_grant(grant)?;
    let Ok(settled) = self.settlement(operation);
    settled.is_none().then_some(()).ok_or(Fault::Stale)?;
    let record = Admitted {
      operation,
      body: work,
    };
    self.apply_inbox(admission::Event::Admit(record))?;
    let Ok(notice) = self.inbox.notice();

    match notice {
      admission::Notice::Accepted(_) | admission::Notice::Repeated(_) => {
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
}

impl WorkNotification for Network {
  type Error = Fault;

  fn wake(&mut self) -> Result<(), Fault> {
    self.apply_inbox(admission::Event::Wake)?;
    Ok(())
  }
}

impl WorkExecution for Network {
  type Output = Session;
  type Fault = Fault;
  type Error = Fault;

  fn resume(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    let Ok(settled) = self.settlement(operation);

    match settled {
      Some(Settlement::Lost(device)) => return Ok(Progress::Accepted(device)),
      Some(Settlement::Complete(_) | Settlement::Withdrawn) => return Err(Fault::Stale),
      None => {}
    }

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
}

impl WorkRecovery for Network {
  type Error = Fault;

  fn restore(&mut self) -> Result<(), Fault> {
    let Ok(activity) = self.inbox.activity();
    let Ok(opened) = Inbox::<Device, 4>::initialize(&(), Some(self.inbox));
    self.inbox = opened.state;

    match activity {
      Activity::Running(record) | Activity::Stopping(record) => {
        self.receipt = Some((record.operation, Settlement::Lost(record.body)));
        Ok(())
      }
      Activity::Idle => Ok(()),
    }
  }
}

impl WorkObservation for Network {
  type Output = Session;
  type Fault = Fault;
  type Error = Fault;

  fn observe(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    let Ok(settled) = self.settlement(operation);

    match settled {
      Some(Settlement::Complete(session)) => Ok(Progress::Complete(session)),
      Some(Settlement::Lost(_)) => Ok(Progress::Failed(Fault::Lost)),
      Some(Settlement::Withdrawn) => Ok(Progress::Withdrawn),
      None => {
        let record = self.admitted(operation)?;
        let Ok(activity) = self.inbox.activity();
        joined(activity, operation, record)
      }
    }
  }
}

impl WorkCancellation for Network {
  type Output = Session;
  type Fault = Fault;
  type Error = Fault;

  fn cancel(&mut self, operation: Operation) -> Result<Progress<Session, Fault>, Fault> {
    let record = self.working(operation)?;
    self.apply_inbox(admission::Event::Finished(operation))?;
    self.receipt = Some((record.operation, Settlement::Withdrawn));
    Ok(Progress::Withdrawn)
  }
}

impl EventSubscription for Network {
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
}

impl EventPublication for Network {
  type Error = Fault;
  type Change = u8;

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

fn withdraw<Entry, Key: Copy + Eq>(
  entries: &mut Vec<Entry>,
  revoked: Key,
  key: impl Fn(&Entry) -> Key,
) -> Result<Option<Entry>, Never> {
  let mut first = None;
  let mut kept = Vec::new();

  for entry in entries.drain(..) {
    match Identity::SCHEMA.equivalent(&key(&entry), &revoked) {
      Ok(Equivalence::Different) => kept.push(entry),
      Ok(Equivalence::Equal) => {
        let _removed = first.get_or_insert(entry);
      }
    }
  }

  *entries = kept;
  Ok(first)
}

fn queued(record: Admitted<Device>, operation: Operation) -> Result<Admitted<Device>, Fault> {
  let Ok(fit) = Identity::SCHEMA.equivalent(&record.operation, &operation);

  match fit {
    Equivalence::Equal => Ok(record),
    Equivalence::Different => Err(Fault::Stale),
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
  let Ok(fit) = Identity::SCHEMA.equivalent(&current.operation, &operation);

  match fit {
    Equivalence::Equal => Ok(Progress::Running(current.body)),
    Equivalence::Different => Ok(Progress::Accepted(record.body)),
  }
}
