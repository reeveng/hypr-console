//! Cache guards for threaded reads and single-threaded document readers.

use console_core_never::Never;
#[cfg(feature = "std")]
use console_core_synchronization::nonpoison::{
  Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard,
};
#[cfg(not(feature = "std"))]
use core::cell::{Ref, RefCell, RefMut};
use core::ops::{Deref, DerefMut};

pub(crate) trait MutexExt<T> {
  type Guard<'guard>: DerefMut<Target = T>
  where
    Self: 'guard;

  fn get(&self) -> Result<Option<Self::Guard<'_>>, Never>;
}

#[cfg(feature = "std")]
impl<T> MutexExt<T> for Mutex<T> {
  type Guard<'guard>
    = MutexGuard<'guard, T>
  where
    Self: 'guard;

  fn get(&self) -> Result<Option<Self::Guard<'_>>, Never> {
    Ok(Some(self.lock()))
  }
}

#[cfg(not(feature = "std"))]
impl<T> MutexExt<T> for RefCell<T> {
  type Guard<'guard>
    = RefMut<'guard, T>
  where
    Self: 'guard;

  fn get(&self) -> Result<Option<Self::Guard<'_>>, Never> {
    Ok(match self.try_borrow_mut() {
      Ok(guard) => Some(guard),
      Err(_active_cache_borrow) => None,
    })
  }
}

pub(crate) trait RwLockExt<T> {
  type ReadGuard<'guard>: Deref<Target = T>
  where
    Self: 'guard;

  type WriteGuard<'guard>: DerefMut<Target = T>
  where
    Self: 'guard;

  fn get(&self) -> Option<Self::ReadGuard<'_>>;

  fn try_get(&self) -> Option<Self::ReadGuard<'_>>;

  fn try_put(&self) -> Option<Self::WriteGuard<'_>>;
}

#[cfg(feature = "std")]
impl<T> RwLockExt<T> for RwLock<T> {
  type ReadGuard<'guard>
    = RwLockReadGuard<'guard, T>
  where
    Self: 'guard;
  type WriteGuard<'guard>
    = RwLockWriteGuard<'guard, T>
  where
    Self: 'guard;

  fn get(&self) -> Option<Self::ReadGuard<'_>> {
    Some(self.read())
  }

  fn try_get(&self) -> Option<Self::ReadGuard<'_>> {
    self.try_read()
  }

  fn try_put(&self) -> Option<Self::WriteGuard<'_>> {
    self.try_write()
  }
}

#[cfg(not(feature = "std"))]
impl<T> RwLockExt<T> for RefCell<T> {
  type ReadGuard<'guard>
    = Ref<'guard, T>
  where
    Self: 'guard;
  type WriteGuard<'guard>
    = RefMut<'guard, T>
  where
    Self: 'guard;

  fn get(&self) -> Option<Self::ReadGuard<'_>> {
    self.try_get()
  }

  fn try_get(&self) -> Option<Self::ReadGuard<'_>> {
    match self.try_borrow() {
      Ok(guard) => Some(guard),
      Err(_active_write) => None,
    }
  }

  fn try_put(&self) -> Option<Self::WriteGuard<'_>> {
    match self.try_borrow_mut() {
      Ok(guard) => Some(guard),
      Err(_active_borrows) => None,
    }
  }
}
