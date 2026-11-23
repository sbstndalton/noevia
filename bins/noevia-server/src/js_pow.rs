//! port-6f: JavaScript's `x ** y` for the TypeSafe temper (decision-models.cjs `tempered`).
//!
//! Node's `**` (and `Math.pow`) is V8's own `base::ieee754::pow` (deps/v8/src/base/ieee754.cc, an
//! fdlibm `e_pow.c` port), not the C library's: glibc's pow is correctly rounded and differs from
//! Node in the last bit on some inputs, and so does the `libm` crate. This is that V8 function line
//! for line (same operations in the same order, IEEE double, no fused multiply-add), for the inputs
//! the temper gives it: `x` positive and finite, `y` positive, finite and at most 2^31. Anything
//! else returns `None` and the caller stays with core (fail closed). The oracle test
//! (tests/js_pow_oracle.rs) checks it against `node` bit for bit.

fn hi(x: f64) -> i32 {
    (x.to_bits() >> 32) as u32 as i32
}

fn lo(x: f64) -> u32 {
    x.to_bits() as u32
}

fn with_low(x: f64, l: u32) -> f64 {
    f64::from_bits((x.to_bits() & 0xffff_ffff_0000_0000) | u64::from(l))
}

fn with_high(x: f64, h: i32) -> f64 {
    f64::from_bits((u64::from(h as u32) << 32) | (x.to_bits() & 0xffff_ffff))
}

/// fdlibm `scalbn` for the subnormal-output branch.
fn scalbn(x: f64, n: i32) -> f64 {
    let mut y = x;
    let mut n = n;
    // n is far below -1022 only when the result underflows (|z| <= 1075 was checked).
    while n < -1022 {
        y *= f64::from_bits(1u64 << 52); // 2^-1022
        n += 1022;
    }
    y * f64::from_bits(((1023 + n) as u64) << 52)
}

