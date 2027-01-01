//! Desktop actions shared by the controller, shortcut editor and button guide.
//! Resolve a press or a keyboard shortcut to a description of its effects.
//! The caller owns device access and delivery to the compositor.

pub mod actions;
pub mod binds;
pub mod buttons;
pub mod effect;
pub mod mode;

pub mod portable;
