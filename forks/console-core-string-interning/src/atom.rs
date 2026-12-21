//! Copyright 2014 The Servo Project Developers. See the COPYRIGHT
//! file at the top-level directory of this distribution.
//! Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
//! http://www.apache.org/licenses/LICENSE-2.0> or the MIT license
//! <LICENSE-MIT or http://opensource.org/licenses/MIT>, at your
//! option. This file may not be copied, modified, or distributed
//! except according to those terms.

use crate::dynamic_set::{Entry, dynamic_set};
use crate::static_sets::StaticAtomSet;
use debug_unreachable::debug_unreachable;

use std::borrow::Cow;
use std::cmp::Ordering::{self, Equal};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::mem;
use std::num::NonZeroU64;
use std::ops;
use std::slice;
use std::str;
use std::sync::atomic::Ordering::SeqCst;

const DYNAMIC_TAG: u8 = 0b_00;
const INLINE_TAG: u8 = 0b_01;
const STATIC_TAG: u8 = 0b_10;
const TAG_MASK: u64 = 0b_11;

const _: () = assert!(mem::align_of::<Entry>() >= TAG_MASK.next_power_of_two() as usize);

const LEN_OFFSET: u64 = 4;
const LEN_MASK: u64 = 0xF0;

const MAX_INLINE_LEN: usize = 7;
const STATIC_SHIFT_BITS: usize = 32;

#[derive(PartialEq, Eq)]

pub struct Atom<Static> {
    unsafe_data: NonZeroU64,
    phantom: PhantomData<Static>,
}

#[cfg(feature = "malloc_size_of")]
impl<Static: StaticAtomSet> malloc_size_of::MallocSizeOf for Atom<Static> {
    fn size_of(&self, _ops: &mut malloc_size_of::MallocSizeOfOps) -> usize {
        0
    }
}




impl<Static> Atom<Static> {
    #[inline(always)]
    #[doc(hidden)]
    #[must_use]
    pub const fn pack_static(n: u32) -> Self {
        Self {
            unsafe_data: unsafe {

                NonZeroU64::new_unchecked((STATIC_TAG as u64) | ((n as u64) << STATIC_SHIFT_BITS))
            },
            phantom: PhantomData,
        }
    }

    #[inline(always)]
    #[doc(hidden)]
    #[must_use]
    pub const fn pack_inline(mut n: u64, len: u8) -> Self {
        if cfg!(target_endian = "big") {



            n = n.to_le() << 8;
        }

        let data: u64 = (INLINE_TAG as u64) | ((len as u64) << LEN_OFFSET) | n;
        Self {

            unsafe_data: unsafe { NonZeroU64::new_unchecked(data) },
            phantom: PhantomData,
        }
    }

    #[must_use]
    fn tag(&self) -> u8 {
        (self.unsafe_data.get() & TAG_MASK) as u8
    }

    #[must_use]
    fn dynamic_ptr(&self) -> *const Entry {
        std::ptr::with_exposed_provenance(self.unsafe_data.get() as usize)
    }
}

impl<Static: StaticAtomSet> Atom<Static> {
    #[doc(hidden)]
    #[must_use]
    pub fn unsafe_data(&self) -> u64 {
        self.unsafe_data.get()
    }

    #[doc(hidden)]
    #[must_use]
    pub fn is_static(&self) -> bool {
        self.tag() == STATIC_TAG
    }

    #[doc(hidden)]
    #[must_use]
    pub fn is_dynamic(&self) -> bool {
        self.tag() == DYNAMIC_TAG
    }

    #[doc(hidden)]
    #[must_use]
    pub fn is_inline(&self) -> bool {
        self.tag() == INLINE_TAG
    }

    #[must_use]
    fn static_index(&self) -> u64 {
        self.unsafe_data.get() >> STATIC_SHIFT_BITS
    }

    #[must_use]
    pub fn get_hash(&self) -> u64 {
        match self.tag() {
            DYNAMIC_TAG => {
                let entry = self.dynamic_ptr();

                unsafe { (*entry).hash }
            }
            STATIC_TAG => Static::get().hashes[self.static_index() as usize],
            INLINE_TAG => self.unsafe_data.get(),

            _ => unsafe { debug_unreachable!() },
        }
    }

