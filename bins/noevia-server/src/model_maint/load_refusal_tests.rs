//! Hand-worked answers for [`super`] (core llamacpp-manager.cjs `overBudget`, budget-watch-pending.cjs).
use super::*;

#[test]
fn the_switch_is_exactly_rust() {
    assert!(selected(Some("rust")));
    for v in [None, Some(""), Some("RUST"), Some(" rust"), Some("1"), Some("on")] {
        assert!(!selected(v), "{v:?}");
    }
}
