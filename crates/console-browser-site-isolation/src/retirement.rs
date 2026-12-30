//! A successful kill is irreversible. Remember the next release until it
//! succeeds, even when the provisional replacement has to be rolled back.

use super::{
  Browser, CreatedProcess, HandleError, HandleValue, Isolated, Kernel, Permission, ProcessId,
};
use alloc::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) enum Renderer {
  Running(CreatedProcess),
  Replacing(Release),
  Closing(Release),
}

#[derive(Clone, Copy)]
pub(super) enum Release {
  Grants(CreatedProcess),
  Process(CreatedProcess),
  Channel(HandleValue),
  Done,
}

impl Renderer {
  pub(super) fn running(self) -> Result<CreatedProcess, HandleError> {
    match self {
      Self::Running(process) => Ok(process),
      Self::Replacing(_) | Self::Closing(_) => Err(HandleError::BadState),
    }
  }
}

impl Isolated {
  pub(super) fn retire(&mut self, kernel: &mut Kernel, by: ProcessId) -> Result<(), HandleError> {
    match self.renderer {
      Renderer::Running(old) => {
        kernel.kill(by, old.process)?;
        self.renderer = Renderer::Replacing(Release::Grants(old));
      }
      Renderer::Replacing(_) => {}
      Renderer::Closing(_) => return Err(HandleError::BadState),
    }

    self.release(kernel, by)
  }

  pub(super) fn end(&mut self, kernel: &mut Kernel, by: ProcessId) -> Result<(), HandleError> {
    self.begin_close(kernel, by)?;
    self.release(kernel, by)?;
    kernel.close(by, self.job)
  }

  fn begin_close(&mut self, kernel: &mut Kernel, by: ProcessId) -> Result<(), HandleError> {
    let pending = match self.renderer {
      Renderer::Running(old) => Release::Grants(old),
      Renderer::Replacing(step) => step,
      Renderer::Closing(_) => return Ok(()),
    };
    kernel.kill(by, self.job)?;
    self.renderer = Renderer::Closing(pending);
    Ok(())
  }

  fn release(&mut self, kernel: &mut Kernel, by: ProcessId) -> Result<(), HandleError> {
    let step = match &mut self.renderer {
      Renderer::Running(_) => return Err(HandleError::BadState),
      Renderer::Replacing(step) | Renderer::Closing(step) => step,
    };
    step.finish(&mut self.lent, kernel, |authority, work| {
      work.perform(authority, by)
    })
  }
}

#[derive(Debug, PartialEq, Eq)]
enum Work {
  Revoke(HandleValue),
  Close(HandleValue),
}

impl Work {
  fn perform(self, kernel: &mut Kernel, by: ProcessId) -> Result<(), HandleError> {
    match self {
      Self::Revoke(kept) => Browser::take_back(kernel, by, kept),
      Self::Close(handle) => match kernel.close(by, handle) {
        Ok(()) | Err(HandleError::BadHandle) => Ok(()),
        Err(fault) => Err(fault),
      },
    }
  }
}

impl Release {
  fn finish<Provider>(
    &mut self,
    lent: &mut BTreeMap<Permission, HandleValue>,
    provider: &mut Provider,
    mut perform: impl FnMut(&mut Provider, Work) -> Result<(), HandleError>,
  ) -> Result<(), HandleError> {
    for _step in 0..3 {
      let next = self.advance(lent, provider, &mut perform)?;
      *self = next;
    }

    Ok(())
  }

  fn advance<Provider>(
    self,
    lent: &mut BTreeMap<Permission, HandleValue>,
    provider: &mut Provider,
    perform: &mut impl FnMut(&mut Provider, Work) -> Result<(), HandleError>,
  ) -> Result<Self, HandleError> {
    match self {
      Self::Grants(old) => {
        Self::revoke_grants(lent, provider, perform)?;
        Ok(Self::Process(old))
      }
      Self::Process(old) => {
        perform(provider, Work::Close(old.process)).map(|()| Self::Channel(old.channel))
      }
      Self::Channel(channel) => perform(provider, Work::Close(channel)).map(|()| Self::Done),
      Self::Done => Ok(Self::Done),
    }
  }

  fn revoke_grants<Provider>(
    lent: &mut BTreeMap<Permission, HandleValue>,
    provider: &mut Provider,
    perform: &mut impl FnMut(&mut Provider, Work) -> Result<(), HandleError>,
  ) -> Result<(), HandleError> {
    let Ok(pending) = console_core_number_conversion::fixed_index(lent.len());

    for _grant in 0..pending {
      let entry = lent.first_entry().ok_or(HandleError::BadState)?;
      perform(provider, Work::Revoke(*entry.get()))?;
      let _released = entry.remove();
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::vec;
  use alloc::vec::Vec;
  use console_core_computer_concepts::Equality;
  use console_kernel::handles::{Boot, ByteCount};

  fn granted_process() -> Result<(CreatedProcess, HandleValue, HandleValue), HandleError> {
    let Boot {
      mut kernel,
      root,
      root_job,
      ..
    } = Kernel::boot(ByteCount(1_048_576))?;
    let old = kernel.create_process(root, root_job)?;
    let (one, two) = kernel.create_channel(root)?;
    Ok((old, one, two))
  }

  #[test]
  fn retry_starts_with_the_first_unfinished_release() -> Result<(), HandleError> {
    let (old, one, two) = granted_process()?;
    let mut lent = BTreeMap::from([(Permission(vec![1]), one), (Permission(vec![2]), two)]);
    let mut step = Release::Grants(old);
    let mut completed = Vec::new();

    for failure in [Work::Revoke(two), Work::Close(old.channel)] {
      let result = step.finish(
        &mut lent,
        &mut completed,
        |history, work| match Equality::from(work == failure) {
          Equality::Equal => Err(HandleError::BadState),
          Equality::Unequal => {
            history.push(work);
            Ok(())
          }
        },
      );
      assert_eq!(result, Err(HandleError::BadState));
    }

    assert!(lent.is_empty());
    assert!(matches!(step, Release::Channel(_)));
    step.finish(&mut lent, &mut completed, |history, work| {
      history.push(work);
      Ok(())
    })?;
    let done = step.finish(&mut lent, &mut completed, |_, _| Err(HandleError::BadState));
    assert_eq!(done, Ok(()));
    assert_eq!(
      completed,
      [
        Work::Revoke(one),
        Work::Revoke(two),
        Work::Close(old.process),
        Work::Close(old.channel)
      ]
    );
    Ok(())
  }
}
