export CARGO_TARGET_DIR=/cache/target/brain-wire
cargo test --locked -p noevia-server --no-run 2>&1 | grep -E "^error|-->|Finished" | head -30
echo CHK rc=${PIPESTATUS[0]}
