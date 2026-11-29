//! Every application this machine can open, in the order someone opens them.
//!
//! Applications come out in the order you actually use them: the ones you open
//! most, most often, and everything else alphabetically after them.
//!
//! What is typed is a name to the machine and a question to the browser. The
//! last row of the list offers to ask it, under whatever the machine answered
//! with, which is the answer to someone looking for something this machine
//! does not have or has under another name.

pub mod cache;
pub mod counts;
pub mod entry;
pub mod found;
pub mod icons;
pub mod launch;
pub mod narrow;
pub mod terminal;
pub mod words;
