//! Table tests on synthetic hosts. The host and model numbers are the ladder's measured MS02
//! figures (agents/newmodels2/ladder: XESTRATA-GATE.md, LADDER.md), numbers only.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use super::*;
use proptest::prelude::*;

const GIB: u64 = 1024;

fn gpu(index: u32, total: u64, free: u64, gen: u8, width: u8) -> GpuFacts {
    GpuFacts {
        index,
        vram_total_mib: total,
        vram_free_mib: free,
        pcie_gen: gen,
        pcie_width: width,
    }
}

fn engine(backend: Backend) -> EngineFacts {
    EngineFacts {
        build: "test-build".into(),
        backends: vec![backend, Backend::Cpu],
        flash_attn: true,
        fit: false,
        mtp: true,
    }
}

fn cpu24() -> CpuFacts {
    CpuFacts {
        cores: 24,
        threads: 24,
        avx2: true,
        ..CpuFacts::default()
    }
}

fn host(gpus: Vec<GpuFacts>) -> HardwareFacts {
    HardwareFacts {
        gpus,
        ram_total_mib: 62 * GIB,
        ram_free_mib: 37 * GIB,
        cpu: cpu24(),
        engine: engine(Backend::Vulkan),
    }
}

/// MS02 as job 0422ae saw it: GPU0 10.0 GiB free of 15.9 (production loaded), Gen4 x16;
/// GPU1 15.1 GiB free, Gen4 x4 (6.9 GB/s measured against GPU0's 26.4).
fn ms02() -> HardwareFacts {
    host(vec![
        gpu(0, 16282, 10240, 4, 16),
        gpu(1, 16282, 15462, 4, 4),
    ])
}

fn one_big_gpu() -> HardwareFacts {
    let mut h = host(vec![gpu(0, 24 * GIB, 24000, 4, 16)]);
    h.engine = engine(Backend::Cuda);
    h
}

fn hybrid(file_bytes: u64, layers: u32, emb: u64, heads: u32, kv: u32) -> ModelFacts {
    ModelFacts {
        arch: "test-hybrid".into(),
        quant: "Q8_0".into(),
        file_bytes,
        context_length: 262144,
        embedding_length: emb,
        block_count: layers,
        head_count: heads,
        head_count_kv: kv,
        key_length: 256,
        value_length: 256,
        full_attention_interval: 4,
        nextn_predict_layers: 1,
        ..ModelFacts::default()
    }
}

/// Ladder row 7: 9B hybrid-attention model, 8-bit, 12.97 GB, one MTP layer.
fn dense_9b() -> ModelFacts {
    hybrid(12_970_000_000, 32, 4096, 16, 4)
}

/// Ladder row 15: 27B dense hybrid-attention model, 4-bit, 17.66 GB.
fn dense_27b_q4() -> ModelFacts {
    hybrid(17_660_000_000, 64, 5120, 24, 4)
}

/// Ladder row 15: the same 27B model, 6-bit, 25.30 GB.
fn dense_27b_q6() -> ModelFacts {
    hybrid(25_300_000_000, 64, 5120, 24, 4)
}

/// Ladder row 17: 35B mixture-of-experts model (3B active), 4-bit, 22.36 GB, 256 experts.
fn moe_35b() -> ModelFacts {
    ModelFacts {
        arch: "test-hybrid-moe".into(),
        expert_count: 256,
        expert_used_count: 8,
        ..hybrid(22_360_000_000, 40, 2048, 16, 2)
    }
}

/// A small plain-attention model without MTP tensors (ladder row 1 size: 1.7B, 8-bit, 1.85 GB).
fn small_no_mtp(native: u64) -> ModelFacts {
    ModelFacts {
        arch: "test-plain".into(),
        quant: "Q8_0".into(),
        file_bytes: 1_850_000_000,
        context_length: native,
        embedding_length: 2048,
        block_count: 16,
        head_count: 32,
        head_count_kv: 8,
        ..ModelFacts::default()
    }
}

fn has_pair(args: &[String], k: &str, v: &str) -> bool {
    args.windows(2).any(|w| w[0] == k && w[1] == v)
}

fn why(b: &Baseline, knob: &str) -> String {
    b.reason(knob).map(|r| r.why.clone()).unwrap_or_default()
}

