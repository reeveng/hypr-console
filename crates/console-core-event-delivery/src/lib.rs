//! Bounded delivery effects. Supply a feed for replay or a fixed set of
//! mailboxes when every subscriber must accept a publication together.

#![no_std]
#![forbid(unsafe_code)]

pub mod event_log;
pub mod publish_subscribe;
pub mod subscription_reference;
