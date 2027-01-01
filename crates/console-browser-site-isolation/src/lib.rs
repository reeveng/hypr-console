//! Which site goes in which cage, and what it is lent while it is in there.
//!
//! A browser on Linux is a second operating system, and not out of ambition.
//! The system under it knows users and paths, and a page is neither, so the
//! browser writes its own process model, its own sandbox bolted on after the
//! fork, its own IPC, and its own prompts for the camera, each one a thing
//! the kernel has no word for. Here the kernel has the words. A job is a cage:
//! what is in it may start only what its policy lets it start, may reach only
//! what it was handed, and may have only its share. So the split is that the
//! cage is the system's and the choice of prisoner is the browser's, and this
//! crate is the second half, which is small because it is only a choice: a
//! table from a site to the job its renderer runs in, from a tab to its site,
//! and from a permission to the handle that was lent for it. Every refusal a
//! test here asks for is the kernel's refusal. Nothing in this file checks
//! anything a renderer does, because a check the browser makes is a check a
//! renderer that has taken the browser's word for it can skip.
//!
//! A site is whatever the caller says it is. The web's answer is a scheme and
//! a registrable domain, which needs a URL parsed and the public suffix list
//! read, and both are the web's to compute. What isolation needs of a site is
//! that two of them can be told apart, so a `Site` is bytes that are compared
//! and never read.
//!
//! One site, one job, one renderer. The first tab on a site makes the job
//! under the browser's own, with a share out of the browser's share and a
//! policy that denies starting a job or a process, and starts the renderer in
//! it. A second tab on the same site is drawn by that renderer. A process a
//! tab inside the same job was the other shape and was put down: the job is
//! the cage and both processes would be the same site inside it, so the second
//! one keeps nothing from the first that the first could not already reach,
//! and it is paid for in objects and handles out of a share the site was given
//! in order to be limited to. Every permission would also be lent once a
//! process and taken back once a process, and a withdrawal that misses one of
//! two is the fault this design exists to not have. What a process a tab does
//! buy is that one tab's crash is not the other's, which is a question about
//! restarting and belongs to whoever supervises, not to who is kept from whom.
//!
//! A sandbox is decided once, when the cage is built, because a policy is set
//! on an empty job or not at all. A second tab that names a different sandbox
//! for a site that has one is refused rather than quietly given the first:
//! the caller believed something about the cage that is not true of it.
//!
//! Running written code takes two things and either alone is refused. The
//! site's job must not deny `ReplaceAsExecutable`, which is the sandbox and is
//! for good; and its renderer must hold the executable resource, which is a
//! handle and can be taken back. The browser can pass that resource on only
//! if the system lent it one, so the entitlement is a chain of three choices
//! -- the system's, the browser's, the sandbox's -- and the kernel holds every
//! link. They are two knobs rather than one because they end differently: a
//! site whose just-in-time compiler is withdrawn halfway through its life
//! keeps its job and loses a handle.
//!
//! A permission is a handle, and the browser does not know what to. The
//! system writes a handle down the browser's channel with a name in the bytes
//! beside it -- the microphone, the executable resource -- and `accept` keeps
//! it under that name. `lend` makes a copy of it that stays here, makes a
//! narrowed copy of that, and writes the narrowed one down the site's
//! channel; `withdraw` is `revoke` from the copy that stayed, after which the
//! renderer holds nothing, however often it copied what it was sent and
//! wherever it put the copies. The copy that stays is one a site rather than
//! the browser's own handle because a revoke takes back everything made from
//! the handle it is asked of: lent straight from the one handle, taking the
//! microphone from one site took it from all of them. The executable resource
//! goes the same way with no line of its own, which is the argument that an
//! entitlement and a permission are one thing.
//!
//! Closing the last tab on a site kills its job, and then lets go of what the
//! browser held for it. Everything the renderer made was paid for by its job,
//! and everything the browser spent on it was a handle, an object or a message
//! nobody read, so afterwards the browser's budget and the kernel's count of
//! objects are what they were before the tab was opened. A step that fails
//! halfway through opening one undoes the steps before it for the same reason.
//!
//! A renderer is not trusted to be polite. One that never reads stops the
//! browser's writes at the channel's bound and costs it the bytes of those
//! messages and no more; one that asks for more than its site's share is told
//! `OverBudget` by its own job, and the job beside it never hears of it.
//!
//! `replace_renderer` replaces a site's process and channel while keeping
//! its job and tabs. The replacement starts with its bootstrap channel and
//! needs fresh grants. `receive` reads the site's next message. The caller
//! owns any handles it receives. Once a kill succeeds, access stays blocked
//! until replacement succeeds. Retrying replacement or closing the last tab
//! resumes cleanup at the first outstanding grant or handle.
//!
//! Two things are the nearest that could be written rather than what was
//! wanted. A renderer cannot ask what kind of object a handle names, so the
//! name of a permission rides in the bytes of the message that carries it. And
//! `open` finds the handle the browser was born with by asking the kernel for
//! every handle that process holds, a question nobody had to hold anything to
//! ask.
//!
//! Each provisional job, renderer or permission belongs to one synchronous
//! scope. A successful operation hands it off. A failure runs cleanup before
//! the caller regains the kernel, with inner scopes closing first.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod walkthrough;