/// `x ** y` exactly as Node computes it, or `None` outside the supported inputs.
pub fn js_pow(x: f64, y: f64) -> Option<f64> {
    if !(x.is_finite() && x > 0.0 && y.is_finite() && y > 0.0 && y <= 2_147_483_648.0) {
        return None;
    }
    // V8's constants by their bit patterns (the hex in ieee754.cc's comments).
    const fn b(bits: u64) -> f64 {
        f64::from_bits(bits)
    }
    const TWO53: f64 = 9_007_199_254_740_992.0;
    const L1: f64 = b(0x3FE3_3333_3333_3303);
    const L2: f64 = b(0x3FDB_6DB6_DB6F_ABFF);
    const L3: f64 = b(0x3FD5_5555_518F_264D);
    const L4: f64 = b(0x3FD1_7460_A91D_4101);
    const L5: f64 = b(0x3FCD_864A_93C9_DB65);
    const L6: f64 = b(0x3FCA_7E28_4A45_4EEF);
    const P1: f64 = b(0x3FC5_5555_5555_553E);
    const P2: f64 = b(0xBF66_C16C_16BE_BD93);
    const P3: f64 = b(0x3F11_566A_AF25_DE2C);
    const P4: f64 = b(0xBEBB_BD41_C5D2_6BF1);
    const P5: f64 = b(0x3E66_3769_72BE_A4D0);
    const LG2: f64 = b(0x3FE6_2E42_FEFA_39EF);
    const LG2_H: f64 = b(0x3FE6_2E43_0000_0000);
    const LG2_L: f64 = b(0xBE20_5C61_0CA8_6C39);
    const CP: f64 = b(0x3FEE_C709_DC3A_03FD);
    const CP_H: f64 = b(0x3FEE_C709_E000_0000);
    const CP_L: f64 = b(0xBE3E_2FE0_145B_01F5);

    let (hx, lx) = (hi(x), lo(x));
    let (hy, ly) = (hi(y), lo(y));
    let mut ix = hx & 0x7fff_ffff;
    let iy = hy & 0x7fff_ffff;
    // y is not 0, NaN or inf; x > 0, so yisint and the sign do not matter (s = 1).
    if ly == 0 {
        if iy == 0x3ff0_0000 {
            return Some(x); // y is 1
        }
        if hy == 0x4000_0000 {
            return Some(x * x); // y is 2
        }
        if hy == 0x3fe0_0000 {
            return Some(x.sqrt()); // y is 0.5
        }
    }
    let mut ax = x.abs();
    if lx == 0 && ix == 0x3ff0_0000 {
        return Some(ax); // x is 1
    }
    let (t1, t2);
    if iy > 0x41e0_0000 {
        // |y| > 2^31 is refused above; 2^31 itself has iy == 0x41e00000.
        return None;
    }
    {
        let mut n: i32 = 0;
        if ix < 0x0010_0000 {
            ax *= TWO53;
            n -= 53;
            ix = hi(ax);
        }
        n += (ix >> 20) - 0x3ff;
        let j = ix & 0x000f_ffff;
        ix = j | 0x3ff0_0000;
        let k: usize = if j <= 0x3988E {
            0
        } else if j < 0xBB67A {
            1
        } else {
            n += 1;
            ix -= 0x0010_0000;
            0
        };
        ax = with_high(ax, ix);
        // bp[k], dp_h[k], dp_l[k]
        let (bp, dp_h, dp_l) = if k == 0 {
            (1.0, 0.0, 0.0)
        } else {
            (1.5, b(0x3FE2_B803_4000_0000), b(0x3E4C_FDEB_43CF_D006))
        };
        let u = ax - bp;
        let v = 1.0 / (ax + bp);
        let ss = u * v;
        let s_h = with_low(ss, 0);
        let t_h = with_high(
            0.0,
            ((ix >> 1) | 0x2000_0000) + 0x0008_0000 + ((k as i32) << 18),
        );
        let t_l = ax - (t_h - bp);
        let s_l = v * ((u - s_h * t_h) - s_h * t_l);
        let mut s2 = ss * ss;
        let mut r = s2 * s2 * (L1 + s2 * (L2 + s2 * (L3 + s2 * (L4 + s2 * (L5 + s2 * L6)))));
        r += s_l * (s_h + ss);
        s2 = s_h * s_h;
        let t_h = with_low(3.0 + s2 + r, 0);
        let t_l = r - ((t_h - 3.0) - s2);
        let u = s_h * t_h;
        let v = s_l * t_h + t_l * ss;
        let p_h = with_low(u + v, 0);
        let p_l = v - (p_h - u);
        let z_h = CP_H * p_h;
        let z_l = CP_L * p_h + p_l * CP + dp_l;
        let t = f64::from(n);
        let a = with_low(((z_h + z_l) + dp_h) + t, 0);
        t1 = a;
        t2 = z_l - (((a - t) - dp_h) - z_h);
    }

    let y1 = with_low(y, 0);
    let p_l = (y - y1) * t1 + y * t2;
    let mut p_h = y1 * t1;
    let z = p_l + p_h;
    let (j, i) = (hi(z), lo(z));
    if j >= 0x4090_0000 || (j & 0x7fff_ffff) >= 0x4090_cc00 {
        // overflow or underflow handling: not reached for the temper; stay with core.
        let _ = i;
        return None;
    }
    let i = j & 0x7fff_ffff;
    let mut k = (i >> 20) - 0x3ff;
    let mut n: i32 = 0;
    if i > 0x3fe0_0000 {
        n = j + (0x0010_0000 >> (k + 1));
        k = ((n & 0x7fff_ffff) >> 20) - 0x3ff;
        let t = with_high(0.0, n & !(0x000f_ffff >> k));
        n = ((n & 0x000f_ffff) | 0x0010_0000) >> (20 - k);
        if j < 0 {
            n = -n;
        }
        p_h -= t;
    }
    let t = with_low(p_l + p_h, 0);
    let u = t * LG2_H;
    let v = (p_l - (t - p_h)) * LG2 + t * LG2_L;
    let z = u + v;
    let w = v - (z - u);
    let t = z * z;
    let t1 = z - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    let r = (z * t1) / ((t1 - 2.0) - (w + z * w));
    let z = 1.0 - (r - z);
    let jj = hi(z).wrapping_add(((n as u32) << 20) as i32);
    let out = if (jj >> 20) <= 0 {
        scalbn(z, n)
    } else {
        with_high(z, jj)
    };
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::js_pow;

    #[test]
    fn domain_and_exact_cases() {
        let y = 1.0 / 0.45;
        assert_eq!(js_pow(1.0, y), Some(1.0));
        assert!(
            js_pow(0.0, y).is_none() && js_pow(-0.5, y).is_none() && js_pow(0.5, 0.0).is_none()
        );
        assert!(js_pow(f64::NAN, y).is_none() && js_pow(0.5, f64::INFINITY).is_none());
        assert_eq!(js_pow(0.5, 2.0), Some(0.25));
        assert_eq!(js_pow(0.25, 0.5), Some(0.5));
        assert_eq!(js_pow(0.5, 3.0), Some(0.125));
        // Node 22: 0.09999999999999998 ** (1 / 0.45) = 0x3f788e0c47ef149e (glibc: one ulp above).
        assert_eq!(
            js_pow(0.099_999_999_999_999_98, y).map(f64::to_bits),
            Some(0x3f78_8e0c_47ef_149e)
        );
    }
}
