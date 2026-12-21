use core::ops::{Add, AddAssign, Sub, SubAssign};

#[derive(Debug)]
pub struct MachineCursor<'a, T, F> {
  data: &'a [T],
  pred: F,
  pos: u64,
}

impl<'a, T, F> MachineCursor<'a, T, F>
where
  F: Fn(&[T], u64) -> bool,
{
  #[must_use]
  pub fn new(data: &'a [T], pred: F) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(data.len());
    let pos = match (0..fixed_index).find(|i| pred(data, *i)) {
      Some(found_value) => found_value,
      None => {
        let Ok(length) = console_core_number_conversion::fixed_index(data.len());
        length
      }
    };

    Ok(Self { data, pred, pos })
  }

  fn advance1(&mut self) -> core::result::Result<(), console_core_never::Never> {
    self.pos = match (self.pos.wrapping_add(1)..{
      let Ok(length) = console_core_number_conversion::fixed_index(self.data.len());
      length
    })
      .find(|q| (self.pred)(self.data, *q))
    {
      Some(found_value) => found_value,
      None => {
        let Ok(length) = console_core_number_conversion::fixed_index(self.data.len());
        length
      }
    };

    Ok(())
  }

  fn recede1(&mut self) -> core::result::Result<(), console_core_never::Never> {
    self.pos = match (0..self.pos).rev().find(|q| (self.pred)(self.data, *q)) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 0,
    };

    Ok(())
  }

  #[must_use]
  pub fn index(&self) -> core::result::Result<u64, console_core_never::Never> {
    Ok(self.pos)
  }

  #[must_use]
  pub fn end(&self) -> core::result::Result<Self, console_core_never::Never>
  where
    F: Clone,
  {
    Ok(Self {
      data: self.data,
      pred: self.pred.clone(),
      pos: {
        let Ok(length) = console_core_number_conversion::fixed_index(self.data.len());
        length
      },
    })
  }
}

impl<T, F> Add<u64> for MachineCursor<'_, T, F>
where
  F: Fn(&[T], u64) -> bool,
{
  type Output = Self;

  fn add(mut self, rhs: u64) -> Self::Output {
    for _ in 0..rhs {
      let Ok(()) = self.advance1();
    }

    self
  }
}

impl<T, F> Sub<u64> for MachineCursor<'_, T, F>
where
  F: Fn(&[T], u64) -> bool,
{
  type Output = Self;

  fn sub(mut self, rhs: u64) -> Self::Output {
    for _ in 0..rhs {
      let Ok(()) = self.recede1();
    }

    self
  }
}

impl<T, F> AddAssign<u64> for MachineCursor<'_, T, F>
where
  F: Fn(&[T], u64) -> bool,
{
  fn add_assign(&mut self, rhs: u64) {
    for _ in 0..rhs {
      let Ok(()) = self.advance1();
    }
  }
}

impl<T, F> SubAssign<u64> for MachineCursor<'_, T, F>
where
  F: Fn(&[T], u64) -> bool,
{
  fn sub_assign(&mut self, rhs: u64) {
    for _ in 0..rhs {
      let Ok(()) = self.recede1();
    }
  }
}

impl<T, F> PartialEq for MachineCursor<'_, T, F> {
  fn eq(&self, other: &Self) -> bool {
    self.pos == other.pos
  }
}

impl<T, F> Clone for MachineCursor<'_, T, F>
where
  F: Clone,
{
  fn clone(&self) -> Self {
    Self {
      data: self.data,
      pred: self.pred.clone(),
      pos: self.pos,
    }
  }
}

impl<T, F> Copy for MachineCursor<'_, T, F> where F: Copy {}