#[test]
fn single_big_gpu_takes_the_whole_model() {
    let b = baseline(&one_big_gpu(), &dense_9b(), None);
    assert!(b.fits, "{b:?}");
    assert_eq!(b.offload, Offload::Full { n_gpu_layers: 33 });
    assert_eq!(b.split, Split::Single { main_gpu: 0 });
    assert!(b.kv_on_gpu && b.flash_attn);
    assert!(b.ctx >= USEFUL_CTX && b.ctx <= 262144);
    assert_eq!(b.mtp, Some(Mtp { draft_n_max: 3 }));
    assert_eq!((b.batch, b.ubatch), (2048, 512));
    assert_eq!((b.threads, b.threads_batch), (4, 8));
    assert!(b.estimate.gpu_mib <= b.estimate.gpu_usable_mib);
    let a = b.args();
    assert!(has_pair(&a, "-ngl", "33"));
    assert!(has_pair(&a, "--split-mode", "none"));
    assert!(has_pair(&a, "--spec-type", "draft-mtp"));
    assert!(has_pair(&a, "-fa", "on"));
    for knob in [
        "offload",
        "kv",
        "batch",
        "flash-attn",
        "mtp",
        "ctx",
        "threads",
    ] {
        assert!(!why(&b, knob).is_empty(), "no reason for {knob}");
    }
}

#[test]
fn two_gpus_split_a_model_one_cannot_hold() {
    let mut h = host(vec![
        gpu(0, 16282, 16000, 4, 16),
        gpu(1, 16282, 16000, 4, 16),
    ]);
    h.engine = engine(Backend::Cuda);
    let b = baseline(&h, &dense_27b_q6(), None);
    assert!(b.fits, "{b:?}");
    assert_eq!(b.offload, Offload::Full { n_gpu_layers: 65 });
    let Split::Layer {
        main_gpu,
        tensor_split,
    } = &b.split
    else {
        panic!("{:?}", b.split)
    };
    assert_eq!(*main_gpu, 0);
    assert!(tensor_split.iter().all(|&t| t > 0));
    assert!(b.ctx >= USEFUL_CTX);
    assert!(has_pair(&b.args(), "--split-mode", "layer"));
}

#[test]
fn cpu_only_host_runs_in_ram() {
    let b = baseline(&host(vec![]), &dense_9b(), None);
    assert!(b.fits, "{b:?}");
    assert_eq!(b.offload, Offload::Cpu);
    assert_eq!(b.split, Split::None);
    assert!(!b.kv_on_gpu);
    assert_eq!(b.ctx, USEFUL_CTX);
    assert_eq!((b.threads, b.threads_batch), (24, 24));
    assert_eq!((b.batch, b.ubatch), (512, 512));
    let a = b.args();
    assert!(has_pair(&a, "-ngl", "0"));
    assert!(!a.iter().any(|x| x == "--no-kv-offload"));
}

#[test]
fn gpus_without_a_gpu_backend_are_cpu_only() {
    let mut h = one_big_gpu();
    h.engine.backends = vec![Backend::Cpu];
    let b = baseline(&h, &dense_9b(), None);
    assert_eq!(b.offload, Offload::Cpu);
    assert!(b.reasons.iter().any(|r| r.why.contains("no GPU backend")));
}

#[test]
fn small_vram_moe_moves_experts_to_ram() {
    let mut h = host(vec![gpu(0, 8 * GIB, 7800, 4, 16)]);
    h.ram_free_mib = 48 * GIB;
    let b = baseline(&h, &moe_35b(), None);
    assert!(b.fits, "{b:?}");
    let Offload::Experts {
        n_gpu_layers,
        n_cpu_moe,
    } = b.offload
    else {
        panic!("{:?}", b.offload)
    };
    assert_eq!(n_gpu_layers, 41);
    assert!((1..=40).contains(&n_cpu_moe));
    assert!(b.kv_on_gpu);
    assert_eq!((b.threads, b.threads_batch), (8, 16));
    assert!(why(&b, "offload").contains("256 experts"));
    assert!(
        b.estimate.gpu_mib <= b.estimate.gpu_usable_mib + 1.0,
        "{:?}",
        b.estimate
    );
    assert!(b.estimate.ram_mib <= b.estimate.ram_usable_mib);
    let a = b.args();
    assert!(has_pair(&a, "--n-cpu-moe", &n_cpu_moe.to_string()));
    assert!(!a.iter().any(|x| x == "--fit"));

    // An engine with --fit is handed the placement to refine.
    h.engine.fit = true;
    let f = baseline(&h, &moe_35b(), None);
    assert_eq!(f.fit_target_mib, Some(1024));
    let a = f.args();
    assert!(has_pair(&a, "--fit", "on") && has_pair(&a, "-ngl", "auto"));
    assert!(!a.iter().any(|x| x == "--n-cpu-moe"));
}