mod retirement;
use retirement::Renderer;

use alloc::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use alloc::vec::Vec;
use core::fmt;

use console_core_never::Never;
use console_core_state_machine::{portable::Effect, scope};
use console_kernel::handles::{
  Budget, ByteCount, Condition, CreatedProcess, HandleError, HandleValue, Kernel, Message,
  PolicyAction, ProcessId, Right, Rights,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site(pub Vec<u8>);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Permission(pub Vec<u8>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tab(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sandbox {
  pub share: ByteCount,
  pub replace_as_executable: PolicyAction,
}

#[derive(Debug, Clone, Copy)]
pub struct Opening<'denied> {
  pub by: ProcessId,
  pub under: HandleValue,
  pub share: ByteCount,
  pub denied: &'denied [Condition],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parent {
  pub job: HandleValue,
  pub process: HandleValue,
  pub channel: HandleValue,
}

console_core_failures::failure! {
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SiteIsolationError {
    Kernel(fault: HandleError) => "the kernel refused: {fault}",
    TabNotFound => "there is no such tab",
    SiteNotFound => "no tab is open on that site",
    PermissionNotFound => "the browser was never lent that permission",
    SandboxDiffers => "the site already has a sandbox, and it is not the one asked for",
    AlreadyLent => "the site has already been lent that permission",
    NotLent => "the site was not lent that permission",
    UnexpectedMessage => "the message did not carry the one handle it was read for",
    NoResources => "the browser has run out of numbers for tabs",
  }
  fn format_site_isolation_error;
}

impl fmt::Display for SiteIsolationError {
  fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
    format_site_isolation_error(self, output)
  }
}

enum SandboxMatch {
  Same,
  Different,
}

impl From<bool> for SandboxMatch {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Different,
    }
  }
}

struct Isolated {
  sandbox: Sandbox,
  job: HandleValue,
  renderer: Renderer,
  tabs: BTreeSet<Tab>,
  lent: BTreeMap<Permission, HandleValue>,
}

pub struct Browser {
  process: ProcessId,
  bootstrap: HandleValue,
  job: HandleValue,
  permissions: BTreeMap<Permission, HandleValue>,
  sites: BTreeMap<Site, Isolated>,
  tabs: BTreeMap<Tab, Site>,
  next_tab: u64,
}

impl Sandbox {
  fn denied(self) -> Result<&'static [Condition], Never> {
    Ok(match self.replace_as_executable {
      PolicyAction::Allow => &[Condition::NewJob, Condition::NewProcess],
      PolicyAction::Deny => &[
        Condition::NewJob,
        Condition::NewProcess,
        Condition::ReplaceAsExecutable,
      ],
    })
  }
}

