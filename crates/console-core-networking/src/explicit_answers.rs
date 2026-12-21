//! Named outcomes at the crate's interfaces.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acceptance {
  Accepted,
  Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acknowledgment {
  Pending,
  Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
  Active,
  Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnyInternetAddress {
  Enabled,
  Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Broadcast {
  Broadcast,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Candidate {
  Accepted,
  Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumComputation {
  Computed,
  Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksumValidity {
  Valid,
  Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTimer {
  Due,
  Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayedAcknowledgment {
  Expired,
  Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Egress {
  Permitted,
  Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emptiness {
  Empty,
  NonEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
  Set,
  Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fragmentation {
  Prohibited,
  Allowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fullness {
  Full,
  NotFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalUnicast {
  Global,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gateway {
  Default,
  Specific,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hole {
  Present,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImmediateAcknowledgment {
  Pending,
  Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAlive {
  Due,
  Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkLocal {
  LinkLocal,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerState {
  Accepting,
  NotListening,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locality {
  Local,
  Universal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookahead {
  Match,
  Mismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
  Contained,
  Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
  Error,
  Informational,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreFragments {
  More,
  Last,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Multicast {
  Multicast,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MulticastListenerDiscovery {
  MulticastListener,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nagle {
  Enabled,
  Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeighborDiscovery {
  NeighborDiscovery,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeighborPresence {
  Found,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
  Same,
  Different,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Openness {
  Open,
  Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Padding {
  Padding,
  Payload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payload {
  Present,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixValidity {
  Valid,
  Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
  Present,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceivePermission {
  Allowed,
  Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveReadiness {
  Ready,
  NotReady,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retransmit {
  Due,
  Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetransmitTimer {
  Retransmit,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectiveAckPermission {
  Permitted,
  NotPermitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendPermission {
  Allowed,
  Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolicitedNode {
  Solicited,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendReadiness {
  Ready,
  NotReady,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequenceTransmit {
  Pending,
  Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Specification {
  Unspecified,
  Specified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeout {
  Expired,
  Alive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerIdle {
  Idle,
  Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timestamp {
  Enabled,
  Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unicast {
  Unicast,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowUpdate {
  Pending,
  Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZeroWindowProbe {
  Due,
  Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZeroWindowProbeTimer {
  Probe,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hexadecimal {
  Hexadecimal,
  Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ipv6Half {
  Tail,
  Head,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawSocket {
  Handled,
  Unhandled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SynAcknowledgment {
  Paused,
  Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeWaitOrigin {
  Closing,
  FinWaitTwo,
}

impl From<bool> for Acceptance {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Accepted,
      false => Self::Rejected,
    }
  }
}

impl From<bool> for Acknowledgment {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Pending,
      false => Self::Idle,
    }
  }
}

impl From<bool> for Activity {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Active,
      false => Self::Idle,
    }
  }
}

impl From<bool> for AnyInternetAddress {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Enabled,
      false => Self::Disabled,
    }
  }
}

impl From<bool> for Broadcast {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Broadcast,
      false => Self::Other,
    }
  }
}

impl From<bool> for ChecksumValidity {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

impl From<bool> for CloseTimer {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Due,
      false => Self::Waiting,
    }
  }
}

impl From<bool> for DelayedAcknowledgment {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Expired,
      false => Self::Waiting,
    }
  }
}

impl From<bool> for Emptiness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Empty,
      false => Self::NonEmpty,
    }
  }
}

impl From<bool> for Flag {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Set,
      false => Self::Clear,
    }
  }
}

impl From<bool> for Fragmentation {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Prohibited,
      false => Self::Allowed,
    }
  }
}

impl From<bool> for Fullness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Full,
      false => Self::NotFull,
    }
  }
}

impl From<bool> for Gateway {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Default,
      false => Self::Specific,
    }
  }
}

impl From<bool> for GlobalUnicast {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Global,
      false => Self::Other,
    }
  }
}

impl From<bool> for ImmediateAcknowledgment {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Pending,
      false => Self::Idle,
    }
  }
}

impl From<bool> for KeepAlive {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Due,
      false => Self::Waiting,
    }
  }
}

impl From<bool> for LinkLocal {
  fn from(value: bool) -> Self {
    match value {
      true => Self::LinkLocal,
      false => Self::Other,
    }
  }
}

impl From<bool> for ListenerState {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Accepting,
      false => Self::NotListening,
    }
  }
}

impl From<bool> for Locality {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Local,
      false => Self::Universal,
    }
  }
}

impl From<bool> for Membership {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Contained,
      false => Self::Outside,
    }
  }
}

impl From<bool> for MessageKind {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Error,
      false => Self::Informational,
    }
  }
}

impl From<bool> for MoreFragments {
  fn from(value: bool) -> Self {
    match value {
      true => Self::More,
      false => Self::Last,
    }
  }
}

impl From<bool> for Multicast {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Multicast,
      false => Self::Other,
    }
  }
}

impl From<bool> for MulticastListenerDiscovery {
  fn from(value: bool) -> Self {
    match value {
      true => Self::MulticastListener,
      false => Self::Other,
    }
  }
}

impl From<bool> for Nagle {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Enabled,
      false => Self::Disabled,
    }
  }
}

impl From<bool> for NeighborDiscovery {
  fn from(value: bool) -> Self {
    match value {
      true => Self::NeighborDiscovery,
      false => Self::Other,
    }
  }
}

impl From<bool> for NeighborPresence {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Found,
      false => Self::Absent,
    }
  }
}

impl From<bool> for Network {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

impl From<bool> for Openness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Open,
      false => Self::Closed,
    }
  }
}

impl From<bool> for Padding {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Padding,
      false => Self::Payload,
    }
  }
}

impl From<bool> for PrefixValidity {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

impl From<bool> for Presence {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Present,
      false => Self::Absent,
    }
  }
}

impl From<bool> for ReceivePermission {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Allowed,
      false => Self::Denied,
    }
  }
}

impl From<bool> for ReceiveReadiness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ready,
      false => Self::NotReady,
    }
  }
}

impl From<bool> for Retransmit {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Due,
      false => Self::Waiting,
    }
  }
}

impl From<bool> for RetransmitTimer {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Retransmit,
      false => Self::Other,
    }
  }
}

impl From<bool> for SendPermission {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Allowed,
      false => Self::Denied,
    }
  }
}

impl From<bool> for SendReadiness {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Ready,
      false => Self::NotReady,
    }
  }
}

impl From<bool> for SequenceTransmit {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Pending,
      false => Self::Idle,
    }
  }
}

impl From<bool> for SolicitedNode {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Solicited,
      false => Self::Other,
    }
  }
}

impl From<bool> for Specification {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Unspecified,
      false => Self::Specified,
    }
  }
}

impl From<bool> for Timeout {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Expired,
      false => Self::Alive,
    }
  }
}

impl From<bool> for TimerIdle {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Idle,
      false => Self::Busy,
    }
  }
}

impl From<bool> for Timestamp {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Enabled,
      false => Self::Disabled,
    }
  }
}

impl From<bool> for Unicast {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Unicast,
      false => Self::Other,
    }
  }
}

impl From<bool> for WindowUpdate {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Pending,
      false => Self::Idle,
    }
  }
}

impl From<bool> for ZeroWindowProbe {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Due,
      false => Self::Waiting,
    }
  }
}

impl From<bool> for ZeroWindowProbeTimer {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Probe,
      false => Self::Other,
    }
  }
}
