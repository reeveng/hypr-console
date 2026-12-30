//! A second ring-3 client on its own bootstrap channel. The supervisor
//! answers messages locally. This channel has no document grants.
use super::{
  AddressSpace, Channel, ChannelHandle, Client, Delivery, Dispatch, Error, Kernel, Outcome,
  Packet, Program, Receive, ReplyRegisters, ReplyTarget, RequestIdentifier, Runtime, Slot,
  Status, Submission, Task, programs, spawn, trace,
};
use console_operating_system_consoleos::interprocess_communication::Effect;

const HELD: RequestIdentifier = RequestIdentifier(4);

pub(super) struct Reader {
  pub(super) task: Task,
  supervisor: ChannelHandle,
  channel: Channel,
  progress: Progress,
}

#[derive(Clone, Copy)]
enum Progress {
  Waiting,
  Echoed,
  Denied,
}

impl Reader {
  pub(super) fn start(
    kernel: &mut Kernel,
    parent: console_kernel::handles::ProcessId,
    job: console_kernel::handles::HandleValue,
    space: &mut AddressSpace,
  ) -> Result<Self, Error> {
    let process = spawn(kernel, parent, job)?;
    let mut task = Task::start(kernel, process, space, Program::READER, 0)?;
    let Ok(()) = task.grant_channel(task.bootstrap);
    task.status = Status::WaitingForCommit;
    let Ok(client) = task.endpoint();
    let supervisor = ChannelHandle {
      process: parent,
      handle: process.channel,
    };
    let channel = Channel::open(kernel, client, supervisor)?;

    Ok(Self {
      task,
      supervisor,
      channel,
      progress: Progress::Waiting,
    })
  }

  fn call(&mut self, kernel: &mut Kernel, packet: Packet) -> Result<ReplyRegisters, Error> {
    let Ok(submission) = self.channel.review(packet);
    let Ok(client) = self.task.endpoint();

    self.enqueue(kernel, client, packet)?;
    self.accept(kernel, packet)?;
    let result = self.respond(kernel, packet, submission)?;
    self.refund(
      kernel,
      client,
      Packet {
        value: result.value,
        ..packet
      },
    )?;
    self.verify_reply(packet, result)
  }

  fn enqueue(
    &mut self,
    kernel: &mut Kernel,
    client: ChannelHandle,
    packet: Packet,
  ) -> Result<(), Error> {
    let submitted = self
      .channel
      .submit(kernel, client, Dispatch::Plain(packet), None)?;

    match submitted {
      Some(Delivery::Queued) => Ok(()),
      None | Some(Delivery::Direct) => Err(Error::Transport),
    }
  }

  fn accept(&mut self, kernel: &mut Kernel, packet: Packet) -> Result<(), Error> {
    let incoming = self.channel.receive(kernel, self.supervisor)?;

    match incoming {
      Receive::Arrived(received) => (received == packet).then_some(()).ok_or(Error::Transport),
      Receive::Closed | Receive::Wait => Err(Error::Transport),
    }
  }

  fn refund(
    &mut self,
    kernel: &mut Kernel,
    client: ChannelHandle,
    reply: Packet,
  ) -> Result<(), Error> {
    let sent = self.channel.reply(
      kernel,
      self.supervisor,
      ReplyTarget::Deferred(client),
      reply,
    )?;

    match sent {
      Some((Effect::Refunded { .. }, Delivery::Queued)) => Ok(()),
      None | Some(_) => Err(Error::Accounting),
    }
  }

  fn verify_reply(
    &mut self,
    packet: Packet,
    result: ReplyRegisters,
  ) -> Result<ReplyRegisters, Error> {
    let delivered = self.channel.take(packet.identifier)?;
    let receipt = delivered.ok_or(Error::Transport)?;
    ((receipt.packet, receipt.outcome) == (packet, Outcome::Reply(result.value)))
      .then_some(result)
      .ok_or(Error::Transport)
  }

