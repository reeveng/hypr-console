/*! Network interface logic.

The `interface` module deals with the *network interfaces*. It filters incoming frames,
provides lookup and caching of hardware addresses, and handles management packets.
*/

mod neighbor;
mod polling;
mod route;
mod socket_metadata;
mod socket_set;

mod packet;

pub use self::polling::{
  Configuration, Interface, InterfaceInner as Context, ReceivePollOutcome, SocketPollOutcome,
};

pub use self::route::{Route, RouteTableFull, Routes};
pub use self::socket_set::{SocketHandle, SocketSet, SocketStorage};
