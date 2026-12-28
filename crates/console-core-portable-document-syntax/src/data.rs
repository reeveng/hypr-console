use crate::object::ObjectIdentifier;
use crate::object::Stream;
use crate::sync::MutexExt;
use crate::util::SegmentList;
use alloc::borrow::Cow;
use alloc::vec::Vec;
#[cfg(not(feature = "std"))]
use alloc::{collections::BTreeMap, rc::Rc};
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
#[cfg(feature = "std")]
use console_core_synchronization::nonpoison::Mutex;
#[cfg(not(feature = "std"))]
use core::cell::RefCell;
use core::fmt::{Debug, Formatter};
#[cfg(feature = "std")]
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The public PDF byte owner is cloned by readers of the same immutable input"
  )
)]
pub struct PdfData {
  #[cfg(feature = "std")]
  inner: Arc<dyn AsRef<[u8]> + Send + Sync>,
  #[cfg(not(feature = "std"))]
  inner: Rc<dyn AsRef<[u8]>>,
}

impl Debug for PdfData {
  fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
    write!(f, "PdfData {{ ... }}")
  }
}

impl AsRef<[u8]> for PdfData {
  fn as_ref(&self) -> &[u8] {
    (*self.inner).as_ref()
  }
}

#[cfg(feature = "std")]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The public conversion retains the caller's immutable shared PDF bytes"
  )
)]
impl<T: AsRef<[u8]> + Send + Sync + 'static> From<Arc<T>> for PdfData {
  fn from(data: Arc<T>) -> Self {
    Self { inner: data }
  }
}

#[cfg(not(feature = "std"))]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The public conversion retains the caller's immutable single-threaded PDF bytes"
  )
)]
impl<T: AsRef<[u8]> + 'static> From<Rc<T>> for PdfData {
  fn from(data: Rc<T>) -> Self {
    Self { inner: data }
  }
}

impl From<Vec<u8>> for PdfData {
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    expect(
      explicit081_no_shared_ownership,
      reason = "Multiple document objects borrow slices from this immutable byte owner"
    )
  )]
  fn from(data: Vec<u8>) -> Self {
    Self {
      inner: cfg_select! {
        feature = "std" => { Arc::new(data) }
        _ => { Rc::new(data) }
      },
    }
  }
}

pub(crate) struct Data {
  data: PdfData,

  decoded: SegmentList<Option<Vec<u8>>, 32>,
  map: cfg_select! {
    feature = "std" => { Mutex<HashMap<ObjectIdentifier, u64>> }
    _ => { RefCell<BTreeMap<ObjectIdentifier, u64>> }
  },
}

impl Debug for Data {
  fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
    write!(f, "Data {{ ... }}")
  }
}

impl Data {
  pub(crate) fn new(data: PdfData) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(decoded) = SegmentList::new();

    Ok(Self {
      data,
      decoded,
      map: cfg_select! {
        feature = "std" => { Mutex::new(HashMap::new()) }
        _ => { RefCell::new(BTreeMap::new()) }
      },
    })
  }

  pub(crate) fn get(&self) -> core::result::Result<&PdfData, console_core_never::Never> {
    Ok(&self.data)
  }

  #[cfg_attr(
    dylint_lib = "explicit049_no_recursion",
    expect(
      explicit049_no_recursion,
      reason = "The cache marks a stream's slot before decoding it and indirect references are depth-limited"
    )
  )]
  pub(crate) fn decoded_stream(
    &self,
    id: ObjectIdentifier,
    stream: &Stream<'_>,
  ) -> Result<Option<&[u8]>, Never> {
    let Ok(slot) = self.stream_slot(id);
    let Ok(decoded) = match slot {
      None => return Ok(None),
      Some(StreamSlot::Existing(index)) => self.decoded.get(index),
      Some(StreamSlot::New(index)) => {
        self.decoded.get_or_init(index, || match stream.decoded() {
          Ok(bytes) => Some(Cow::into_owned(bytes)),
          Err(_invalid_stream_encoding) => None,
        })
      }
    };
    Ok(decoded.and_then(Option::as_deref))
  }

  fn stream_slot(&self, id: ObjectIdentifier) -> Result<Option<StreamSlot>, Never> {
    let Ok(acquired) = self.map.get();
    let mut map = match acquired {
      Some(map) => map,
      None => return Ok(None),
    };
    Ok(Some(match map.get(&id).copied() {
      Some(index) => StreamSlot::Existing(index),
      None => {
        let Ok(index) = fixed_index(map.len());
        map.insert(id, index);
        StreamSlot::New(index)
      }
    }))
  }
}

enum StreamSlot {
  Existing(u64),
  New(u64),
}