  fn respond(
    &mut self,
    kernel: &mut Kernel,
    packet: Packet,
    submission: Submission,
  ) -> Result<ReplyRegisters, Error> {
    match (self.progress, submission, packet.value) {
      (Progress::Waiting, Submission::Message, programs::MARKER) => {
        self.progress = Progress::Echoed;
        Ok(ReplyRegisters {
          status: programs::OK,
          value: packet.value,
        })
      }
      (Progress::Echoed, Submission::Document(request), programs::OPEN_DOCUMENT) => {
        match self.channel.claim(kernel, self.supervisor, request.access) {
          Err(_denied) => {
            self.progress = Progress::Denied;
            Ok(ReplyRegisters {
              status: programs::DOCUMENT_DENIED,
              value: 0,
            })
          }
          Ok(()) => Err(Error::Transport),
        }
      }
      _ => Err(Error::Transport),
    }
  }

  pub(super) fn check(&self) -> Result<(), Error> {
    let Ok(reserved) = self.channel.reserved();
    let Ok(slot) = self.channel.slot();

    match (self.task.status, self.progress, reserved, slot) {
      (Status::Exited, Progress::Denied, 0, Slot::Free) => Ok(()),
      _ => Err(Error::Accounting),
    }
  }
}

impl Runtime<'_> {
  pub(super) fn reject_retired_reply(&mut self, packet: Packet) -> Result<(), Error> {
    let Ok(before) = self.channel.slot();
    let result = self.forward_reply(packet.identifier, super::REVISION, packet.operation)?;
    let Ok(after) = self.channel.slot();

    let expected = Slot::Ready(
      console_operating_system_consoleos::interprocess_communication::Receipt {
        packet,
        outcome: Outcome::PeerExited,
      },
    );
    let () = ((result, before, after) == (programs::REJECTED, expected, expected))
      .then_some(())
      .ok_or(Error::Accounting)?;
    let Ok(()) = trace(
      packet.identifier,
      packet.operation,
      "discarded retired reply without disturbing peer exit",
    );
    Ok(())
  }

  pub(super) fn hold_commit(&mut self, identifier: RequestIdentifier) -> Result<(), Error> {
    let Some(reader) = &mut self.reader else {
      return Ok(());
    };
    match (identifier, self.client.status, reader.task.status) {
      (HELD, Status::WaitingForReply(HELD), Status::WaitingForCommit) => {
        self.server.task.status = Status::WaitingForReader;
        reader.task.status = Status::Runnable;
        self.worker.status = Status::Runnable;
        Ok(())
      }
      (HELD, _, _) => Err(Error::Transport),
      _ => Ok(()),
    }
  }

  pub(super) fn reader_request(&mut self, request: Client) -> Result<(), Error> {
    match (self.server.task.status, self.client.status) {
      (Status::WaitingForReader, Status::WaitingForReply(HELD)) => {}
      _ => return Err(Error::Transport),
    }

    let reader = self.reader.as_mut().ok_or(Error::Transport)?;
    let reply = reader.handle(&mut self.kernel, request)?;
    let Ok(()) = reader.task.receive_result(reply);
    Ok(())
  }

  pub(super) fn release_commit(&mut self) -> Result<(), Error> {
    match self.server.task.status {
      Status::WaitingForReader => {
        self.reader.as_ref().ok_or(Error::Transport)?.check()?;
        let Ok(()) = trace(
          HELD,
          None,
          "reader received B-only once, read denied, two credits refunded while editor parked",
        );
        self.server.task.status = Status::Runnable;
      }
      Status::Runnable
      | Status::WaitingForRequest
      | Status::WaitingForCommit
      | Status::WaitingForReply(_)
      | Status::Exited => {}
      #[cfg(feature = "native-ipc-benchmark")]
      Status::WaitingForHandoff => {}
    }

    Ok(())
  }
}

impl Reader {
  fn handle(&mut self, kernel: &mut Kernel, request: Client) -> Result<ReplyRegisters, Error> {
    match request {
      Client::Call(packet) => self.call(kernel, packet),
      Client::Take(id) => {
        let duplicate = self.channel.take(id)?;
        duplicate
          .is_none()
          .then_some(ReplyRegisters {
            status: programs::REJECTED,
            value: 0,
          })
          .ok_or(Error::Accounting)
      }
      Client::Cancel(_) | Client::Restart | Client::Submit(_) => Err(Error::Transport),
    }
  }
}