#[doc = "An acquisition failure skips rollback. A rollback failure takes precedence over the failed handoff."]
#[must_use]
fn provision<Resource: Copy, Value>(
  acquire: impl FnOnce(&mut Kernel) -> Result<Resource, HandleError>,
  handoff: impl FnOnce(&mut Kernel, Resource) -> Result<Value, SiteIsolationError>,
  rollback: impl FnOnce(&mut Kernel, Resource) -> Result<(), HandleError>,
) -> impl Effect<Value, SiteIsolationError, Kernel> {
  scope::provision(
    acquire,
    |kernel, resource| handoff(kernel, *resource),
    rollback,
  )
  .map(|(_, value)| value)
}

impl Opening<'_> {
  #[must_use]
  fn start<Value>(
    self,
    launch: impl FnOnce(&mut Kernel, HandleValue) -> Result<Value, SiteIsolationError>,
  ) -> impl Effect<Value, SiteIsolationError, Kernel> {
    provision(
      move |kernel| kernel.create_job(self.by, self.under, self.share),
      move |kernel, job| {
        kernel.set_policy(self.by, job, self.denied)?;
        launch(kernel, job)
      },
      move |kernel, job| {
        kernel.kill(self.by, job)?;
        kernel.close(self.by, job)
      },
    )
  }
}

impl Browser {
  pub fn open(
    provider: &mut Kernel,
    opening: Opening<'_>,
  ) -> Result<(Browser, Parent), SiteIsolationError> {
    let by = opening.by;
    opening
      .start(|authority, job| {
        provision(
          |kernel| kernel.create_process(by, job),
          |kernel, created| {
            let parent = Parent {
              job,
              process: created.process,
              channel: created.channel,
            };
            let browser = Self::born(kernel, by, created.id, parent)?;
            Ok((browser, parent))
          },
          |kernel, created| Self::close_process_handles(kernel, by, created),
        )
        .run(authority)
      })
      .run(provider)
  }

  fn born(
    kernel: &mut Kernel,
    by: ProcessId,
    process: ProcessId,
    parent: Parent,
  ) -> Result<Browser, SiteIsolationError> {
    let held = kernel.handles(process)?;

    let bootstrap = match held.first() {
      Some(bootstrap) => *bootstrap,
      None => return Err(SiteIsolationError::UnexpectedMessage),
    };

    Self::born_from_rights(kernel, by, parent)?;

    Self::born_with_bootstrap(kernel, process, bootstrap)
  }

  fn born_from_rights(
    provider: &mut Kernel,
    by: ProcessId,
    parent: Parent,
  ) -> Result<(), SiteIsolationError> {
    let Ok(managing) = Rights::from_rights(&[Right::ManageJob, Right::Transfer]);
    provision(
      |kernel| kernel.duplicate(by, parent.job, managing),
      |kernel, lent| {
        kernel.write(by, parent.channel, &[], &[lent])?;
        Ok(())
      },
      |kernel, lent| kernel.close(by, lent),
    )
    .run(provider)
  }

  fn born_with_bootstrap(
    kernel: &mut Kernel,
    process: ProcessId,
    bootstrap: HandleValue,
  ) -> Result<Browser, SiteIsolationError> {
    let message = kernel.read(process, bootstrap)?;

    match message.handles.as_slice() {
      [job] => Ok(Browser {
        process,
        bootstrap,
        job: *job,
        permissions: BTreeMap::new(),
        sites: BTreeMap::new(),
        tabs: BTreeMap::new(),
        next_tab: 1,
      }),
      _ => Err(SiteIsolationError::UnexpectedMessage),
    }
  }

