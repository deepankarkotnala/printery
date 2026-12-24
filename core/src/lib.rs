//! Lustre core: layout, rendering and printing — everything except the UI.
//!
//! Pure Rust, no Epson code. Printing goes through the macOS print system
//! (CUPS), so the installed Epson driver or AirPrint does the device talk.

pub mod cups;
pub mod epson;
pub mod imaging;
pub mod job;
pub mod layout;
pub mod model;
pub mod paper;
pub mod pdf;
pub mod ppd;
pub mod render;
pub mod text;
