//! The knobs the search moves and the moves it may make.

use hw_baseline::{Baseline, KvType, Mtp, Offload};
use serde::{Deserialize, Serialize};

/// ubatch values the search may try, ascending.
pub const UBATCH_LADDER: [u32; 7] = [64, 128, 256, 512, 1024, 2048, 4096];
/// batch values the search may try, ascending.
pub const BATCH_LADDER: [u32; 6] = [256, 512, 1024, 2048, 4096, 8192];
/// MTP draft depths the MTP step and the search may try, ascending; 0 is drafting off.
pub const MTP_LADDER: [u32; 7] = [0, 1, 2, 3, 4, 6, 8];
/// Largest batch / ubatch a journal record may carry.
pub const MAX_BATCH: u32 = 65_536;
/// Largest layer count a journal record may carry (hw-baseline's `MAX_LAYERS`).
pub const MAX_LAYERS: u32 = hw_baseline::MAX_LAYERS;
/// Largest MTP draft depth a journal record may carry.
pub const MAX_MTP_DRAFT: u32 = 64;

/// KV cache element type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Kv {
    #[serde(rename = "f16")]
    F16,
    #[serde(rename = "q8_0")]
    Q8_0,
}

impl From<KvType> for Kv {
    fn from(k: KvType) -> Kv {
        match k {
            KvType::F16 => Kv::F16,
            KvType::Q8_0 => Kv::Q8_0,
        }
    }
}

impl From<Kv> for KvType {
    fn from(k: Kv) -> KvType {
        match k {
            Kv::F16 => KvType::F16,
            Kv::Q8_0 => KvType::Q8_0,
        }
    }
}

/// One point of the search: the values of every knob the loop may move. Everything else the
/// engine is launched with (context, GPU split, threads, flash attention) stays the baseline's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Knobs {
    pub batch: u32,
    pub ubatch: u32,
    pub kv_type: Kv,
    /// Layers on the GPU(s) (`-ngl`); 0 on a CPU baseline.
    pub n_gpu_layers: u32,
    /// Layers whose experts stay in RAM (`--n-cpu-moe`); 0 unless the baseline offloads experts.
    pub n_cpu_moe: u32,
    /// MTP draft depth (`--spec-draft-n-max`); 0 is drafting off.
    pub mtp_draft: u32,
}

impl Knobs {
    /// The baseline's own knob values: where the loop starts.
    pub fn of(base: &Baseline) -> Knobs {
        let (n_gpu_layers, n_cpu_moe) = match base.offload {
            Offload::Cpu => (0, 0),
            Offload::Full { n_gpu_layers } | Offload::Partial { n_gpu_layers } => (n_gpu_layers, 0),
            Offload::Experts {
                n_gpu_layers,
                n_cpu_moe,
            } => (n_gpu_layers, n_cpu_moe),
        };
        Knobs {
            batch: base.batch,
            ubatch: base.ubatch,
            kv_type: base.kv_type.into(),
            n_gpu_layers,
            n_cpu_moe,
            mtp_draft: base.mtp.as_ref().map_or(0, |m| m.draft_n_max),
        }
    }

    /// The baseline with these knob values. The kind of offload never changes (a partial offload
    /// stays partial, experts stay experts); only its count moves. MTP is only ever switched on
    /// for a baseline that has a head.
    pub fn apply(&self, base: &Baseline) -> Baseline {
        let mut b = base.clone();
        b.batch = self.batch;
        b.ubatch = self.ubatch;
        b.kv_type = self.kv_type.into();
        b.offload = match base.offload {
            Offload::Cpu => Offload::Cpu,
            Offload::Full { n_gpu_layers } => Offload::Full { n_gpu_layers },
            Offload::Partial { .. } => Offload::Partial {
                n_gpu_layers: self.n_gpu_layers,
            },
            Offload::Experts { n_gpu_layers, .. } => Offload::Experts {
                n_gpu_layers,
                n_cpu_moe: self.n_cpu_moe,
            },
        };
        b.mtp = match (&base.mtp, self.mtp_draft) {
            (Some(_), d) if d > 0 => Some(Mtp { draft_n_max: d }),
            _ => None,
        };
        b
    }

    /// The engine flags for these knob values on that baseline (fixed argv items, no shell, never
    /// sampling flags: [`Baseline::args`]).
    pub fn args(&self, base: &Baseline) -> Vec<String> {
        self.apply(base).args()
    }

    /// Whether every value is within its bound (journal records are checked with this).
    pub fn valid(&self) -> bool {
        (1..=MAX_BATCH).contains(&self.batch)
            && (1..=self.batch).contains(&self.ubatch)
            && self.n_gpu_layers <= MAX_LAYERS
            && self.n_cpu_moe <= MAX_LAYERS
            && self.mtp_draft <= MAX_MTP_DRAFT
    }
}

