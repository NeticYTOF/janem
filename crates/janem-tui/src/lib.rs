//! janem terminal interface.
//!
//! This crate draws and nothing else. It sends commands to the backend and renders
//! from backend events plus its own view state. Every screen, colour and key lives
//! here, so the whole interface can be replaced without touching the backend.
//! `docs/ui-spec.md` is the spec this crate is meant to satisfy.

#![forbid(unsafe_code)]