#[test]
fn small_vram_dense_offloads_layers() {
    let mut h = host(vec![gpu(0, 8 * GIB, 7800, 4, 16)]);
    h.ram_free_mib = 48 * GIB;
    let b = baseline(&h, &dense_27b_q4(), None);
    assert!(b.fits, "{b:?}");
    let Offload::Partial { n_gpu_layers } = b.offload else {
        panic!("{:?}", b.offload)
    };
    assert!(n_gpu_layers > 0 && n_gpu_layers < 64);
}

#[test]
fn pcie_x4_link_is_penalised_in_a_split() {
    // MS02: the 27B Q4 holds on neither card alone, so both are used; main GPU is the x16 one.
    let b = baseline(&ms02(), &dense_27b_q4(), None);
    assert!(b.fits, "{b:?}");
    let Split::Layer { main_gpu, .. } = &b.split else {
        panic!("{:?}", b.split)
    };
    assert_eq!(*main_gpu, 0);
    assert!(why(&b, "offload").contains("slow link penalised"));
    assert!(why(&b, "offload").contains("GPU1 Gen4 x4"));

    // Two fast cards and a larger x4 card: the x4 card stays out while the fast ones suffice.
    let h = host(vec![
        gpu(0, 16282, 16000, 4, 16),
        gpu(1, 16282, 16000, 4, 16),
        gpu(2, 24 * GIB, 24000, 4, 4),
    ]);
    let b = baseline(&h, &dense_27b_q6(), None);
    assert!(b.fits, "{b:?}");
    let Split::Layer { tensor_split, .. } = &b.split else {
        panic!("{:?}", b.split)
    };
    assert_eq!(tensor_split[2], 0);
    assert!(tensor_split[0] > 0 && tensor_split[1] > 0);
    assert!(why(&b, "offload").contains("GPU2 Gen4 x4"));

    // Same three cards, all on x16: the big card alone holds the model.
    let h = host(vec![
        gpu(0, 16282, 16000, 4, 16),
        gpu(1, 16282, 16000, 4, 16),
        gpu(2, 32 * GIB, 32000, 4, 16),
    ]);
    let b = baseline(&h, &dense_27b_q6(), None);
    assert_eq!(b.split, Split::Single { main_gpu: 2 });
}

#[test]
fn model_without_mtp_gets_no_draft() {
    let b = baseline(&one_big_gpu(), &small_no_mtp(131072), None);
    assert_eq!(b.mtp, None);
    assert!(why(&b, "mtp").contains("no MTP"));
    assert!(!b.args().iter().any(|x| x.starts_with("--spec")));

    let mut h = one_big_gpu();
    h.engine.mtp = false;
    let b = baseline(&h, &dense_9b(), None);
    assert_eq!(b.mtp, None);
    assert!(why(&b, "mtp").contains("no MTP drafting"));
}

#[test]
fn native_context_below_the_hardware_fit_caps_it() {
    let b = baseline(&one_big_gpu(), &small_no_mtp(8192), None);
    assert!(b.fits);
    assert_eq!(b.ctx, 8192);
    assert!(why(&b, "ctx").contains("capped by native context 8192"));
}