/// A knob of the coordinate search, in the order the search visits them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Ubatch,
    Batch,
    Kv,
    Offload,
    MtpDraft,
}

impl Knob {
    pub const ORDER: [Knob; 5] = [
        Knob::Ubatch,
        Knob::Batch,
        Knob::Kv,
        Knob::Offload,
        Knob::MtpDraft,
    ];
}

/// Which offload count the search may move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffloadMove {
    /// None: CPU only, everything already on the GPU(s), or the engine's `--fit` places the model.
    Fixed,
    /// `-ngl`, between 1 and `max` in steps of `step`.
    Layers { max: u32, step: u32 },
    /// `--n-cpu-moe`, between 0 and `max` in steps of `step`.
    Experts { max: u32, step: u32 },
}

/// The moves a baseline allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub offload: OffloadMove,
    /// q8_0 KV needs flash attention.
    pub kv_q8: bool,
    /// The baseline has an MTP head.
    pub mtp: bool,
}

fn above(ladder: &[u32], cur: u32) -> Option<u32> {
    ladder.iter().copied().find(|v| *v > cur)
}

fn below(ladder: &[u32], cur: u32) -> Option<u32> {
    ladder.iter().rev().copied().find(|v| *v < cur)
}

impl Space {
    /// `max_gpu_layers` is the most layers `-ngl` can take for this model (block count plus the
    /// output layer); it bounds the partial-offload move.
    pub fn of(base: &Baseline, max_gpu_layers: u32) -> Space {
        let max_gpu_layers = max_gpu_layers.min(MAX_LAYERS);
        let step = |n: u32| (n / 16).max(1);
        let offload = match (&base.offload, base.fit_target_mib) {
            (_, Some(_)) | (Offload::Cpu, _) | (Offload::Full { .. }, _) => OffloadMove::Fixed,
            (Offload::Partial { n_gpu_layers }, None) => {
                let max = max_gpu_layers.max(*n_gpu_layers);
                OffloadMove::Layers {
                    max,
                    step: step(max),
                }
            }
            (Offload::Experts { n_gpu_layers, .. }, None) => OffloadMove::Experts {
                max: *n_gpu_layers,
                step: step(*n_gpu_layers),
            },
        };
        Space {
            offload,
            kv_q8: base.flash_attn,
            mtp: base.mtp.is_some(),
        }
    }

    /// The neighbour of `k` one move along `knob`; `up` is the direction that is expected to be
    /// faster or heavier (larger batch, more layers on the GPU, deeper draft, more compact KV).
    /// `None` at the end of a ladder or when the baseline does not allow the move.
    pub fn step(&self, k: &Knobs, knob: Knob, up: bool) -> Option<Knobs> {
        let mut n = *k;
        match knob {
            Knob::Ubatch => {
                n.ubatch = if up {
                    above(&UBATCH_LADDER, k.ubatch)?
                } else {
                    below(&UBATCH_LADDER, k.ubatch)?
                };
                // batch is never below ubatch
                n.batch = n.batch.max(n.ubatch);
            }
            Knob::Batch => {
                n.batch = if up {
                    above(&BATCH_LADDER, k.batch)?
                } else {
                    below(&BATCH_LADDER, k.batch)?
                };
                if n.batch < n.ubatch {
                    return None;
                }
            }
            Knob::Kv => {
                n.kv_type = match (k.kv_type, up) {
                    (Kv::F16, true) if self.kv_q8 => Kv::Q8_0,
                    (Kv::Q8_0, false) => Kv::F16,
                    _ => return None,
                };
            }
            Knob::Offload => match self.offload {
                OffloadMove::Fixed => return None,
                OffloadMove::Layers { max, step } => {
                    n.n_gpu_layers = if up {
                        k.n_gpu_layers.saturating_add(step).min(max)
                    } else {
                        k.n_gpu_layers.saturating_sub(step).max(1)
                    };
                }
                OffloadMove::Experts { max, step } => {
                    // up = more on the GPU = fewer layers' experts in RAM
                    n.n_cpu_moe = if up {
                        k.n_cpu_moe.saturating_sub(step)
                    } else {
                        k.n_cpu_moe.saturating_add(step).min(max)
                    };
                }
            },
            Knob::MtpDraft => {
                if !self.mtp {
                    return None;
                }
                n.mtp_draft = if up {
                    above(&MTP_LADDER, k.mtp_draft)?
                } else {
                    below(&MTP_LADDER, k.mtp_draft)?
                };
            }
        }
        (n != *k && n.valid()).then_some(n)
    }
}
