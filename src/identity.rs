//! Module: hex_toolkit::identity
//! Purpose: Issue nonreusable registry identities and stable Rust error domains.

use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_OWNER_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct OwnerId(u64);

impl OwnerId {
    pub fn new() -> Self {
        let previous = NEXT_OWNER_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .expect("registry identity space exhausted");
        Self(previous + 1)
    }

}








