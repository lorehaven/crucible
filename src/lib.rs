//! Crucible: an opinionated Arch Linux installer.
//!
//! The flow is one-way and each stage is testable on its own: [`facts`] describes the machine,
//! [`config`] describes the wanted system, [`plan`] turns the two into a list of steps without
//! touching anything, and [`exec`] carries the steps out. [`tui`] is only a front end that edits a
//! configuration and watches an execution.

pub mod config;
pub mod exec;
pub mod facts;
pub mod packages;
pub mod plan;
pub mod secret;
pub mod tui;