  pub fn accept(&mut self, kernel: &mut Kernel) -> Result<Permission, SiteIsolationError> {
    let message = kernel.read(self.process, self.bootstrap)?;

    match message.handles.as_slice() {
      [handle] => {
        let permission = Permission(message.bytes);

        match self.permissions.insert(permission.clone(), *handle) {
          Some(replaced) => {
            kernel.close(self.process, replaced)?;
          }
          None => {}
        }

        Ok(permission)
      }
      _ => {
        for handle in &message.handles {
          kernel.close(self.process, *handle)?;
        }

        Err(SiteIsolationError::UnexpectedMessage)
      }
    }
  }

  pub fn open_tab(
    &mut self,
    kernel: &mut Kernel,
    site: &Site,
    sandbox: Sandbox,
  ) -> Result<Tab, SiteIsolationError> {
    let tab = Tab(self.next_tab);

    let next = self
      .next_tab
      .checked_add(1)
      .ok_or(SiteIsolationError::NoResources)?;

    self.open_sites(kernel, site, sandbox, tab)?;

    self.next_tab = next;

    let _fresh = self.tabs.insert(tab, site.clone());

    Ok(tab)
  }

  fn open_sites(
    &mut self,
    kernel: &mut Kernel,
    site: &Site,
    sandbox: Sandbox,
    tab: Tab,
  ) -> Result<(), SiteIsolationError> {
    match self.sites.get_mut(site) {
      Some(isolated) => match SandboxMatch::from(isolated.sandbox == sandbox) {
        SandboxMatch::Same => {
          let _running = isolated.renderer.running()?;
          let _fresh = isolated.tabs.insert(tab);
        }
        SandboxMatch::Different => return Err(SiteIsolationError::SandboxDiffers),
      },
      None => {
        let mut isolated = Browser::isolate(kernel, self.process, self.job, sandbox)?;
        let _fresh = isolated.tabs.insert(tab);
        let _first = self.sites.insert(site.clone(), isolated);
      }
    }

    Ok(())
  }

  fn isolate(
    provider: &mut Kernel,
    by: ProcessId,
    under: HandleValue,
    sandbox: Sandbox,
  ) -> Result<Isolated, SiteIsolationError> {
    let Ok(denied) = sandbox.denied();
    let opening = Opening {
      by,
      under,
      share: sandbox.share,
      denied,
    };
    opening
      .start(|kernel, job| {
        let renderer = kernel.create_process(by, job)?;
        Ok(Isolated {
          sandbox,
          job,
          renderer: Renderer::Running(renderer),
          tabs: BTreeSet::new(),
          lent: BTreeMap::new(),
        })
      })
      .run(provider)
  }

  pub fn close_tab(&mut self, kernel: &mut Kernel, tab: Tab) -> Result<(), SiteIsolationError> {
    let site = match self.tabs.get(&tab) {
      Some(site) => site.clone(),
      None => return Err(SiteIsolationError::TabNotFound),
    };

    self.close_tab_with_site(kernel, tab, &site)
  }

  fn close_tab_with_site(
    &mut self,
    kernel: &mut Kernel,
    tab: Tab,
    site: &Site,
  ) -> Result<(), SiteIsolationError> {
    let isolated = self
      .sites
      .get_mut(site)
      .ok_or(SiteIsolationError::SiteNotFound)?;

    match isolated.tabs.len() {
      0 => return Err(SiteIsolationError::TabNotFound),
      1 => {
        isolated.end(kernel, self.process)?;
        let _ended = self.sites.remove(site);
      }
      2.. => {
        let _closed = isolated.tabs.remove(&tab);
      }
    }

    let _closed = self.tabs.remove(&tab);

    Ok(())
  }

