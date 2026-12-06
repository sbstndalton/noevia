//! Synthetic GGUF headers for the projector-fit tests (noevia#3551): neutral names, headers only.
#![allow(dead_code)]

fn s(t: &str) -> Vec<u8> {
    let mut o = (t.len() as u64).to_le_bytes().to_vec();
    o.extend_from_slice(t.as_bytes());
    o
}

fn kv_str(k: &str, v: &str) -> Vec<u8> {
    let mut o = s(k);
    o.extend(8u32.to_le_bytes());
    o.extend(s(v));
    o
}

fn kv_u32(k: &str, v: u32) -> Vec<u8> {
    let mut o = s(k);
    o.extend(4u32.to_le_bytes());
    o.extend(v.to_le_bytes());
    o
}

fn file(kvs: &[Vec<u8>], infos: &[Vec<u8>]) -> Vec<u8> {
    let mut o = b"GGUF".to_vec();
    o.extend(3u32.to_le_bytes());
    o.extend((infos.len() as u64).to_le_bytes());
    o.extend((kvs.len() as u64).to_le_bytes());
    kvs.iter().for_each(|k| o.extend(k));
    infos.iter().for_each(|i| o.extend(i));
    o
}

/// A text model that takes `embd` values per token.
pub fn text(embd: u32) -> Vec<u8> {
    file(
        &[
            kv_str("general.architecture", "qa-arch"),
            kv_u32("qa-arch.embedding_length", embd),
        ],
        &[],
    )
}

/// An `mlp` projector that produces `out` values per token (`mm.2.weight` is `[in, out]`).
pub fn projector(out: u64) -> Vec<u8> {
    let mut info = s("mm.2.weight");
    info.extend(2u32.to_le_bytes());
    info.extend(64u64.to_le_bytes());
    info.extend(out.to_le_bytes());
    info.extend(0u32.to_le_bytes());
    info.extend(0u64.to_le_bytes());
    file(
        &[
            kv_str("general.architecture", "clip"),
            kv_str("clip.projector_type", "mlp"),
        ],
        &[info],
    )
}
