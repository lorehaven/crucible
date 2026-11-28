//! End-to-end tests of Crucible in QEMU, without root on the host.
//!
//! The stick is made the way a user makes it (`make-usb.sh`, onto a virtual USB stick, inside a
//! virtual Arch system), and every scenario boots that stick, installs, boots the installed disk
//! and looks at what came out.

pub mod host;
pub mod report;
pub mod scenarios;
pub mod shell;
pub mod ssh;
pub mod stick;
pub mod vm;
