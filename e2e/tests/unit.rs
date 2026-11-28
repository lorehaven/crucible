// The custom harness does not set `cfg(test)`, so clippy no longer treats these files as test code.
#![allow(clippy::wildcard_imports)]

//! The parts of the harness that need no virtual machine.

#[path = "unit/harness_tests.rs"]
mod harness_tests;
#[path = "unit/vm_tests.rs"]
mod vm_tests;

quench_test::main!();
