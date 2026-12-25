//! Entry presentation epoch tracking.
use super::Entry;

impl Entry {
    pub(crate) fn presentation_epoch(&self) -> u64 { self.inner.presentation_epoch.get() }

    pub(super) fn advance_presentation_epoch(&self) {
        let epoch = &self.inner.presentation_epoch;
        epoch.set(epoch.get().wrapping_add(1));
    }
}
