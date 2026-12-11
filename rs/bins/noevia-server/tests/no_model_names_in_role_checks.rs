//! Owner order 2026-12-01: the system-one model is whatever model has the system routing role; no
//! model or model-file name is keyed in the role checks. This test reads the role-check sources
//! (Rust and core's Node twins) and refuses a model-family name outside their test modules. The
//! only allowed `laya` is the persisted legacy role value, spelled once per module as
//! `LEGACY_SYSTEM_ROUTING_ROLE` (or core's `LEGACY_SYSTEM_ROUTING_ROLES`).
#![allow(clippy::unwrap_used, clippy::panic)]

const SOURCES: [(&str, &str); 8] = [
    ("model_kind.rs", include_str!("../src/model_kind.rs")),
    (
        "role-engine lib.rs",
        include_str!("../../../crates/role-engine/src/lib.rs"),
    ),
    (
        "chat-prepare roles.rs",
        include_str!("../../../crates/chat-prepare/src/roles.rs"),
    ),
    (
        "model-manager section_writes/mod.rs",
        include_str!("../../noevia-model-manager/src/section_writes/mod.rs"),
    ),
    (
        "model-manager section_autoconfig/files.rs",
        include_str!("../../noevia-model-manager/src/section_autoconfig/files.rs"),
    ),
    (
        "model-manager sections/role.rs",
        include_str!("../../noevia-model-manager/src/sections/role.rs"),
    ),
    (
        "core model-system.cjs",
        include_str!("../../../../core/server/model-system.cjs"),
    ),
    (
        "core chat-model-kind.cjs",
        include_str!("../../../../core/server/chat-model-kind.cjs"),
    ),
];

/// Model families whose names must not decide anything here (lower case).
const NAMES: [&str; 16] = [
    "laya",
    "qwen",
    "gemma",
    "llama-",
    "llama3",
    "mistral",
    "phi-",
    "kev-",
    "deepseek",
    "granite",
    "smollm",
    "bonsai",
    "inkling",
    "ornith",
    "flash-next",
    "gpt-oss",
];

/// The source without its `#[cfg(test)]` module (Rust) and without comments.
fn code_lines(src: &str) -> Vec<String> {
    let body = src.split("#[cfg(test)]").next().unwrap_or(src);
    body.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//") && !l.starts_with('*') && !l.starts_with("/*"))
        .map(|l| l.split(" //").next().unwrap_or(l).to_ascii_lowercase())
        .collect()
}

/// A line that spells the persisted legacy role value (the constant, or core's list of them) and does
/// not match a NAME against it: a prefix or case-folding match on the constant would be a name rule again.
fn is_legacy_role_use(line: &str) -> bool {
    const NAME_MATCHES: [&str; 8] = [
        "starts_with",
        "strip_prefix",
        "eq_ignore_ascii_case",
        "startswith",
        "regexp",
        ".test(",
        "to_ascii_lowercase",
        "contains(&name",
    ];
    line.contains("legacy_system_routing_role") && !NAME_MATCHES.iter().any(|m| line.contains(m))
}

#[test]
fn role_checks_name_no_model() {
    let mut found = Vec::new();
    for (file, src) in SOURCES {
        for line in code_lines(src) {
            if line.contains("legacy_system_routing_role") && !is_legacy_role_use(&line) {
                found.push(format!("{file}: the legacy role matched as a name: {line}"));
            }
            let legacy_role = is_legacy_role_use(&line);
            for name in NAMES {
                if line.contains(name) && !(name == "laya" && legacy_role) {
                    found.push(format!("{file}: {name}: {line}"));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "model names in role checks:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_guard_sees_a_name_rule() {
    let planted = "fn is_system(id: &str) -> bool { id.starts_with(\"laya\") }";
    assert!(code_lines(planted).iter().any(|l| l.contains("laya")));
    let prefix = "fn f(id: &str) -> bool { id.starts_with(LEGACY_SYSTEM_ROUTING_ROLE) }";
    assert!(code_lines(prefix)
        .iter()
        .any(|l| l.contains("legacy_system_routing_role") && !is_legacy_role_use(l)));
    let member = "LEGACY_SYSTEM_ROUTING_ROLES.contains(&role)";
    assert!(code_lines(member).iter().all(|l| is_legacy_role_use(l)));
    let ok = "const LEGACY_SYSTEM_ROUTING_ROLE: &str = \"laya\";";
    assert!(code_lines(ok)
        .iter()
        .all(|l| l.contains("legacy_system_routing_role")));
}
