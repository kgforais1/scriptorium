//! One page's cached slot in a book index.

use super::hits::PageEntry;
use super::stamp::Stamp;

/// One page's cached state.
#[derive(Debug, Default)]
pub(super) struct PageSlot {
    /// The stamp observed when the slot was filled; `None` when the last read failed.
    pub stamp: Option<Stamp>,
    /// What the slot holds.
    pub state: PageState,
    /// True after a read error; forces a retry even with no stamp.
    pub failed: bool,
}

impl PageSlot {
    /// A slot that has not been scanned.
    pub(super) fn unscanned() -> Self {
        Self::default()
    }

    /// A processed page with no published text.
    pub(super) fn empty(stamp: Stamp) -> Self {
        Self {
            stamp: Some(stamp),
            state: PageState::Empty,
            failed: false,
        }
    }

    /// A processed page whose file is invalid.
    pub(super) fn invalid(stamp: Stamp) -> Self {
        Self {
            stamp: Some(stamp),
            state: PageState::Invalid,
            failed: false,
        }
    }

    /// The boundary page: larger than the read cap.
    pub(super) fn too_large(stamp: Stamp) -> Self {
        Self {
            stamp: Some(stamp),
            state: PageState::TooLarge,
            failed: false,
        }
    }

    /// The boundary page: over the book budget.
    pub(super) fn over_budget(stamp: Stamp) -> Self {
        Self {
            stamp: Some(stamp),
            state: PageState::OverBudget,
            failed: false,
        }
    }

    /// A page whose read failed; retried next query.
    pub(super) fn failed(stamp: Stamp) -> Self {
        Self {
            stamp: Some(stamp),
            state: PageState::Unscanned,
            failed: true,
        }
    }

    /// An indexed page.
    pub(super) fn indexed(stamp: Stamp, entry: PageEntry) -> Self {
        Self {
            stamp: Some(stamp),
            state: PageState::Indexed(Box::new(entry)),
            failed: false,
        }
    }
}

/// What one slot holds.
#[derive(Debug, Default)]
pub(super) enum PageState {
    /// Not scanned, or a failed read.
    #[default]
    Unscanned,
    /// Read, but no published text (or no file).
    Empty,
    /// Cached invalid file.
    Invalid,
    /// Boundary page over the read cap.
    TooLarge,
    /// Boundary page over the book budget.
    OverBudget,
    /// Indexed text.
    Indexed(Box<PageEntry>),
}

/// Whether a page read must stop the scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadOutcome {
    /// Continue with the next page.
    Continue,
    /// This page is the boundary; later pages are excluded.
    Boundary,
}
