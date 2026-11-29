#!/usr/bin/env bash
set -euo pipefail
here="$(cd -- "$(dirname -- "$0")" && pwd)"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
passed=0; failed=0
check() { local name=$1 expected=$2; shift 2; local got rc=0
  got="$(timeout -k 2 5 "$@" 2>/dev/null)" || rc=$?
  if [ "$rc" = 0 ] && [ "$got" = "$expected" ]; then echo "ok - $name"; passed=$((passed+1))
  else echo "FAIL - $name: rc=$rc got=$got expected=$expected"; failed=$((failed+1)); fi
}
for script in "$here/assemble-release.sh" "$here/../../build/web-supervisor.sh"; do
  sed -n '/^auto_roles_core_owner() {/,/^}/p' "$script" > "$work/core.sh"
  printf '\nauto_roles_core_owner "$1"\n' >> "$work/core.sh"
  for mode in no-export evaluation getter proxy; do
    case "$mode" in
      no-export) printf '%s\n' 'module.exports = {};' ;;
      evaluation) printf '%s\n' 'while (true) {}' ;;
      getter) printf '%s\n' 'module.exports = {get RUST_AUTO_ROLES_WRITE_OWNED() {while (true) {}}};' ;;
      proxy) printf '%s\n' 'module.exports = new Proxy({}, {get() {while (true) {}}});' ;;
    esac > "$work/module.cjs"
    check "$(basename "$script") $mode is bounded and refused" invalid bash "$work/core.sh" "$work/module.cjs"
  done
done
sed -n '/^auto_roles_rs_owner() {/,/^}/p' "$here/assemble-release.sh" > "$work/rs.sh"
printf '\nauto_roles_rs_owner "$1"\n' >> "$work/rs.sh"
for mode in raw bytes raw-bytes nested-comment outside-string duplicate unknown concat attribute gated escaped-duplicate escaped-alone unicode continuation byte-constant cfg-test-mod cfg-any own-attribute nested-module crate-cfg crate-inner-attribute; do
  case "$mode" in
    raw) printf '%s\n' 'pub const FEATURES: &[&str] = &[r#"rust-auto-roles-write"#];' ;;
    bytes) printf '%s\n' 'pub const FEATURES: &[&str] = &[b"rust-auto-roles-write"];' ;;
    raw-bytes) printf '%s\n' 'pub const FEATURES: &[&str] = &[br#"rust-auto-roles-write"#];' ;;
    concat) printf '%s\n' 'pub const FEATURES: &[&str] = &[concat!("rust-auto-roles-write", "-v2")];' ;;
    attribute) printf '%s\n' 'pub const FEATURES: &[&str] = &[#[cfg(feature = "rust-auto-roles-write")] "unrelated"];' ;;
    gated) printf '%s\n' 'pub const FEATURES: &[&str] = &[#[cfg(feature = "enabled")] "rust-auto-roles-write"];' ;;
    escaped-duplicate) printf '%s\n' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write", "\x72ust-auto-roles-write"];' ;;
    escaped-alone) printf '%s\n' 'pub const FEATURES: &[&str] = &["\x72ust-auto-roles-write"];' ;;
    unicode) printf '%s\n' 'pub const FEATURES: &[&str] = &["\u{72}ust-auto-roles-write"];' ;;
    continuation) printf '%s\n' 'pub const FEATURES: &[&str] = &["rust-auto-roles-\' ' write"];' ;;
    byte-constant) printf '%s\n' 'const UNUSED: &[u8] = b"\xFF";' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write"];' ;;
    nested-comment) printf '%s\n' '/* outer /* "rust-auto-roles-write-v2" */ comment */' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write"];' ;;
    outside-string) printf '%s\n' 'const S: &str = r#"pub const FEATURES: &[&str] = &["rust-auto-roles-write-v2"];"#;' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write"];' ;;
    duplicate) printf '%s\n' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write", "rust-auto-roles-write"];' ;;
    unknown) printf '%s\n' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write-v2"];' ;;
    # #2816: the declaration must be the unconditional crate-root one, as discovery_rs_version requires.
    cfg-test-mod) printf '%s\n' '#[cfg(test)] mod t { pub const FEATURES: &[&str] = &["rust-auto-roles-write"]; }' ;;
    cfg-any) printf '%s\n' '#[cfg(any())] pub const FEATURES: &[&str] = &["rust-auto-roles-write"];' ;;
    own-attribute) printf '%s\n' '#[allow(dead_code)]' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write"];' ;;
    nested-module) printf '%s\n' 'mod m { pub const FEATURES: &[&str] = &["rust-auto-roles-write"]; }' ;;
    crate-cfg) printf '%s\n' '#![cfg(test)]' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write"];' ;;
    crate-inner-attribute) printf '%s\n' '#![forbid(unsafe_code)]' 'pub const FEATURES: &[&str] = &["rust-auto-roles-write"];' ;;
  esac > "$work/lib.rs"
  expected=rust; [[ "$mode" =~ ^(raw|bytes|raw-bytes|duplicate|unknown|concat|attribute|gated|escaped-duplicate|cfg-test-mod|cfg-any|own-attribute|nested-module|crate-cfg)$ ]] && expected=invalid
  check "Rust tokenizer $mode" "$expected" bash "$work/rs.sh" "$work/lib.rs"
