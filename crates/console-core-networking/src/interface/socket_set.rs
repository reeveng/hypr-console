use crate::slice_storage::SliceStorage;
use core::fmt;

use super::socket_metadata::Metadata;
use crate::socket::{AnySocket, Socket};

#[derive(Debug, Default)]
pub struct SocketStorage<'a> {
  inner: Option<Item<'a>>,
}

impl<'a> SocketStorage<'a> {
  pub const EMPTY: Self = Self { inner: None };
}

#[derive(Debug)]
pub(crate) struct Item<'a> {
  pub(crate) meta: Metadata,
  pub(crate) socket: Socket<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct SocketHandle(u32);

impl fmt::Display for SocketHandle {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "#{}", self.0)
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SocketError {
  Absent,
  WrongType,
  Full,
}

#[derive(Debug)]
pub struct SocketSet<'a> {
  sockets: SliceStorage<'a, SocketStorage<'a>>,
}

impl<'a> SocketSet<'a> {
  pub fn new<SocketsT>(
    sockets: SocketsT,
  ) -> core::result::Result<SocketSet<'a>, console_core_never::Never>
  where
    SocketsT: Into<SliceStorage<'a, SocketStorage<'a>>>,
  {
    let sockets_2 = <_ as ::core::convert::Into<
      crate::slice_storage::SliceStorage<'_, crate::interface::socket_set::SocketStorage<'_>>,
    >>::into(sockets);

    Ok(SocketSet { sockets: sockets_2 })
  }

  pub fn try_add<T: AnySocket<'a>>(&mut self, socket: T) -> Result<SocketHandle, T> {
    fn put<'a>(
      index: u32,
      slot: &mut SocketStorage<'a>,
      socket: Socket<'a>,
    ) -> core::result::Result<SocketHandle, console_core_never::Never> {
      net_trace!("[{}]: adding", index);
      let handle = SocketHandle(index);
      let mut meta = Metadata::default();
      meta.handle = handle;
      *slot = SocketStorage {
        inner: Some(Item { meta, socket }),
      };

      Ok(handle)
    }

    for (index, slot) in (0_u32..=u32::MAX).zip(self.sockets.iter_mut()) {
      match slot.inner.as_ref() {
        Some(_occupied) => continue,
        None => {
          let Ok(handle) = put(index, slot, socket.upcast());
          return Ok(handle);
        }
      }
    }

    match &mut self.sockets {
      SliceStorage::Borrowed(_) => Err(socket),
      #[cfg(test)]
      SliceStorage::Owned(sockets) => {
        let index = match u32::try_from(sockets.len()) {
          Ok(at) => at,
          Err(_overflow) => return Err(socket),
        };
        let mut slot = SocketStorage::EMPTY;
        let Ok(handle) = put(index, &mut slot, socket.upcast());
        sockets.push(slot);
        Ok(handle)
      }
    }
  }

  #[cfg(test)]
  pub(crate) fn add<T: AnySocket<'a>>(&mut self, socket: T) -> Result<SocketHandle, SocketError> {
    self.try_add(socket).map_err(|_full| SocketError::Full)
  }

  pub fn get<T: AnySocket<'a>>(&self, handle: SocketHandle) -> Result<&T, SocketError> {
    let Ok(at) = console_core_number_conversion::index(handle.0);
    let item = self
      .sockets
      .get(at)
      .and_then(|slot| slot.inner.as_ref())
      .ok_or(SocketError::Absent)?;
    T::downcast(&item.socket).ok_or(SocketError::WrongType)
  }

  pub fn get_mut<T: AnySocket<'a>>(
    &mut self,
    handle: SocketHandle,
  ) -> Result<&mut T, SocketError> {
    let Ok(at) = console_core_number_conversion::index(handle.0);
    let item = self
      .sockets
      .get_mut(at)
      .and_then(|slot| slot.inner.as_mut())
      .ok_or(SocketError::Absent)?;
    T::downcast_mut(&mut item.socket).ok_or(SocketError::WrongType)
  }

  pub fn remove(&mut self, handle: SocketHandle) -> Result<Socket<'a>, SocketError> {
    let Ok(at) = console_core_number_conversion::index(handle.0);
    let item = self
      .sockets
      .get_mut(at)
      .and_then(|slot| slot.inner.take())
      .ok_or(SocketError::Absent)?;
    Ok(item.socket)
  }

  pub fn iter(
    &self,
  ) -> core::result::Result<
    impl Iterator<Item = (SocketHandle, &Socket<'a>)>,
    console_core_never::Never,
  > {
    let Ok(items) = self.items();

    Ok(items.map(|i| (i.meta.handle, &i.socket)))
  }

  pub fn iter_mut(
    &mut self,
  ) -> core::result::Result<
    impl Iterator<Item = (SocketHandle, &mut Socket<'a>)>,
    console_core_never::Never,
  > {
    let Ok(items_mut) = self.items_mut();

    Ok(items_mut.map(|i| (i.meta.handle, &mut i.socket)))
  }

  pub(crate) fn items(
    &self,
  ) -> core::result::Result<impl Iterator<Item = &Item<'a>> + '_, console_core_never::Never> {
    Ok(self.sockets.iter().filter_map(|x| x.inner.as_ref()))
  }

  pub(crate) fn items_mut(
    &mut self,
  ) -> core::result::Result<impl Iterator<Item = &mut Item<'a>> + '_, console_core_never::Never>
  {
    Ok(self.sockets.iter_mut().filter_map(|x| x.inner.as_mut()))
  }
}