    #[must_use]
    pub fn try_static(string_to_add: &str) -> Option<Self> {
        Self::try_static_internal(string_to_add).ok()
    }

    fn try_static_internal(string_to_add: &str) -> Result<Self, phf_shared::Hashes> {
        let static_set = Static::get();
        let hash = phf_shared::hash(string_to_add, &static_set.key);
        let index = phf_shared::get_index(&hash, static_set.disps, static_set.atoms.len());

        if static_set.atoms[index as usize] == string_to_add {
            Ok(Self::pack_static(index))
        } else {
            Err(hash)
        }
    }

    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        self
    }

    #[inline]
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.as_str().as_bytes()
    }
}

impl<Static: StaticAtomSet> Default for Atom<Static> {
    #[inline]
    fn default() -> Self {
        Atom::pack_inline(0, 0)
    }
}

impl<Static: StaticAtomSet> Hash for Atom<Static> {
    #[inline]
    fn hash<H>(&self, state: &mut H)
    where
        H: Hasher,
    {
        state.write_u64(self.get_hash())
    }
}

impl<'a, Static: StaticAtomSet> From<Cow<'a, str>> for Atom<Static> {
    fn from(string_to_add: Cow<'a, str>) -> Self {
        let len = string_to_add.len();

        if len <= MAX_INLINE_LEN {
            let mut data: u64 = <u64 as ::core::convert::From<::core::primitive::u8>>::from(INLINE_TAG) | ((len as u64) << LEN_OFFSET);

            {
                let dest = inline_atom_slice_mut(&mut data);
                dest[..len].copy_from_slice(string_to_add.as_bytes());
            }

            Atom {

                unsafe_data: unsafe { NonZeroU64::new_unchecked(data) },
                phantom: PhantomData,
            }
        } else {
            Self::try_static_internal(&string_to_add).unwrap_or_else(|hash| {


                let hash_2 = ::core::primitive::u64::wrapping_shl(<u64 as ::core::convert::From<::core::primitive::u32>>::from(hash.g), 32_u32) | <u64 as ::core::convert::From<::core::primitive::u32>>::from(hash.f1);
                let ptr: std::ptr::NonNull<Entry> = dynamic_set().insert(string_to_add, hash_2);
                let data = ptr.as_ptr().expose_provenance() as u64;
                debug_assert!(0 == data & TAG_MASK);
                Atom {

                    unsafe_data: unsafe { NonZeroU64::new_unchecked(data) },
                    phantom: PhantomData,
                }
            })
        }
    }
}

impl<Static: StaticAtomSet> Clone for Atom<Static> {
    #[inline(always)]
    fn clone(&self) -> Self {
        if self.tag() == DYNAMIC_TAG {
            let entry = self.dynamic_ptr();

            // SAFETY: `self` is a valid Atom, meaning its `unsafe_data` points to a live `Entry`
            // kept alive by `self`'s reference count. We can safely dereference it.
            if unsafe { &*entry }.ref_count.fetch_add(1, SeqCst) == isize::MAX {
                std::process::abort();
            }
        }

        Atom { ..*self }
    }
}

impl<Static> Drop for Atom<Static> {
    #[inline]
    fn drop(&mut self) {
        if self.tag() == DYNAMIC_TAG {
            let entry = self.dynamic_ptr();

            #[cfg_attr(
              dylint_lib = "explicit112_blocking_scope",
              expect(
                explicit112_blocking_scope,
                reason = "the last dynamic reference must unlink the entry under its bucket lock before reclaiming its allocation"
              )
            )]
            if unsafe { &*entry }.ref_count.fetch_sub(1, SeqCst) == 1 {
                drop_slow(self)
            }
        }


        #[cold]
        fn drop_slow<Static>(this: &mut Atom<Static>) {
            dynamic_set().remove(this.dynamic_ptr().cast_mut());
        }
    }
}

