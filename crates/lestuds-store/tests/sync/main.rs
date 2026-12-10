//! Sync bookkeeping: the outbox, the JSON contract, applying remote records and convergence
//! of two stores through a fake relay.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::assert_is_empty
)]

mod apply;
mod converge;
mod json;
mod outbox;
mod regress;
mod regress_outbox;
mod support;
