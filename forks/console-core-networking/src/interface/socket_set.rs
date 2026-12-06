use crate::slice_storage::SliceStorage;
use core::fmt;

use super::socket_metadata::Meta;
use crate::socket::{AnySocket, Socket};

/// Opaque struct with space for storing one socket.
///
/// This is public so you can use it to allocate space for storing
/// sockets when creating an Interface.
#[derive(Debug, Default)]
pub struct SocketStorage<'a> {
  inner: Option<Item<'a>>,
}

impl<'a> SocketStorage<'a> {
  pub const EMPTY: Self = Self { inner: None };
}

/// An item of a socket set.
#[derive(Debug)]
pub(crate) struct Item<'a> {
  pub(crate) meta: Meta,
  pub(crate) socket: Socket<'a>,
}

/// A handle, identifying a socket in an Interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct SocketHandle(usize);

impl fmt::Display for SocketHandle {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "#{}", self.0)
  }
}

/// An extensible set of sockets.
///
/// The lifetime `'a` is used when storing a `Socket<'a>`.  If you're using
/// owned buffers for your sockets (passed in as `Vec`s) you can use
/// `SocketSet<'static>`.
#[derive(Debug)]
pub struct SocketSet<'a> {
  sockets: SliceStorage<'a, SocketStorage<'a>>,
}

impl<'a> SocketSet<'a> {
  /// Create a socket set using the provided storage.
  #[must_use]
  pub fn new<SocketsT>(sockets: SocketsT) -> SocketSet<'a>
  where
    SocketsT: Into<SliceStorage<'a, SocketStorage<'a>>>,
  {
    let sockets_2 = <_ as ::core::convert::Into<
      crate::slice_storage::SliceStorage<'_, crate::interface::socket_set::SocketStorage<'_>>,
    >>::into(sockets);
    SocketSet { sockets: sockets_2 }
  }

  /// Add a socket, or return it to its owner if the set is full.
  pub fn try_add<T: AnySocket<'a>>(&mut self, socket: T) -> Result<SocketHandle, T> {
    fn put<'a>(index: usize, slot: &mut SocketStorage<'a>, socket: Socket<'a>) -> SocketHandle {
      net_trace!("[{}]: adding", index);
      let handle = SocketHandle(index);
      let mut meta = Meta::default();
      meta.handle = handle;
      *slot = SocketStorage {
        inner: Some(Item { meta, socket }),
      };
      handle
    }

    for (index, slot) in self.sockets.iter_mut().enumerate() {
      match { ::core::primitive::bool::then_some(slot.inner.is_none(), ()) } {
        ::core::option::Option::Some(()) => {
          return Ok(put(index, slot, socket.upcast()));
        }
        ::core::option::Option::None => {}
      }
    }

    match &mut self.sockets {
      SliceStorage::Borrowed(_) => Err(socket),
      #[cfg(test)]
      SliceStorage::Owned(sockets) => {
        sockets.push(SocketStorage { inner: None });
        let index = sockets.len() - 1;
        Ok(put(index, &mut sockets[index], socket.upcast()))
      }
    }
  }

  #[cfg(test)]
  pub(crate) fn add<T: AnySocket<'a>>(&mut self, socket: T) -> SocketHandle {
    match self.try_add(socket) {
      Ok(handle) => handle,
      Err(_full) => panic!("test socket storage is full"),
    }
  }

  /// Get a socket from the set by its handle, as mutable.
  ///
  /// # Panics
  /// This function may panic if the handle does not belong to this socket set
  /// or the socket has the wrong type.
  #[must_use]
  pub fn get<T: AnySocket<'a>>(&self, handle: SocketHandle) -> &T {
    match self.sockets[handle.0].inner.as_ref() {
      Some(item) => T::downcast(&item.socket).expect("handle refers to a socket of a wrong type"),
      None => panic!("handle does not refer to a valid socket"),
    }
  }

  /// Get a mutable socket from the set by its handle, as mutable.
  ///
  /// # Panics
  /// This function may panic if the handle does not belong to this socket set
  /// or the socket has the wrong type.
  pub fn get_mut<T: AnySocket<'a>>(&mut self, handle: SocketHandle) -> &mut T {
    match self.sockets[handle.0].inner.as_mut() {
      Some(item) => {
        T::downcast_mut(&mut item.socket).expect("handle refers to a socket of a wrong type")
      }
      None => panic!("handle does not refer to a valid socket"),
    }
  }

  /// Remove a socket from the set, without changing its state.
  ///
  /// # Panics
  /// This function may panic if the handle does not belong to this socket set.
  pub fn remove(&mut self, handle: SocketHandle) -> Socket<'a> {
    net_trace!("[{}]: removing", handle.0);

    match self.sockets[handle.0].inner.take() {
      Some(item) => item.socket,
      None => panic!("handle does not refer to a valid socket"),
    }
  }

  /// Get an iterator to the inner sockets.
  #[must_use]
  pub fn iter(&self) -> impl Iterator<Item = (SocketHandle, &Socket<'a>)> {
    self.items().map(|i| (i.meta.handle, &i.socket))
  }

  /// Get a mutable iterator to the inner sockets.
  pub fn iter_mut(&mut self) -> impl Iterator<Item = (SocketHandle, &mut Socket<'a>)> {
    self.items_mut().map(|i| (i.meta.handle, &mut i.socket))
  }

  /// Iterate every socket in this set.
  #[must_use]
  pub(crate) fn items(&self) -> impl Iterator<Item = &Item<'a>> + '_ {
    self.sockets.iter().filter_map(|x| x.inner.as_ref())
  }

  /// Iterate every socket in this set.
  pub(crate) fn items_mut(&mut self) -> impl Iterator<Item = &mut Item<'a>> + '_ {
    self.sockets.iter_mut().filter_map(|x| x.inner.as_mut())
  }
}
