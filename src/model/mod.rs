//! Shared domain models for the parity work.
//!
//! These modules are intentionally independent from the command layer so each
//! domain can be implemented and tested in its own workstream.

pub mod biome;
pub mod entity;
pub mod expression;
pub mod region;
pub mod rotation;
pub mod snapshot;
