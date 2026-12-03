//! noevia-rs#884 (comment 7377115161): `image_gen` takes only `image` models and `design_3d` only
//! `3d` ones, matching noevia-web#294 `SLOT_MODEL_KINDS`. Kinds come from server metadata only.
#![allow(clippy::unwrap_used)]

use provider_slots::Slot;

#[test]
fn image_gen_takes_only_image_and_design_3d_only_3d() {
    let image = Slot::ImageGen.needs();
    let three_d = Slot::Design3d.needs();
    assert!(image.accepts("image"));
    assert!(!image.accepts("3d"));
    assert!(three_d.accepts("3d"));
    assert!(!three_d.accepts("image"));
    for other in [
        "chat",
        "vision",
        "embedding",
        "reranker",
        "decision",
        "drafter",
        "",
    ] {
        assert!(!image.accepts(other), "{other}");
        assert!(!three_d.accepts(other), "{other}");
    }
}
