//! D-Bus transport for the hosted desktop's session and system buses.
//!
//! Service owners interpret the messages. For example, the notifications
//! service answers calls on `org.freedesktop.Notifications`, while Bluetooth
//! clients subscribe to BlueZ property signals. The desktop event relay is
//! another subscriber and can turn those signals into refresh requests.
//!
//! [`connection`] authenticates with the bus and exchanges frames. [`replies`]
//! matches each response to the serial of its outstanding call. Callers
//! that invoke `busctl` use [`cli`] to construct the command.

pub mod activation;
pub mod cli;
pub mod connection;
pub mod introspection;
pub mod messages;
pub mod properties;
pub mod replies;