  pub fn replace_renderer(
    &mut self,
    kernel: &mut Kernel,
    site: &Site,
  ) -> Result<ProcessId, SiteIsolationError> {
    let isolated = self
      .sites
      .get_mut(site)
      .ok_or(SiteIsolationError::SiteNotFound)?;
    let by = self.process;
    let job = isolated.job;
    let (next, ()) = scope::provision(
      |context: &mut (&mut Kernel, &mut Isolated)| context.0.create_process(by, job),
      |(authority, current), _| current.retire(authority, by),
      |(authority, _), replacement| {
        authority.kill(by, replacement.process)?;
        Self::close_process_handles(authority, by, replacement)
      },
    )
    .run(&mut (kernel, &mut *isolated))?;

    isolated.renderer = Renderer::Running(next);

    Ok(next.id)
  }

  fn close_process_handles(
    kernel: &mut Kernel,
    by: ProcessId,
    created: CreatedProcess,
  ) -> Result<(), HandleError> {
    kernel.close(by, created.process)?;
    kernel.close(by, created.channel)?;

    Ok(())
  }

  fn take_back(kernel: &mut Kernel, by: ProcessId, kept: HandleValue) -> Result<(), HandleError> {
    match kernel.revoke(by, kept) {
      Ok(()) => kernel.close(by, kept),
      Err(HandleError::BadHandle) => Ok(()),
      Err(fault) => Err(fault),
    }
  }

  pub fn lend(
    &mut self,
    provider: &mut Kernel,
    site: &Site,
    permission: &Permission,
    narrowed: Rights,
  ) -> Result<(), SiteIsolationError> {
    let held = match self.permissions.get(permission) {
      Some(held) => *held,
      None => return Err(SiteIsolationError::PermissionNotFound),
    };

    let isolated = self
      .sites
      .get_mut(site)
      .ok_or(SiteIsolationError::SiteNotFound)?;

    let renderer = isolated.renderer.running()?;
    let vacant = match isolated.lent.entry(permission.clone()) {
      Entry::Occupied(_) => return Err(SiteIsolationError::AlreadyLent),
      Entry::Vacant(slot) => slot,
    };

    let by = self.process;
    let kept = provision(
      |kernel| {
        let whole = kernel.handle_rights(by, held)?;
        kernel.duplicate(by, held, whole)
      },
      |kernel, kept| {
        let copy = kernel.duplicate(by, kept, narrowed)?;
        kernel.write(by, renderer.channel, &permission.0, &[copy])?;
        Ok(kept)
      },
      |kernel, kept| {
        kernel.revoke(by, kept)?;
        kernel.close(by, kept)
      },
    )
    .run(provider)?;
    let _recorded = vacant.insert(kept);
    Ok(())
  }

  pub fn withdraw(
    &mut self,
    kernel: &mut Kernel,
    site: &Site,
    permission: &Permission,
  ) -> Result<(), SiteIsolationError> {
    let isolated = match self.sites.get_mut(site) {
      Some(isolated) => isolated,
      None => return Err(SiteIsolationError::SiteNotFound),
    };

    let _running = isolated.renderer.running()?;
    let kept = match isolated.lent.get(permission) {
      Some(kept) => *kept,
      None => return Err(SiteIsolationError::NotLent),
    };

    Browser::take_back(kernel, self.process, kept)?;

    let _lent = isolated.lent.remove(permission);

    Ok(())
  }

  pub fn send(
    &self,
    kernel: &mut Kernel,
    site: &Site,
    bytes: &[u8],
  ) -> Result<(), SiteIsolationError> {
    let isolated = self.isolated(site)?;

    let renderer = isolated.renderer.running()?;
    kernel.write(self.process, renderer.channel, bytes, &[])?;

    Ok(())
  }

  pub fn receive(&self, kernel: &mut Kernel, site: &Site) -> Result<Message, SiteIsolationError> {
    let isolated = self.isolated(site)?;
    let renderer = isolated.renderer.running()?;
    let message = kernel.read(self.process, renderer.channel)?;

    Ok(message)
  }

  pub fn process(&self) -> Result<ProcessId, Never> {
    Ok(self.process)
  }

  pub fn renderer(&self, site: &Site) -> Result<ProcessId, SiteIsolationError> {
    let isolated = self.isolated(site)?;

    let renderer = isolated.renderer.running()?;
    Ok(renderer.id)
  }