#[test]
fn card_context_hints_shape_the_context() {
    // Lesson 2: the quality steps need the card's max output; the context must hold it.
    let card = CardContextHints {
        max_output_tokens: Some(81920),
        ..CardContextHints::default()
    };
    let b = baseline(&one_big_gpu(), &dense_9b(), Some(&card));
    assert!(b.ctx >= 81920 + PROMPT_ROOM, "{}", b.ctx);
    assert!(b.card_output_fits);

    let card = CardContextHints {
        context_tokens: Some(131072),
        ..CardContextHints::default()
    };
    let b = baseline(&one_big_gpu(), &dense_9b(), Some(&card));
    assert!(b.ctx <= 131072);

    // Output longer than any context: flagged, not hidden.
    let card = CardContextHints {
        max_output_tokens: Some(1_000_000),
        min_context_tokens: Some(2_000_000),
        ..CardContextHints::default()
    };
    let b = baseline(&one_big_gpu(), &dense_9b(), Some(&card));
    assert!(!b.card_output_fits);
    assert!(why(&b, "ctx").contains("cut short"));
    assert!(why(&b, "ctx").contains("under the card's minimum context"));
}

#[test]
fn ms02_small_model_fits_one_card() {
    let b = baseline(&ms02(), &dense_9b(), None);
    assert!(b.fits, "{b:?}");
    assert!(matches!(b.split, Split::Single { .. }));
    assert!(why(&b, "offload").contains("no split"));
}

#[test]
fn full_gpu_with_no_free_memory_is_left_out() {
    let b = baseline(&host(vec![gpu(0, 16282, 0, 4, 16)]), &dense_9b(), None);
    assert_eq!(b.offload, Offload::Cpu);
    assert!(b.reasons.iter().any(|r| r.value == "GPU0 left out"));
}

#[test]
fn fails_closed_on_bad_input() {
    let ok_h = one_big_gpu();
    let ok_m = dense_9b();
    let mut cases: Vec<(HardwareFacts, ModelFacts)> = Vec::new();
    let mut h = ok_h.clone();
    h.cpu.cores = 0;
    cases.push((h, ok_m.clone()));
    let mut h = ok_h.clone();
    h.gpus[0].vram_total_mib = u64::MAX;
    cases.push((h, ok_m.clone()));
    let mut h = ok_h.clone();
    h.gpus[0].index = 3;
    cases.push((h, ok_m.clone()));
    let mut h = ok_h.clone();
    h.ram_total_mib = 0;
    cases.push((h, ok_m.clone()));
    let mut h = ok_h.clone();
    h.gpus = vec![gpu(0, 1, 1, 4, 16); MAX_GPUS + 1];
    cases.push((h, ok_m.clone()));
    let mut m = ok_m.clone();
    m.block_count = 0;
    cases.push((ok_h.clone(), m));
    let mut m = ok_m.clone();
    m.file_bytes = 0;
    cases.push((ok_h.clone(), m));
    let mut m = ok_m.clone();
    m.context_length = u64::MAX;
    cases.push((ok_h.clone(), m));
    let mut m = ok_m.clone();
    m.arch = "x".repeat(MAX_LABEL_BYTES + 1);
    cases.push((ok_h.clone(), m));
    let mut m = ok_m.clone();
    m.head_count_kv = u32::MAX;
    cases.push((ok_h.clone(), m));
    for (h, m) in cases {
        let b = baseline(&h, &m, None);
        assert!(!b.fits && b.fallback.is_some(), "{b:?}");
        assert_eq!(b.offload, Offload::Cpu);
        assert_eq!(b.ctx, MIN_CTX);
        assert!(!b.flash_attn && b.mtp.is_none());
        assert!(has_pair(&b.args(), "-ngl", "0"));
    }
    let card = CardContextHints {
        context_tokens: Some(u64::MAX),
        ..CardContextHints::default()
    };
    assert!(!baseline(&ok_h, &ok_m, Some(&card)).fits);
}

#[test]
fn model_larger_than_the_machine_fails_closed() {
    // 75.8 GB (the two-shard IQ3 build) on one 16 GiB card and 16 GiB of RAM.
    let mut h = host(vec![gpu(0, 16282, 16000, 4, 16)]);
    h.ram_total_mib = 16 * GIB;
    h.ram_free_mib = 14 * GIB;
    let mut m = moe_35b();
    m.file_bytes = 75_800_000_000;
    let b = baseline(&h, &m, None);
    assert!(!b.fits);
    assert!(b.fallback.unwrap().contains("RAM"));
    // CPU only, too small.
    let mut h = host(vec![]);
    h.ram_total_mib = 8 * GIB;
    h.ram_free_mib = 6 * GIB;
    assert!(!baseline(&h, &dense_9b(), None).fits);
}