impl<Static: StaticAtomSet> ops::Deref for Atom<Static> {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        unsafe {
            match self.tag() {
                DYNAMIC_TAG => {
                    let entry = self.dynamic_ptr();
                    &(*entry).string
                }
                INLINE_TAG => {
                    let len = (self.unsafe_data() & LEN_MASK) >> LEN_OFFSET;
                    debug_assert!(len as usize <= MAX_INLINE_LEN);
                    let src = inline_atom_slice(&self.unsafe_data);
                    str::from_utf8_unchecked(src.get_unchecked(..(len as usize)))
                }
                STATIC_TAG => Static::get().atoms[self.static_index() as usize],
                _ => debug_unreachable!(),
            }
        }
    }
}

impl<Static: StaticAtomSet> fmt::Debug for Atom<Static> {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let ty_str = unsafe {
            match self.tag() {
                DYNAMIC_TAG => "dynamic",
                INLINE_TAG => "inline",
                STATIC_TAG => "static",
                _ => debug_unreachable!(),
            }
        };

        write!(f, "Atom('{}' type={})", self, ty_str)
    }
}

impl<Static: StaticAtomSet> PartialOrd for Atom<Static> {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<Static: StaticAtomSet> Ord for Atom<Static> {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        if self.unsafe_data == other.unsafe_data {
            return Equal;
        }

        self.as_str().cmp(other.as_ref())
    }
}




impl<Static: StaticAtomSet> Atom<Static> {
    #[must_use]
    fn from_mutated_str<F: FnOnce(&mut str)>(s: &str, f: F) -> Self {
        let mut buffer = [const { mem::MaybeUninit::<u8>::uninit() }; 64];

        if let Some(buffer_prefix) = buffer.get_mut(..s.len()) {
            let buffer_ptr = buffer_prefix.as_mut_ptr().cast::<u8>();
            // SAFETY: `buffer_ptr` points to the `MaybeUninit` array.
            // We use `copy_nonoverlapping` to write valid data into it,
            // and then create a slice covering ONLY the initialized portion.
            let as_str = unsafe {
                buffer_ptr.copy_from_nonoverlapping(s.as_ptr(), s.len());
                let buffer_slice = slice::from_raw_parts_mut(buffer_ptr, s.len());
                std::str::from_utf8_unchecked_mut(buffer_slice)
            };
            f(as_str);
            Atom::from(&*as_str)
        } else {
            let mut string = s.to_owned();
            f(&mut string);
            Atom::from(string)
        }
    }

    #[must_use]
    pub fn to_ascii_uppercase(&self) -> Self {
        for (i, b) in self.bytes().enumerate() {
            if let b'a'..=b'z' = b {
                return Atom::from_mutated_str(self, |s| s[i..].make_ascii_uppercase());
            }
        }

        self.clone()
    }

    #[must_use]
    pub fn to_ascii_lowercase(&self) -> Self {
        for (i, b) in self.bytes().enumerate() {
            if let b'A'..=b'Z' = b {
                return Atom::from_mutated_str(self, |s| s[i..].make_ascii_lowercase());
            }
        }

        self.clone()
    }

    #[must_use]
    pub fn eq_ignore_ascii_case(&self, other: &Self) -> bool {
        (self == other) || self.eq_str_ignore_ascii_case(other)
    }

    #[must_use]
    pub fn eq_str_ignore_ascii_case(&self, other: &str) -> bool {
        self.as_str().eq_ignore_ascii_case(other)
    }
}

#[inline(always)]
#[must_use]
fn inline_atom_slice(x: &NonZeroU64) -> &[u8] {
    let x_2: *const NonZeroU64 = x;
    let mut data = x_2.cast::<u8>();

    if cfg!(target_endian = "little") {
        data = unsafe { data.offset(1) };
    }

    let len = 7;

    unsafe { slice::from_raw_parts(data, len) }
}

#[inline(always)]
fn inline_atom_slice_mut(x: &mut u64) -> &mut [u8] {
    let x_2: *mut u64 = x;
    let mut data = x_2.cast::<u8>();

    if cfg!(target_endian = "little") {
        data = unsafe { data.offset(1) };
    }

    let len = 7;

    unsafe { slice::from_raw_parts_mut(data, len) }
}
