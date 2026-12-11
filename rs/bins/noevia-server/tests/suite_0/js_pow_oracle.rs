//! port-6f: `js_pow` against Node's own `**`, bit for bit.
//!
//! Runs `node` over a grid and a seeded random sample of TypeSafe temper inputs (scores in
//! [1e-9, 1], exponent 1 / T for the kev-0.8b T and others) and compares the result bits; every
//! input must be one `js_pow` covers. FAILS (never skips) when `node` is missing.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use noevia_server::js_pow::js_pow;
use std::io::Write;
use std::process::{Command, Stdio};

fn inputs() -> Vec<(f64, f64)> {
    let temps = [0.45, 0.3, 0.5, 0.7, 0.9, 1.3, 2.0, 0.123];
    let mut xs: Vec<f64> = vec![
        0.9,
        0.09999999999999998,
        0.1,
        0.05,
        1e-9,
        0.999_999_999,
        0.5,
        0.25,
    ];
    // Grid: k / n shares as the temper sees them (s / total), n up to 200.
    for n in 2..=200u32 {
        for k in 1..n {
            xs.push(f64::from(k) / f64::from(n));
        }
    }
    // Seeded xorshift: uniform mantissas over exponents 2^-30 .. 2^-1.
    let mut r: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..200_000 {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        let e = 1023 - 1 - (r >> 59) % 30;
        let x = f64::from_bits((e << 52) | (r & 0x000f_ffff_ffff_ffff));
        if x >= 1e-9 {
            xs.push(x);
        }
    }
    let mut out = Vec::new();
    for (i, x) in xs.iter().enumerate() {
        // the kev-0.8b T for every x, one other T in turn.
        out.push((*x, 1.0 / 0.45));
        out.push((*x, 1.0 / temps[i % temps.len()]));
    }
    out
}

#[test]
#[ignore = "needs node; run with --ignored"]
fn js_pow_matches_node_bit_for_bit() {
    let cases = inputs();
    let mut text = String::new();
    for (x, y) in &cases {
        text.push_str(&format!("{:016x} {:016x}\n", x.to_bits(), y.to_bits()));
    }
    let script = r"
const b = Buffer.alloc(8);
const f = (h) => { b.writeBigUInt64BE(BigInt('0x' + h)); return b.readDoubleBE(0); };
let out = [];
for (const line of require('fs').readFileSync(0, 'utf8').split('\n')) {
  if (!line) continue;
  const [x, y] = line.split(' ');
  b.writeDoubleBE(f(x) ** f(y));
  out.push(b.readBigUInt64BE(0).toString(16).padStart(16, '0'));
}
process.stdout.write(out.join('\n') + '\n');
";
    let mut child = Command::new("node")
        .arg("-e")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node is required for this oracle");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let node: Vec<u64> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| u64::from_str_radix(l, 16).unwrap())
        .collect();
    assert_eq!(node.len(), cases.len());
    let (mut same, mut libm_diff) = (0usize, 0usize);
    for ((x, y), n) in cases.iter().zip(&node) {
        if x.powf(*y).to_bits() != *n {
            libm_diff += 1;
        }
        match js_pow(*x, *y) {
            Some(v) => {
                assert_eq!(
                    v.to_bits(),
                    *n,
                    "{x:e} ** {y:e}: native {v:e} node {:e}",
                    f64::from_bits(*n)
                );
                same += 1;
            }
            None => panic!("{x:e} ** {y:e}: outside the ported inputs"),
        }
    }
    eprintln!(
        "js_pow oracle: {} cases, {same} bit-equal, the C library's pow differs on {libm_diff}",
        cases.len()
    );
    // The oracle must exercise the last-bit difference it exists for.
    assert!(libm_diff > 0);
}