#[test]
fn header_without_kv_shape_keeps_the_smallest_context() {
    let mut m = small_no_mtp(131072);
    m.head_count = 0;
    m.embedding_length = 0;
    let b = baseline(&one_big_gpu(), &m, None);
    assert!(b.fits);
    assert_eq!(b.ctx, MIN_CTX);
    assert!(why(&b, "ctx").contains("KV size is unknown"));
}

#[test]
fn no_flash_attention_keeps_f16_kv() {
    let mut h = host(vec![gpu(0, 8 * GIB, 7800, 4, 16)]);
    h.engine.flash_attn = false;
    let b = baseline(&h, &dense_9b(), None);
    assert_eq!(b.kv_type, KvType::F16);
    assert!(has_pair(&b.args(), "-fa", "off"));
}

#[test]
fn same_input_same_output() {
    let card = CardContextHints {
        max_output_tokens: Some(32768),
        ..CardContextHints::default()
    };
    for (h, m) in [
        (ms02(), moe_35b()),
        (one_big_gpu(), dense_9b()),
        (host(vec![]), dense_9b()),
    ] {
        assert_eq!(baseline(&h, &m, Some(&card)), baseline(&h, &m, Some(&card)));
    }
}

/// noevia#3074: when no GPU tier reaches the useful context but the weights fit in under half of
/// GPU memory, the GPU+RAM path uses `gpu_total - weights` for KV instead of capping KV at half
/// the GPU memory, so baseline context is not undersized.
#[test]
fn gpu_ram_path_uses_full_kv_room_when_weights_fit_on_gpu() {
    // One 24 GiB card: usable = 24576 - 1474 = 23102 MiB, gpu_total = 23102 - 768 = 22334 MiB.
    // Half of gpu_total is 11167 MiB; with ~3 GiB weights, gpu_total - weights is ~19262 MiB.
    let h = host(vec![gpu(0, 24 * GIB, 24 * GIB, 4, 16)]);
    // Large-KV, small-weights model: 128 layers, 32 KV heads, head_dim 128 -> ~1.0625 MiB/token q8_0.
    // At 32768 (useful), q8_0 KV is 34816 MiB (> 19266 MiB, so all-GPU tier does not match).
    // At 16384, q8_0 KV is 17408 MiB: exceeds gpu_total / 2 (11169 MiB), fits gpu_total - weights
    // (19266 MiB). Under the old half-GPU cap this dropped to 8192.
    let m = ModelFacts {
        arch: "llama".into(),
        file_bytes: 3 * (1u64 << 30),
        block_count: 128,
        context_length: 65536,
        embedding_length: 4096,
        head_count: 32,
        head_count_kv: 32,
        ..ModelFacts::default()
    };
    let b = baseline(&h, &m, None);
    assert!(b.fits, "{b:?}");
    assert_eq!(b.offload, Offload::Full { n_gpu_layers: 129 });
    assert!(b.kv_on_gpu, "{b:?}");
    assert_eq!(
        b.ctx, 16384,
        "should use gpu_total - weights, not gpu_total / 2: {b:?}"
    );
    let gpu_total = b.estimate.gpu_usable_mib - COMPUTE_GPU_MIB;
    assert!(
        b.estimate.kv_mib > gpu_total / 2.0,
        "KV should exceed half of GPU memory when weights fit: {:?}",
        b.estimate
    );
    assert!(
        b.estimate.gpu_mib <= b.estimate.gpu_usable_mib + 0.01,
        "must not overshoot usable GPU memory: {:?}",
        b.estimate
    );
    assert!(
        why(&b, "kv").contains("left after weights"),
        "unexpected kv reason: {}",
        why(&b, "kv")
    );
    assert_eq!(
        b.reason("offload").map(|r| r.value.as_str()),
        Some("all 129 layers on GPU")
    );
}

