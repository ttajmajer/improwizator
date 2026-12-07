//! GUI-independent settings model: turns the user's setup into an engine plan.

pub mod accept;
pub mod i18n;
pub mod logic;
pub mod logic_parts;
pub mod pending;

#[cfg(test)]
mod bridge_tests;
#[cfg(test)]
mod reload_tests;