done
# Shapes that never mention auto-roles belong to other guards (the maintenance lease guard
# reports its own byte/raw/concat/duplicate-array refusals); any auto-roles text stays strict.
for mode in other-bytes other-raw other-concat other-two-features split-concat split-bytes read-and-other-bytes read-and-other-raw read-and-other-concat split-concat-late; do
  case "$mode" in
    other-bytes) printf '%s\n' 'pub const FEATURES: &[&str] = &["start-id", b"noevia-maintenance-lease-authority/1"];' ;;
    other-raw) printf '%s\n' 'pub const FEATURES: &[&str] = &["start-id", r#"noevia-maintenance-lease-authority/1"#];' ;;
    other-concat) printf '%s\n' 'pub const FEATURES: &[&str] = &["start-id", concat!("noevia-maintenance-lease-", "authority/1")];' ;;
    other-two-features) printf '%s\n' 'pub const FEATURES: &[&str] = &["start-id"];' 'pub const FEATURES: &[&str] = &["noevia-maintenance-lease-authority/1"];' ;;
    split-concat) printf '%s\n' 'pub const FEATURES: &[&str] = &[concat!("rust-auto-roles-", "write")];' ;;
    split-bytes) printf '%s\n' 'pub const FEATURES: &[&str] = &["start-id", b"rust-auto-roles-"];' ;;
    # #2428: the read capability alone is not the write marker; a lease marker in another shape is the lease guard's to refuse.
    read-and-other-bytes) printf '%s\n' 'pub const FEATURES: &[&str] = &["rust-auto-roles", b"noevia-maintenance-lease-authority/1"];' ;;
    read-and-other-raw) printf '%s\n' 'pub const FEATURES: &[&str] = &["rust-auto-roles", r#"noevia-maintenance-lease-authority/1"#];' ;;
    read-and-other-concat) printf '%s\n' 'pub const FEATURES: &[&str] = &["rust-auto-roles", concat!("noevia-maintenance-lease-", "authority/1")];' ;;
    # No literal names auto-roles here, so the tokenizer has nothing to prove; the pairing check below refuses it.
    split-concat-late) printf '%s\n' 'pub const FEATURES: &[&str] = &[concat!("rust-auto-", "roles-write")];' ;;
  esac > "$work/lib.rs"
  expected=none; [[ "$mode" =~ ^split-(concat|bytes)$ ]] && expected=invalid
  check "Rust tokenizer $mode" "$expected" bash "$work/rs.sh" "$work/lib.rs"
done
# Exercise the production pairing condition with a decoded capability and no Core bridge.
mkdir -p "$work/pair/core/server" "$work/pair/rs/bins/noevia-server/src"
printf '%s\n' 'pub const FEATURES: &[&str] = &["\x72ust-auto-roles-write"];' > "$work/pair/rs/bins/noevia-server/src/lib.rs"
{
  printf '%s\n' 'die() { printf refused; exit 0; }' 'tree=$1'
  sed -n '/^auto_roles_core_owner() {/,/^}/p' "$here/assemble-release.sh"
  sed -n '/^auto_roles_rs_owner() {/,/^}/p' "$here/assemble-release.sh"
  sed -n '/^auto_roles_write_owner=.*auto_roles_core_owner/,/Core and Rust must move together/p' "$here/assemble-release.sh"
  printf '%s\n' 'printf accepted'
} > "$work/pair.sh"
check "escaped capability refuses a Core lacking the bridge" refused bash "$work/pair.sh" "$work/pair"
# #2428: a split marker beside a Core that owns the writer is refused by the pairing check itself
# ("must move together"), not by the tokenizer.
printf '%s\n' "module.exports = { RUST_AUTO_ROLES_WRITE_OWNED: 'rust-auto-roles-write' };" > "$work/pair/core/server/rust-auto-roles-write.cjs"
printf '%s\n' 'pub const FEATURES: &[&str] = &[concat!("rust-auto-", "roles-write")];' > "$work/pair/rs/bins/noevia-server/src/lib.rs"
check "a split marker beside a Core with the writer is refused by the pairing guard" refused bash "$work/pair.sh" "$work/pair"
# Pass the actual Rust lib.rs when validating the paired source artifact.
if [ -n "${1:-}" ]; then check "real Rust FEATURES" rust bash "$work/rs.sh" "$1"; fi
printf 'passed %s, failed %s\n' "$passed" "$failed"
[ "$failed" = 0 ]