/// noevia#3074: when weights do not fit beside KV on GPU and must spill to RAM, the half-GPU KV
/// cap and offload placement stay unchanged.
#[test]
fn gpu_ram_path_keeps_half_gpu_cap_when_weights_spill_to_ram() {
    // 16 GiB card + 32 GiB dense model -> partial offload to RAM.
    let h = host(vec![gpu(0, 16 * GIB, 16 * GIB, 4, 16)]);
    let mut m = dense_9b();
    m.file_bytes = 32 * (1u64 << 30);
    let b = baseline(&h, &m, None);
    assert!(b.fits, "{b:?}");
    assert!(
        matches!(b.offload, Offload::Partial { n_gpu_layers } if n_gpu_layers > 0 && n_gpu_layers < m.block_count),
        "expected partial offload: {:?}",
        b.offload
    );
    assert!(b.kv_on_gpu);
    let gpu_total = b.estimate.gpu_usable_mib - COMPUTE_GPU_MIB;
    assert!(
        b.estimate.kv_mib <= gpu_total / 2.0 + 0.01,
        "KV must remain capped at half GPU memory when weights spill: {:?}",
        b.estimate
    );
    assert!(why(&b, "kv").contains("half the GPU memory"));
    assert!(
        b.reason("offload")
            .is_some_and(|r| !r.value.contains("Partial {")),
        "offload reason value should not be Debug format: {:?}",
        b.reason("offload")
    );
}

const SAMPLING_FLAGS: [&str; 8] = [
    "--temp",
    "--top-k",
    "--top-p",
    "--min-p",
    "--repeat-penalty",
    "--presence-penalty",
    "--samplers",
    "--seed",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Any values, including zero and absurd ones: no panic, a sane answer, no sampling flags
    /// (those belong in the engine's native request fields, never in the baseline).
    #[test]
    fn never_panics(
        gpus in prop::collection::vec((any::<u64>(), any::<u64>(), 0u8..9, 0u8..40), 0..4),
        ram in (any::<u64>(), any::<u64>()),
        cores in prop_oneof![Just(0u32), 1u32..256, Just(u32::MAX)],
        file in prop_oneof![Just(0u64), 1u64..(200u64 << 30), Just(u64::MAX)],
        layers in prop_oneof![Just(0u32), 1u32..200, Just(u32::MAX)],
        ctx in prop_oneof![Just(0u64), 1u64..2_000_000, Just(u64::MAX)],
        heads in (0u32..128, 0u32..64, 0u64..1024),
        experts in (0u32..512, 0u32..16, 0u32..4),
        fai in 0u32..8,
        out in prop::option::of(any::<u64>()),
        flags in (any::<bool>(), any::<bool>(), any::<bool>()),
    ) {
        let hw = HardwareFacts {
            gpus: gpus
                .iter()
                .enumerate()
                .map(|(i, &(t, f, g, w))| gpu(i as u32, t % (MAX_VRAM_MIB * 2), f % (MAX_VRAM_MIB * 2), g, w))
                .collect(),
            ram_total_mib: ram.0 % (1 << 30),
            ram_free_mib: ram.1 % (1 << 30),
            cpu: CpuFacts { cores, threads: cores, ..CpuFacts::default() },
            engine: EngineFacts {
                build: String::new(),
                backends: vec![Backend::Vulkan],
                flash_attn: flags.0,
                fit: flags.1,
                mtp: flags.2,
            },
        };
        let m = ModelFacts {
            file_bytes: file,
            block_count: layers,
            context_length: ctx,
            head_count: heads.0,
            head_count_kv: heads.1,
            embedding_length: heads.2 * 64,
            expert_count: experts.0,
            expert_used_count: experts.1,
            nextn_predict_layers: experts.2,
            full_attention_interval: fai,
            ..ModelFacts::default()
        };
        let card = CardContextHints { max_output_tokens: out, ..CardContextHints::default() };
        let b = baseline(&hw, &m, Some(&card));
        prop_assert!(b.ctx >= 1 && b.ctx <= MAX_CONTEXT);
        prop_assert!(b.threads >= 1 && b.threads_batch >= 1);
        prop_assert_eq!(b.fits, b.fallback.is_none());
        if b.fits {
            prop_assert!(b.estimate.ram_mib <= b.estimate.ram_usable_mib + 1.0);
        }
        let a = b.args();
        prop_assert!(!a.is_empty());
        prop_assert!(!a.iter().any(|x| SAMPLING_FLAGS.contains(&x.as_str())));
    }
}
