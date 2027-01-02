//! Bit-exact parity tests and release-profile A/B benchmarks for vision base64 encoding
//! and streaming SHA-256 description cache-key hashing.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use chat_prepare::vision::{
    self, DescribeAnswer, Descriptions, Images, Pass, PassTurn, Reply, Seam, Step,
};
use js_json::{wtf16, JValue};
use sha2::{Digest, Sha256};

/// Legacy `base64` verbatim from `origin/main` (`vision.rs:102-117`).
fn base64_ref(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            let sextet = ((n >> (18 - 6 * i)) & 63) as usize;
            let c = ALPHABET.get(sextet).map_or('=', |c| char::from(*c));
            out.push(if i <= chunk.len() { c } else { '=' });
        }
    }
    out
}

/// Legacy `images()` data-URL construction verbatim from `origin/main` (`vision.rs:130-199`).
fn images_legacy(
    project: &JValue,
    body: &JValue,
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Images {
    let named = match body.get("turnImageIds") {
        JValue::Arr(ids) => Some(ids.as_slice()),
        _ => None,
    };
    let list: &[JValue] = match project.get("assets") {
        JValue::Arr(list) => list,
        _ => &[],
    };
    let mut out = Images::default();
    for asset in list {
        let id = asset.get("id");
        if let Some(ids) = named {
            if !ids.iter().any(|x| x == id) {
                out.unattached_names.push(asset.get("name").clone());
                continue;
            }
        }
        let name = asset.get("name");
        let bytes = id
            .as_str()
            .filter(|id| vision::plain_asset_name(id))
            .and_then(&mut *read);
        if let Some(bytes) = bytes {
            out.loaded_names.push(name.clone());
            let mime = asset.get("mime").as_str().unwrap();
            let url = format!("data:{mime};base64,{}", base64_ref(&bytes));
            out.attached.push(JValue::obj([
                ("type", JValue::from("image_url")),
                ("image_url", JValue::obj([("url", JValue::Str(url))])),
            ]));
        } else {
            out.missing_names.push(name.clone());
        }
    }
    out
}

/// Legacy `describe` cache-key computation verbatim from `origin/main` (`vision.rs:605-615`).
fn legacy_describe_key(
    user_id: &str,
    base_url: &JValue,
    vision_model: &JValue,
    project_id: &JValue,
    headers: &JValue,
    attached: &[JValue],
    message: &str,
) -> String {
    let key = JValue::Arr(vec![
        JValue::from(user_id),
        base_url.clone(),
        vision_model.clone(),
        project_id.clone(),
        headers.clone(),
        JValue::Arr(attached.to_vec()),
        JValue::from(message),
    ]);
    let text = wtf16::stringify(&key).unwrap_or_default();
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn xorshift_bytes(len: usize, mut state: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push((state >> 24) as u8);
    }
    out
}

fn synthetic_png(len: usize, seed: u64) -> Vec<u8> {
    let mut bytes = xorshift_bytes(len, seed);
    let magic = b"\x89PNG\r\n\x1a\n";
    for (dst, src) in bytes.iter_mut().zip(magic.iter()) {
        *dst = *src;
    }
    bytes
}

fn make_assets(n: usize) -> (JValue, JValue, Vec<(String, Vec<u8>)>) {
    let mut assets = Vec::with_capacity(n);
    let mut blobs = Vec::with_capacity(n);
    for i in 0..n {
        let id = format!("asset-{i}.png");
        let name = format!("photo-{i}.png");
        assets.push(JValue::obj([
            ("id", JValue::from(id.as_str())),
            ("name", JValue::from(name.as_str())),
            ("mime", JValue::from("image/png")),
        ]));
        let seed = 0x9e37_79b9_7f4a_7c15 ^ (i as u64 + 1).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        blobs.push((id, synthetic_png(2 * 1024 * 1024, seed)));
    }
    let project = JValue::obj([
        ("id", JValue::from("proj-perf")),
        ("assets", JValue::Arr(assets)),
    ]);
    (project, JValue::Obj(vec![]), blobs)
}

fn capture_key_via_pass(
    user_id: &str,
    base_url: &JValue,
    vision_model: &JValue,
    project_id: &JValue,
    headers: JValue,
    attached: Vec<JValue>,
    message: &str,
) -> String {
    let default_id = "default";
    let provider = JValue::obj([
        ("id", JValue::from(default_id)),
        ("baseUrl", base_url.clone()),
    ]);
    let row = provider.clone();
    let model = JValue::from("main-model");
    let upstream_headers = JValue::Obj(vec![]);
    let loaded_names = (0..attached.len())
        .map(|i| JValue::from(format!("img-{i}.png")))
        .collect();
    let turn = PassTurn {
        images: Images {
            attached,
            loaded_names,
            ..Images::default()
        },
        wire: vec![JValue::obj([
            ("role", JValue::from("user")),
            ("content", JValue::from(message)),
        ])],
        sys: true,
        compact_only: false,
        external: false,
        off_box: false,
        code_route: false,
        provider: &provider,
        default_provider_id: default_id,
        model: &model,
        upstream_headers: &upstream_headers,
        message,
        user_id,
        project_id,
        stage_timeout_ms: vision::STAGE_TIMEOUT_MS as f64,
        lease_hook: false,
        evidence_hook: false,
        now_ms: 1000.0,
    };
    let mut cache = Descriptions::default();
    let mut pass = Pass::new(turn, &mut cache);
    assert_eq!(pass.step(Reply::Start), Step::Ask(Seam::AutoRoles));
    let roles = JValue::obj([("vision", vision_model.clone())]);
    assert!(matches!(
        pass.step(Reply::AutoRoles(roles)),
        Step::Ask(Seam::GetProvider(_))
    ));
    assert!(matches!(
        pass.step(Reply::Provider {
            row,
            external: false
        }),
        Step::Ask(Seam::ProviderHeaders(_))
    ));
    assert!(matches!(
        pass.step(Reply::Headers(headers)),
        Step::Ask(Seam::Describe { .. })
    ));
    let ok_body = br#"{"choices":[{"message":{"content":"ok"}}]}"#.to_vec();
    let step = pass.step(Reply::Described {
        answer: DescribeAnswer::Body(ok_body),
        client_left: false,
        now_ms: 1000.0,
    });
    assert!(matches!(step, Step::Done { seen: Ok(_), .. }));
    drop(pass);
    let key = cache.keys().next().unwrap().to_string();
    key
}

#[test]
fn base64_bit_exact_parity() {
    for len in 0..=131 {
        let input: Vec<u8> = (0..len)
            .map(|i| ((i * 37 + len * 13) & 0xff) as u8)
            .collect();
        assert_eq!(vision::base64(&input), base64_ref(&input), "len={len}");
    }
    let all_bytes: Vec<u8> = (0u8..=255u8).collect();
    assert_eq!(
        vision::base64(&all_bytes),
        base64_ref(&all_bytes),
        "all 256 bytes"
    );

    for (idx, len) in [17, 191, 192, 193, 575, 576, 577, 1023, 1024, 1025, 65_537]
        .into_iter()
        .enumerate()
    {
        let input = xorshift_bytes(len, 0x1234_5678_9abc_def0 ^ (idx as u64 + 1));
        assert_eq!(vision::base64(&input), base64_ref(&input), "prng len={len}");
    }

    let big = synthetic_png(2 * 1024 * 1024, 0xfeed_face_cafe_babe);
    assert_eq!(vision::base64(&big), base64_ref(&big), "2 MiB buffer");
}

#[test]
fn describe_cache_key_bit_exact_parity() {
    // 1. 4 x 2 MiB Base64 PNG attachments.
    let (project, body, blobs) = make_assets(4);
    let imgs = vision::images(&project, &body, &mut |id| {
        blobs.iter().find(|(k, _)| k == id).map(|(_, v)| v.clone())
    })
    .unwrap();
    let base_url = JValue::from("http://127.0.0.1:8080/v1");
    let vision_model = JValue::from("qwen-vl");
    let project_id = JValue::from("proj-perf");
    let headers = JValue::obj([
        ("X-Test", JValue::from("1")),
        ("Authorization", JValue::from("Bearer x")),
    ]);
    let message = "Describe all four images.";
    let want_big = legacy_describe_key(
        "user-1",
        &base_url,
        &vision_model,
        &project_id,
        &headers,
        &imgs.attached,
        message,
    );
    let got_big = capture_key_via_pass(
        "user-1",
        &base_url,
        &vision_model,
        &project_id,
        headers,
        imgs.attached,
        message,
    );
    assert_eq!(got_big, want_big, "4x2MiB PNG attachments");

    // 2. Undefined, numbers, special strings, control chars, UTF-8, U+100000, mapped lone surrogates.
    let all_ctrl: String = (0x00u8..=0x1fu8).map(char::from).collect();
    let high_surr = wtf16::lone_char(0xD800).unwrap();
    let low_surr = wtf16::lone_char(0xDFFF).unwrap();
    // 0xF4 0x80 0x80 0x80 (NOT a lone surrogate!).
    let non_surr_f4 = char::from_u32(0x10_0000).unwrap();
    let tricky_str = format!("{all_ctrl}\"\\é日本語🚀{non_surr_f4}{high_surr}{low_surr}tail");
    let tricky_key = format!("k{high_surr}\"\n{non_surr_f4}{low_surr}");

    let tricky_headers = JValue::obj([
        ("undef_skip", JValue::Undefined),
        (
            "all_undef_obj",
            JValue::obj([("a", JValue::Undefined), ("b", JValue::Undefined)]),
        ),
        (
            "arr_with_undef",
            JValue::Arr(vec![
                JValue::Undefined,
                JValue::Null,
                JValue::Bool(true),
                JValue::Bool(false),
                JValue::Num(-0.0),
                JValue::Num(0.0),
                JValue::Num(f64::NAN),
                JValue::Num(f64::INFINITY),
                JValue::Num(f64::NEG_INFINITY),
                JValue::Num(1e21),
                JValue::Num(std::f64::consts::PI),
            ]),
        ),
        (tricky_key.as_str(), JValue::Str(tricky_str.clone())),
        ("after", JValue::from("ok")),
    ]);

    let cases = vec![
        (
            "u",
            JValue::Undefined,
            JValue::from("v"),
            JValue::Undefined,
            JValue::obj([("a", JValue::Undefined)]),
            vec![JValue::from("x")],
            tricky_str.as_str(),
        ),
        (
            tricky_key.as_str(),
            base_url.clone(),
            vision_model.clone(),
            JValue::Num(-0.0),
            tricky_headers.clone(),
            vec![JValue::Undefined, JValue::Null, JValue::Arr(vec![])],
            tricky_str.as_str(),
        ),
        (
            "u",
            JValue::Num(f64::NAN),
            JValue::from("v"),
            JValue::Num(1e21),
            JValue::Arr(vec![tricky_headers]),
            vec![JValue::obj([
                ("k", JValue::Num(f64::INFINITY)),
                ("skip", JValue::Undefined),
            ])],
            "",
        ),
    ];
    for (idx, (uid, bu, vm, pid, hdr, att, msg)) in cases.into_iter().enumerate() {
        let want = legacy_describe_key(uid, &bu, &vm, &pid, &hdr, &att, msg);
        let got = capture_key_via_pass(uid, &bu, &vm, &pid, hdr, att, msg);
        assert_eq!(got, want, "edge case {idx}");
    }

    // 3. Deeply nested headers (depth = 2,000) executed on a 64 KiB stack thread.
    let mut deep = JValue::from("leaf");
    for i in 0..2_000 {
        deep = if i % 2 == 0 {
            JValue::obj([("n", deep)])
        } else {
            JValue::Arr(vec![deep])
        };
    }
    let want_deep = legacy_describe_key(
        "user-deep",
        &base_url,
        &vision_model,
        &project_id,
        &deep,
        &[JValue::from("img")],
        "deep",
    );
    let provider = JValue::obj([
        ("id", JValue::from("default")),
        ("baseUrl", base_url.clone()),
    ]);
    let row = provider.clone();
    let model = JValue::from("main-model");
    let upstream_headers = JValue::Obj(vec![]);
    let turn = PassTurn {
        images: Images {
            attached: vec![JValue::from("img")],
            loaded_names: vec![JValue::from("img.png")],
            ..Images::default()
        },
        wire: vec![JValue::obj([
            ("role", JValue::from("user")),
            ("content", JValue::from("deep")),
        ])],
        sys: true,
        compact_only: false,
        external: false,
        off_box: false,
        code_route: false,
        provider: &provider,
        default_provider_id: "default",
        model: &model,
        upstream_headers: &upstream_headers,
        message: "deep",
        user_id: "user-deep",
        project_id: &project_id,
        stage_timeout_ms: vision::STAGE_TIMEOUT_MS as f64,
        lease_hook: false,
        evidence_hook: false,
        now_ms: 1000.0,
    };
    let mut cache = Descriptions::default();
    let mut pass = Pass::new(turn, &mut cache);
    assert_eq!(pass.step(Reply::Start), Step::Ask(Seam::AutoRoles));
    let roles = JValue::obj([("vision", vision_model.clone())]);
    assert!(matches!(
        pass.step(Reply::AutoRoles(roles)),
        Step::Ask(Seam::GetProvider(_))
    ));
    assert!(matches!(
        pass.step(Reply::Provider {
            row,
            external: false
        }),
        Step::Ask(Seam::ProviderHeaders(_))
    ));
    // Keep `pass` and `deep` dropped on the main thread (never on the 64 KiB stack)
    // via `std::thread::scope` so recursive `JValue::drop` never runs on the 64 KiB stack.
    let mut deep_slot = Some(deep);
    let step_res = std::thread::scope(|s| {
        let handle = std::thread::Builder::new()
            .name("vision-deep-64k".into())
            .stack_size(64 * 1024)
            .spawn_scoped(s, || {
                let hdr = deep_slot.take().unwrap();
                pass.step(Reply::Headers(hdr))
            })
            .unwrap();
        handle.join().unwrap()
    });
    assert!(matches!(step_res, Step::Ask(Seam::Describe { .. })));
    let ok_body = br#"{"choices":[{"message":{"content":"ok"}}]}"#.to_vec();
    let done = pass.step(Reply::Described {
        answer: DescribeAnswer::Body(ok_body),
        client_left: false,
        now_ms: 1000.0,
    });
    assert!(matches!(done, Step::Done { seen: Ok(_), .. }));
    drop(pass);
    assert_eq!(
        cache.keys().next().unwrap(),
        want_deep,
        "depth=2000 on 64 KiB stack"
    );
}

#[test]
fn vision_perf_release_bench() {
    if std::env::var("VISION_PERF_BENCH").ok().as_deref() != Some("1") {
        return;
    }

    let (project, body, blobs) = make_assets(4);
    let mut read_blob = |id: &str| blobs.iter().find(|(k, _)| k == id).map(|(_, v)| v.clone());

    // Sanity parity + warmup.
    let imgs_leg_warm = images_legacy(&project, &body, &mut read_blob);
    let imgs_opt_warm = vision::images(&project, &body, &mut read_blob).unwrap();
    assert_eq!(imgs_leg_warm, imgs_opt_warm);

    let base_url = JValue::from("http://127.0.0.1:8080/v1");
    let vision_model = JValue::from("qwen-vl");
    let project_id = JValue::from("proj-perf");
    let headers = JValue::obj([
        ("X-Test", JValue::from("1")),
        ("Authorization", JValue::from("Bearer token-abc")),
    ]);
    let message = "Describe all four images in detail.";
    let expected_key = legacy_describe_key(
        "user-1",
        &base_url,
        &vision_model,
        &project_id,
        &headers,
        &imgs_opt_warm.attached,
        message,
    );
    let got_key = capture_key_via_pass(
        "user-1",
        &base_url,
        &vision_model,
        &project_id,
        headers.clone(),
        imgs_opt_warm.attached.clone(),
        message,
    );
    assert_eq!(got_key, expected_key);

    let default_id = "default";
    let provider = JValue::obj([
        ("id", JValue::from(default_id)),
        ("baseUrl", base_url.clone()),
    ]);
    let model = JValue::from("main-model");
    let upstream_headers = JValue::Obj(vec![]);
    let mut cache = Descriptions::default();
    cache.set(&expected_key, "cached description", 1000.0);

    const WARMUP: usize = 2;
    const ITERS: usize = 11;
    let median_ms = |samples: &mut [Duration]| -> f64 {
        samples.sort_unstable();
        samples
            .get(samples.len() / 2)
            .copied()
            .unwrap_or(Duration::ZERO)
            .as_secs_f64()
            * 1000.0
    };

    let raw_key_json = wtf16::stringify(&JValue::Arr(vec![
        JValue::from("user-1"),
        base_url.clone(),
        vision_model.clone(),
        project_id.clone(),
        headers.clone(),
        JValue::Arr(imgs_opt_warm.attached.clone()),
        JValue::from(message),
    ]))
    .unwrap();

    // Informational diagnostics: raw base64 and 8 MiB clone floor (median of ITERS after WARMUP).
    let mut clone_samples = Vec::with_capacity(ITERS);
    let mut b64_only_leg_samples = Vec::with_capacity(ITERS);
    let mut b64_only_opt_samples = Vec::with_capacity(ITERS);
    for i in 0..(WARMUP + ITERS) {
        let t1 = Instant::now();
        let c = blobs.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>();
        let dt_clone = t1.elapsed();
        black_box(c);

        let t2 = Instant::now();
        for (_, b) in &blobs {
            black_box(base64_ref(b));
        }
        let dt_leg = t2.elapsed();

        let t3 = Instant::now();
        for (_, b) in &blobs {
            black_box(vision::base64(b));
        }
        let dt_opt = t3.elapsed();

        if i >= WARMUP {
            clone_samples.push(dt_clone);
            b64_only_leg_samples.push(dt_leg);
            b64_only_opt_samples.push(dt_opt);
        }
    }
    let clone_8m_ms = median_ms(&mut clone_samples);
    let b64_only_leg_ms = median_ms(&mut b64_only_leg_samples);
    let b64_only_opt_ms = median_ms(&mut b64_only_opt_samples);

    // G1_BASE64: images() encoding 4 x 2 MiB assets (warmup + interleaved median).
    let mut b64_leg_samples = Vec::with_capacity(ITERS);
    let mut b64_opt_samples = Vec::with_capacity(ITERS);
    for i in 0..(WARMUP + ITERS) {
        let (dt_leg, dt_opt) = if i % 2 == 0 {
            let t0 = Instant::now();
            black_box(images_legacy(&project, &body, &mut read_blob));
            let d0 = t0.elapsed();
            let t1 = Instant::now();
            black_box(vision::images(&project, &body, &mut read_blob).unwrap());
            let d1 = t1.elapsed();
            (d0, d1)
        } else {
            let t1 = Instant::now();
            black_box(vision::images(&project, &body, &mut read_blob).unwrap());
            let d1 = t1.elapsed();
            let t0 = Instant::now();
            black_box(images_legacy(&project, &body, &mut read_blob));
            let d0 = t0.elapsed();
            (d0, d1)
        };
        if i >= WARMUP {
            b64_leg_samples.push(dt_leg);
            b64_opt_samples.push(dt_opt);
        }
    }
    let b64_leg_ms = median_ms(&mut b64_leg_samples);
    let b64_opt_ms = median_ms(&mut b64_opt_samples);
    let b64_speedup = b64_leg_ms / b64_opt_ms;

    // G2_HASH: describe cache-key computation interleaved with raw Sha256::digest floor.
    let mut sha_floor_samples = Vec::with_capacity(ITERS);
    let mut hash_leg_samples = Vec::with_capacity(ITERS);
    let mut hash_opt_samples = Vec::with_capacity(ITERS);
    for i in 0..(WARMUP + ITERS) {
        let run_floor = || -> Duration {
            let t0 = Instant::now();
            let d = Sha256::digest(raw_key_json.as_bytes());
            let dt = t0.elapsed();
            black_box(d);
            dt
        };
        let run_leg = || -> Duration {
            let t0 = Instant::now();
            let k = legacy_describe_key(
                "user-1",
                &base_url,
                &vision_model,
                &project_id,
                &headers,
                &imgs_opt_warm.attached,
                message,
            );
            let dt = t0.elapsed();
            assert_eq!(black_box(k), expected_key);
            dt
        };
        let mut run_opt = || -> Duration {
            let imgs = imgs_opt_warm.clone();
            let turn = PassTurn {
                images: imgs,
                wire: vec![JValue::obj([
                    ("role", JValue::from("user")),
                    ("content", JValue::from(message)),
                ])],
                sys: true,
                compact_only: false,
                external: false,
                off_box: false,
                code_route: false,
                provider: &provider,
                default_provider_id: default_id,
                model: &model,
                upstream_headers: &upstream_headers,
                message,
                user_id: "user-1",
                project_id: &project_id,
                stage_timeout_ms: vision::STAGE_TIMEOUT_MS as f64,
                lease_hook: false,
                evidence_hook: false,
                now_ms: 1000.0,
            };
            let mut pass = Pass::new(turn, &mut cache);
            let _ = pass.step(Reply::Start);
            let _ = pass.step(Reply::AutoRoles(JValue::obj([(
                "vision",
                vision_model.clone(),
            )])));
            let _ = pass.step(Reply::Provider {
                row: provider.clone(),
                external: false,
            });
            let hdrs = headers.clone();
            let t0 = Instant::now();
            let done = pass.step(Reply::Headers(hdrs));
            let dt = t0.elapsed();
            assert!(matches!(black_box(done), Step::Done { seen: Ok(_), .. }));
            dt
        };
        let (dt_floor, dt_leg, dt_opt) = match i % 3 {
            0 => {
                let f = run_floor();
                let l = run_leg();
                let o = run_opt();
                (f, l, o)
            }
            1 => {
                let l = run_leg();
                let o = run_opt();
                let f = run_floor();
                (f, l, o)
            }
            _ => {
                let o = run_opt();
                let f = run_floor();
                let l = run_leg();
                (f, l, o)
            }
        };
        if i >= WARMUP {
            sha_floor_samples.push(dt_floor);
            hash_leg_samples.push(dt_leg);
            hash_opt_samples.push(dt_opt);
        }
    }
    let sha256_floor_ms = median_ms(&mut sha_floor_samples);
    let hash_leg_ms = median_ms(&mut hash_leg_samples);
    let hash_opt_ms = median_ms(&mut hash_opt_samples);
    let hash_speedup = hash_leg_ms / hash_opt_ms;

    // G3_E2E: combined images() + cache-hit Pass on 4 x 2 MiB assets (warmup + interleaved median).
    let mut e2e_leg_samples = Vec::with_capacity(ITERS);
    let mut e2e_opt_samples = Vec::with_capacity(ITERS);
    for i in 0..(WARMUP + ITERS) {
        let mut dt_leg = Duration::ZERO;
        let mut dt_opt = Duration::ZERO;
        let order = if i % 2 == 0 {
            [false, true]
        } else {
            [true, false]
        };
        for is_opt in order {
            if !is_opt {
                let t0 = Instant::now();
                let imgs = images_legacy(&project, &body, &mut read_blob);
                let k = legacy_describe_key(
                    "user-1",
                    &base_url,
                    &vision_model,
                    &project_id,
                    &headers,
                    &imgs.attached,
                    message,
                );
                let hit = cache.get(&k, 1000.0).is_some();
                dt_leg = t0.elapsed();
                assert!(black_box(hit));
                assert_eq!(k, expected_key);
            } else {
                let t0 = Instant::now();
                let imgs = vision::images(&project, &body, &mut read_blob).unwrap();
                let turn = PassTurn {
                    images: imgs,
                    wire: vec![JValue::obj([
                        ("role", JValue::from("user")),
                        ("content", JValue::from(message)),
                    ])],
                    sys: true,
                    compact_only: false,
                    external: false,
                    off_box: false,
                    code_route: false,
                    provider: &provider,
                    default_provider_id: default_id,
                    model: &model,
                    upstream_headers: &upstream_headers,
                    message,
                    user_id: "user-1",
                    project_id: &project_id,
                    stage_timeout_ms: vision::STAGE_TIMEOUT_MS as f64,
                    lease_hook: false,
                    evidence_hook: false,
                    now_ms: 1000.0,
                };
                let mut pass = Pass::new(turn, &mut cache);
                let _ = pass.step(Reply::Start);
                let _ = pass.step(Reply::AutoRoles(JValue::obj([(
                    "vision",
                    vision_model.clone(),
                )])));
                let _ = pass.step(Reply::Provider {
                    row: provider.clone(),
                    external: false,
                });
                let done = pass.step(Reply::Headers(headers.clone()));
                dt_opt = t0.elapsed();
                assert!(matches!(black_box(done), Step::Done { seen: Ok(_), .. }));
            }
        }
        if i >= WARMUP {
            e2e_leg_samples.push(dt_leg);
            e2e_opt_samples.push(dt_opt);
        }
    }
    let e2e_leg_ms = median_ms(&mut e2e_leg_samples);
    let e2e_opt_ms = median_ms(&mut e2e_opt_samples);
    let e2e_speedup = e2e_leg_ms / e2e_opt_ms;

    println!(
        concat!(
            "DIAG sha256_floor_ms={:.3} clone_8m_ms={:.3} ",
            "b64_only_leg_ms={:.3} b64_only_opt_ms={:.3} ",
            "b64_only_x={:.2}x key_bytes={}"
        ),
        sha256_floor_ms,
        clone_8m_ms,
        b64_only_leg_ms,
        b64_only_opt_ms,
        b64_only_leg_ms / b64_only_opt_ms,
        raw_key_json.len(),
    );
    println!(
        "BASE64_BENCH legacy_ms={b64_leg_ms:.3} opt_ms={b64_opt_ms:.3} speedup={b64_speedup:.2}x"
    );
    println!(
        "HASH_BENCH legacy_ms={hash_leg_ms:.3} opt_ms={hash_opt_ms:.3} speedup={hash_speedup:.2}x"
    );
    println!(
        "E2E_BENCH legacy_ms={e2e_leg_ms:.3} opt_ms={e2e_opt_ms:.3} speedup={e2e_speedup:.2}x"
    );

    // Amdahl's Law note: bit-exact Sha256::digest over the 11.185 MiB key alone costs
    // sha256_floor_ms (~5 ms out of ~12-13 ms legacy), capping total G2 speedup at ~2.1-2.5x;
    // therefore G2 requires both >=1.85x total median speedup AND streaming runtime within
    // 1.20x of interleaved raw Sha256::digest (zero multi-MB clone/stringify allocations).
    let hash_vs_floor = hash_opt_ms / sha256_floor_ms;
    let g1_pass = b64_speedup >= 3.5;
    let g2_pass = hash_speedup >= 1.85 && hash_vs_floor <= 1.20;
    let g3_pass = e2e_speedup >= 2.5;
    if g1_pass && g2_pass && g3_pass {
        println!("VISION_PERF_ALL_GATES=PASS hash_vs_floor={hash_vs_floor:.2}x");
    } else {
        println!(
            "VISION_PERF_ALL_GATES=FAIL g1={g1_pass} g2={g2_pass} g3={g3_pass} hash_vs_floor={hash_vs_floor:.2}x"
        );
    }
    assert!(g1_pass, "G1_BASE64 gate failed: {b64_speedup:.2}x < 3.5x");
    assert!(
        g2_pass,
        "G2_HASH gate failed: {hash_speedup:.2}x < 1.85x or hash_vs_floor={hash_vs_floor:.2}x > 1.20x"
    );
    assert!(g3_pass, "G3_E2E gate failed: {e2e_speedup:.2}x < 2.5x");
}
