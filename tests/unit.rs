// The custom harness does not set `cfg(test)`, so clippy no longer treats these files as test code.
#![allow(clippy::wildcard_imports)]

#[path = "unit/support.rs"]
mod support;

#[path = "unit/config_tests.rs"]
mod config_tests;
#[path = "unit/exec_tests.rs"]
mod exec_tests;
#[path = "unit/facts_tests.rs"]
mod facts_tests;
#[path = "unit/plan_tests.rs"]
mod plan_tests;
#[path = "unit/tui_tests.rs"]
mod tui_tests;

quench_test::main!();
