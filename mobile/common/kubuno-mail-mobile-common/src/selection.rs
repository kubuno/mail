//! The selection of conversations in the list (long lists are acted on in bulk).

use crate::STATE;

/// Forget the selection (an action was taken on it, or the list changed under it).
pub(crate) fn clear() {
    STATE.with(|s| s.borrow_mut().selection.clear());
}