  pub fn budget(&self, kernel: &mut Kernel) -> Result<Budget, SiteIsolationError> {
    let budget = kernel.budget(self.process, self.job)?;

    Ok(budget)
  }

  pub fn site_budget(
    &self,
    kernel: &mut Kernel,
    site: &Site,
  ) -> Result<Budget, SiteIsolationError> {
    let isolated = self.isolated(site)?;
    let budget = kernel.budget(self.process, isolated.job)?;

    Ok(budget)
  }

  fn isolated(&self, site: &Site) -> Result<&Isolated, SiteIsolationError> {
    match self.sites.get(site) {
      Some(isolated) => Ok(isolated),
      None => Err(SiteIsolationError::SiteNotFound),
    }
  }
}

impl From<HandleError> for SiteIsolationError {
  fn from(fault: HandleError) -> SiteIsolationError {
    SiteIsolationError::Kernel(fault)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_kernel::handles::Boot;

  fn opened() -> Result<(Kernel, Browser, Site, Sandbox, Tab), SiteIsolationError> {
    let Boot {
      mut kernel,
      root,
      root_job,
      ..
    } = Kernel::boot(ByteCount(268_435_456))?;
    let opening = Opening {
      by: root,
      under: root_job,
      share: ByteCount(16_777_216),
      denied: &[],
    };
    let (mut browser, _parent) = Browser::open(&mut kernel, opening)?;
    let site = Site(Vec::new());
    let sandbox = Sandbox {
      share: ByteCount(1_048_576),
      replace_as_executable: PolicyAction::Deny,
    };
    let tab = browser.open_tab(&mut kernel, &site, sandbox)?;
    Ok((kernel, browser, site, sandbox, tab))
  }

  #[test]
  fn failed_retirement_discards_the_provisional_process_and_channel()
  -> Result<(), SiteIsolationError> {
    let (mut kernel, mut browser, site, _sandbox, tab) = opened()?;
    let isolated = browser.isolated(&site)?;
    let old = isolated.renderer.running()?;
    kernel.close(browser.process, old.process)?;
    let before = browser.budget(&mut kernel)?;
    let site_before = browser.site_budget(&mut kernel, &site)?;
    let objects = kernel.object_count()?;

    assert_eq!(
      browser.replace_renderer(&mut kernel, &site),
      Err(SiteIsolationError::Kernel(HandleError::BadHandle))
    );
    assert_eq!(browser.renderer(&site), Ok(old.id));
    assert_eq!(browser.budget(&mut kernel), Ok(before));
    assert_eq!(browser.site_budget(&mut kernel, &site), Ok(site_before));
    assert_eq!(kernel.object_count(), Ok(objects));
    browser.send(&mut kernel, &site, b"still connected")?;
    browser.close_tab(&mut kernel, tab)
  }

  #[test]
  fn a_retired_renderer_stays_unavailable_until_handoff() -> Result<(), SiteIsolationError> {
    let (mut kernel, mut browser, site, sandbox, tab) = opened()?;
    let old = browser.renderer(&site)?;
    let isolated = browser
      .sites
      .get_mut(&site)
      .ok_or(SiteIsolationError::SiteNotFound)?;
    isolated.retire(&mut kernel, browser.process)?;
    let blocked = SiteIsolationError::Kernel(HandleError::BadState);
    assert_eq!(browser.renderer(&site), Err(blocked));
    assert_eq!(browser.open_tab(&mut kernel, &site, sandbox), Err(blocked));
    assert_eq!(browser.send(&mut kernel, &site, b"retired"), Err(blocked));
    let fresh = browser.replace_renderer(&mut kernel, &site)?;
    assert_ne!(fresh, old);
    assert_eq!(browser.renderer(&site), Ok(fresh));
    browser.send(&mut kernel, &site, b"connected")?;
    browser.close_tab(&mut kernel, tab)
  }
}
