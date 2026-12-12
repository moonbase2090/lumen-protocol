//! The evidence harness for `lumen-vector` rasterizers, shared by the
//! harness tests and the `vector_bench` example.
//!
//! Every rasterizer runs the same [`corpus`] of fills through the same
//! [`run`] code, so the choice between them rests on the same inputs:
//!
//! * [`stats`] times a rasterizer and reports median, p95 and worst per frame.
//! * [`golden`] stores and compares coverage images.
//! * [`workload`] holds whole display lists of real-world kinds, which limits
//!   are sized against.
//! * [`registry`] lists the rasterizers under test.
//! * [`reference`] computes exact coverage, to bless the goldens.
//!
//! Everything here is bounded: fixed corpus, fixed seeds, fixed sizes. There
//! is no fuzzing.
// Each user of this module uses part of it.
#![allow(dead_code)]
// Geometry code reads best with short names; the corpus is one long list.
#![allow(clippy::many_single_char_names, clippy::too_many_lines)]
// The corpus builds from constants that are known to be valid.
#![allow(clippy::expect_used)]

pub mod corpus;
pub mod golden;
pub mod reference;
pub mod registry;
pub mod run;
pub mod stats;
pub mod workload;
