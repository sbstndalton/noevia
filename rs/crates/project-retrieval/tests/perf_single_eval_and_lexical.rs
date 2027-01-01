use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use project_retrieval::hybrid::{
    is_identifier_token, query_terms, score_lexical, tokenize_filename, tokenize_with_limit, Doc,
    LexicalHit, BM25_B, BM25_K1, MAX_DOC_CHARS, MAX_DOC_TOKENS, MAX_QUERY_CHARS,
};
use rusqlite::Connection;

struct CountingAlloc;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn count_allocs<T, F: FnOnce() -> T>(f: F) -> (T, usize, f64) {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);
    let t0 = Instant::now();
    let out = f();
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    COUNTING.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    (out, allocs, ms)
}

fn normalize_ws_lower_baseline(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = true;
    for ch in text.chars().take(max_chars) {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn contains_whole_phrase_baseline(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut offset = 0usize;
    while let Some(rest) = haystack.get(offset..) {
        let Some(rel) = rest.find(needle) else {
            return false;
        };
        let start = offset + rel;
        let end = start + needle.len();
        let before_ok = haystack
            .get(..start)
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = haystack
            .get(end..)
            .and_then(|s| s.chars().next())
            .is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        let step = rest
            .get(rel..)
            .and_then(|s| s.chars().next())
            .map_or(1, char::len_utf8);
        offset = start + step;
    }
    false
}

/// Exact pre-patch `score_lexical` retained inline for bit-exact parity & speedup checks.
fn score_lexical_baseline(query: &str, docs: &[Doc<'_>], limit: usize) -> Vec<LexicalHit> {
    if docs.is_empty() || limit == 0 {
        return Vec::new();
    }
    let q_terms = query_terms(query);
    if q_terms.is_empty() {
        return Vec::new();
    }
    let q_term_set: HashSet<&str> = q_terms.iter().map(String::as_str).collect();
    let q_ident_set: HashSet<&str> = q_terms
        .iter()
        .filter(|t| is_identifier_token(t))
        .map(String::as_str)
        .collect();
    let q_phrase = normalize_ws_lower_baseline(query, MAX_QUERY_CHARS);
    let phrase_active =
        q_terms.len() >= 2 && q_phrase.contains(' ') && q_phrase.chars().count() >= 4;

    let mut doc_stats: Vec<(usize, HashMap<String, usize>, HashSet<String>)> =
        Vec::with_capacity(docs.len());
    let mut total_dl: usize = 0;
    let mut df: HashMap<&str, usize> = HashMap::with_capacity(q_terms.len());

    for doc in docs {
        let body_tokens = tokenize_with_limit(doc.body, MAX_DOC_CHARS, MAX_DOC_TOKENS);
        let dl = body_tokens.len();
        total_dl = total_dl.saturating_add(dl);
        let mut tf_body: HashMap<String, usize> = HashMap::new();
        for tok in body_tokens {
            if q_term_set.contains(tok.as_str()) {
                *tf_body.entry(tok).or_insert(0) += 1;
            }
        }
        let file_hits: HashSet<String> = tokenize_filename(doc.file)
            .into_iter()
            .filter(|tok| q_term_set.contains(tok.as_str()))
            .collect();
        for qt in &q_terms {
            if tf_body.contains_key(qt.as_str()) || file_hits.contains(qt.as_str()) {
                *df.entry(qt.as_str()).or_insert(0) += 1;
            }
        }
        doc_stats.push((dl, tf_body, file_hits));
    }

    let n = docs.len() as f64;
    let avg_dl = (total_dl as f64 / n).max(1.0);
    let idf_by_term: Vec<f64> = q_terms
        .iter()
        .map(|qt| {
            let doc_freq = *df.get(qt.as_str()).unwrap_or(&0) as f64;
            ((n - doc_freq + 0.5) / (doc_freq + 0.5) + 1.0).ln()
        })
        .collect();

    let mut scored: Vec<LexicalHit> = Vec::new();
    for (doc, (dl, tf_body, file_hits)) in docs.iter().zip(doc_stats.iter()) {
        if tf_body.is_empty() && file_hits.is_empty() {
            continue;
        }
        let dl_f = *dl as f64;
        let denom_base = BM25_K1 * (1.0 - BM25_B + BM25_B * dl_f / avg_dl);
        let mut bm25_body = 0.0_f64;
        let mut file_boost = 0.0_f64;
        let mut ident_boost = 0.0_f64;
        let mut exact_ident = false;
        let mut matched_terms: usize = 0;

        for (qt, idf) in q_terms.iter().zip(idf_by_term.iter()) {
            let tf = *tf_body.get(qt.as_str()).unwrap_or(&0) as f64;
            let in_file = file_hits.contains(qt.as_str());
            let is_ident = q_ident_set.contains(qt.as_str());
            if tf > 0.0 || in_file {
                matched_terms += 1;
            }
            if tf > 0.0 {
                bm25_body += idf * ((tf * (BM25_K1 + 1.0)) / (tf + denom_base));
            }
            if in_file {
                file_boost += idf * if is_ident { 1.5 } else { 0.8 };
            }
            if is_ident && (tf > 0.0 || in_file) {
                ident_boost += 2.0 * idf;
                exact_ident = true;
            }
        }

        let exact_phrase = phrase_active
            && contains_whole_phrase_baseline(
                &normalize_ws_lower_baseline(doc.body, MAX_DOC_CHARS),
                &q_phrase,
            );
        let phrase_boost = if exact_phrase { 2.0 } else { 0.0 };

        let total = bm25_body + file_boost + ident_boost + phrase_boost;
        if total.is_finite() && total > 0.0 {
            scored.push(LexicalHit {
                id: doc.id,
                file: doc.file.to_owned(),
                body: doc.body.to_owned(),
                score: total,
                exact_ident: exact_ident || exact_phrase,
                multi_term: matched_terms >= 2,
            });
        }
    }

    scored.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    scored.truncate(limit);
    scored
}

fn assert_hits_bit_exact(base: &[LexicalHit], opt: &[LexicalHit]) {
    assert_eq!(base.len(), opt.len(), "hit count mismatch");
    for (i, (a, b)) in base.iter().zip(opt.iter()).enumerate() {
        assert_eq!(a.id, b.id, "id mismatch at {i}");
        assert_eq!(a.file, b.file, "file mismatch at {i}");
        assert_eq!(a.body, b.body, "body mismatch at {i}");
        assert_eq!(
            a.score.to_bits(),
            b.score.to_bits(),
            "score bit mismatch at {i}: {} vs {}",
            a.score,
            b.score
        );
        assert_eq!(a.exact_ident, b.exact_ident, "exact_ident mismatch at {i}");
        assert_eq!(a.multi_term, b.multi_term, "multi_term mismatch at {i}");
    }
}

fn build_synthetic_corpus(n: usize) -> Vec<(i64, String, String)> {
    let words = [
        "scheduler",
        "latency",
        "throughput",
        "pipeline",
        "snapshot",
        "index",
        "shard",
        "worker",
        "fallback",
        "timeout",
        "retries",
        "circuit",
        "breaker",
        "memory",
        "buffer",
        "channel",
        "compact",
        "segment",
        "version",
        "checksum",
        "payload",
        "stream",
        "replica",
        "quorum",
        "metrics",
        "profile",
        "tracing",
        "vector",
        "cosine",
        "lexical",
        "unicode",
        "café",
        "naïve",
        "résumé",
        "αλφα",
        "काम",
    ];
    let mut out = Vec::with_capacity(n);
    let mut seed: u64 = 0x51A7_E102_2027_0001;
    let mut next_u64 = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    for i in 0..n {
        let file = if i % 47 == 0 {
            format!("docs/SKU-9942-B-release-{i}.md")
        } else if i % 61 == 0 {
            format!("notes/v2.4.1-err-epipe-{i}.rs")
        } else {
            format!("src/module_{}/part_{}.md", i % 24, i)
        };
        let mut body = String::with_capacity(1600);
        while body.len() < 1450 {
            let r = next_u64() as usize;
            let w = words[r % words.len()];
            body.push_str(w);
            body.push(' ');
            if r % 37 == 0 {
                body.push_str("CFG_MODE_99 ");
            }
        }
        if i % 19 == 0 {
            body.push_str("ERR_EPIPE_7741 pipe closed during v2.4.1 rollover ");
        }
        if i % 29 == 0 {
            body.push_str("SKU-9942-B fallback timeout scheduler ");
        }
        if i % 73 == 0 {
            body.push_str("ERR_EPIPE_7741 SKU-9942-B v2.4.1 fallback timeout ");
        }
        out.push((i as i64 + 1, file, body));
    }
    out
}

#[test]
fn lexical_parity_alloc_cut_and_speedup() {
    let owned = build_synthetic_corpus(4_000);
    let docs: Vec<Doc<'_>> = owned
        .iter()
        .map(|(id, file, body)| Doc {
            id: *id,
            file: file.as_str(),
            body: body.as_str(),
        })
        .collect();
    let query = "ERR_EPIPE_7741 SKU-9942-B v2.4.1 fallback timeout";
    let limit = 24;

    // Warm up once before timing.
    let warm_base = score_lexical_baseline(query, &docs, limit);
    let warm_opt = score_lexical(query, &docs, limit);
    assert_hits_bit_exact(&warm_base, &warm_opt);

    let mut speedups = Vec::with_capacity(3);
    for rep in 1..=3 {
        let (base_hits, base_allocs, base_ms) =
            count_allocs(|| score_lexical_baseline(query, &docs, limit));
        let (opt_hits, opt_allocs, opt_ms) = count_allocs(|| score_lexical(query, &docs, limit));
        assert_hits_bit_exact(&base_hits, &opt_hits);
        let alloc_cut_pct = if base_allocs > 0 {
            (1.0 - (opt_allocs as f64 / base_allocs as f64)) * 100.0
        } else {
            0.0
        };
        let speedup = base_ms / opt_ms.max(1e-9);
        speedups.push(speedup);
        println!(
            "LEXICAL_BENCH rep={rep} base_ms={base_ms:.3} opt_ms={opt_ms:.3} speedup={speedup:.2}x base_allocs={base_allocs} opt_allocs={opt_allocs} alloc_cut_pct={alloc_cut_pct:.2}%"
        );
        assert!(
            opt_allocs * 20 <= base_allocs,
            "expected >=95% alloc cut: base={base_allocs} opt={opt_allocs}"
        );
    }

    speedups.sort_by(f64::total_cmp);
    let median_speedup = speedups[1];
    if !cfg!(debug_assertions) {
        assert!(
            median_speedup >= 4.0,
            "expected median speedup >= 4.0x in release, got {median_speedup:.2}x"
        );
    }
}

fn f32_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn make_unit_vec(seed: u64, dim: usize) -> Vec<f32> {
    let mut s = seed;
    let mut v = Vec::with_capacity(dim);
    let mut norm2 = 0.0_f64;
    for _ in 0..dim {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let x = ((s as f64 / u64::MAX as f64) * 2.0 - 1.0) as f32;
        norm2 += (x as f64) * (x as f64);
        v.push(x);
    }
    let inv = (1.0 / norm2.sqrt()) as f32;
    for x in &mut v {
        *x *= inv;
    }
    v
}

fn make_target_cosine_vec(q: &[f32], target_cos: f64, seed: u64) -> Vec<f32> {
    let ortho_raw = make_unit_vec(seed, q.len());
    let dot: f64 = q
        .iter()
        .zip(&ortho_raw)
        .map(|(&a, &b)| (a as f64) * (b as f64))
        .sum();
    let mut o: Vec<f64> = ortho_raw
        .iter()
        .zip(q)
        .map(|(&b, &a)| b as f64 - dot * a as f64)
        .collect();
    let onorm = o.iter().map(|x| x * x).sum::<f64>().sqrt();
    for x in &mut o {
        *x /= onorm;
    }
    let sin_t = (1.0 - target_cos * target_cos).max(0.0).sqrt();
    q.iter()
        .zip(o)
        .map(|(&qi, oi)| (target_cos * qi as f64 + sin_t * oi) as f32)
        .collect()
}

#[test]
fn cosine_single_eval_bench_selectivities() {
    let n = 4_000usize;
    let dim = 768usize;
    let limit = 24i64;
    let q = make_unit_vec(0xC051_0E00_0000_0001, dim);
    let q_blob = f32_blob(&q);

    for sel_pct in [5usize, 35usize, 75usize] {
        let conn = Connection::open_in_memory().expect("open mem db");
        sqlite_vec_loader::register().expect("register sqlite-vec");
        conn.execute_batch(
            "CREATE TABLE chunks (id INTEGER PRIMARY KEY, file TEXT NOT NULL, body TEXT NOT NULL, version TEXT, kind TEXT, content_hash TEXT NOT NULL);
             CREATE TABLE vecmap_0001 (chunk_id INTEGER PRIMARY KEY, content_hash TEXT NOT NULL);
             CREATE VIRTUAL TABLE vec_0001 USING vec0(chunk_id INTEGER PRIMARY KEY, embedding float[768] distance_metric=cosine);",
        )
        .expect("create schema");

        let pass_count = n * sel_pct / 100;
        let tx = conn.unchecked_transaction().expect("begin tx");
        {
            let mut ins_chunk = tx
                .prepare("INSERT INTO chunks (id, file, body, version, kind, content_hash) VALUES (?1, ?2, ?3, 'v1', 'text', ?4)")
                .expect("prep chunk");
            let mut ins_map = tx
                .prepare("INSERT INTO vecmap_0001 (chunk_id, content_hash) VALUES (?1, ?2)")
                .expect("prep map");
            let mut ins_vec = tx
                .prepare("INSERT INTO vec_0001 (chunk_id, embedding) VALUES (?1, ?2)")
                .expect("prep vec");

            for i in 0..n {
                let id = i as i64 + 1;
                let file = format!("doc_{i}.md");
                let body = format!("chunk body {i}");
                let hash = format!("h_{i}");
                let target_cos = if i < pass_count {
                    0.35 + ((i % 60) as f64) * 0.01
                } else {
                    -0.25 + ((i % 50) as f64) * 0.01
                };
                let v = make_target_cosine_vec(&q, target_cos, 10_000 + i as u64);
                let blob = f32_blob(&v);
                ins_chunk
                    .execute(rusqlite::params![id, file, body, hash])
                    .expect("ins chunk");
                ins_map
                    .execute(rusqlite::params![id, hash])
                    .expect("ins map");
                ins_vec
                    .execute(rusqlite::params![id, blob])
                    .expect("ins vec");
            }
        }
        tx.commit().expect("commit");

        let old_sql = "SELECT c.file, c.body, c.version, 1.0 - vec_distance_cosine(v.embedding, ?1) AS score
                       FROM vec_0001 v
                       JOIN chunks c ON c.id = v.chunk_id
                       JOIN vecmap_0001 m ON m.chunk_id = c.id AND m.content_hash = c.content_hash
                       WHERE 1.0 - vec_distance_cosine(v.embedding, ?1) >= ?2 AND COALESCE(c.kind, 'text') = 'text'
                       ORDER BY score DESC, c.id ASC
                       LIMIT ?3";
        let new_sql = "SELECT file, body, version, score
                       FROM (
                           SELECT c.id, c.file, c.body, c.version AS version,
                                  1.0 - vec_distance_cosine(v.embedding, ?1) AS score
                           FROM vec_0001 v
                           JOIN chunks c ON c.id = v.chunk_id
                           JOIN vecmap_0001 m ON m.chunk_id = c.id AND m.content_hash = c.content_hash
                           WHERE COALESCE(c.kind, 'text') = 'text'
                           ORDER BY score DESC, c.id ASC
                           LIMIT ?3
                       )
                       WHERE score >= ?2";

        let run_sql = |sql: &str| -> Vec<(String, String, Option<String>, u64)> {
            let mut stmt = conn.prepare_cached(sql).expect("prep");
            stmt.query_map(rusqlite::params![q_blob, 0.3_f64, limit], |r| {
                let score: f64 = r.get(3)?;
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, score.to_bits()))
            })
            .expect("query")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect")
        };

        // Warmup & parity check.
        let old_warm = run_sql(old_sql);
        let new_warm = run_sql(new_sql);
        assert_eq!(old_warm, new_warm, "parity mismatch at sel={sel_pct}%");

        for rep in 1..=3 {
            let t0 = Instant::now();
            let old_res = run_sql(old_sql);
            let old_ms = t0.elapsed().as_secs_f64() * 1000.0;

            let t1 = Instant::now();
            let new_res = run_sql(new_sql);
            let new_ms = t1.elapsed().as_secs_f64() * 1000.0;

            assert_eq!(
                old_res, new_res,
                "parity mismatch at sel={sel_pct}% rep={rep}"
            );
            let speedup = old_ms / new_ms.max(1e-9);
            println!(
                "COSINE_BENCH sel={sel_pct}% rep={rep} old_ms={old_ms:.3} new_ms={new_ms:.3} speedup={speedup:.2}x rows={}",
                new_res.len()
            );
        }
    }
}
