//! sbstndalton/noevia#2343: numbers are written with V8's digits. Expected strings are Node's
//! `String(x)`; Rust's `{:e}` formatter chooses the other digit on these ties.
use sandbox_bridge::js::number_to_string;

#[test]
fn ties_and_notation_match_v8() {
    for (x, node) in [
        (2.0_f64.powi(-25), "2.9802322387695312e-8"),
        (-(2.0_f64.powi(-25)), "-2.9802322387695312e-8"),
        (0.0, "0"),
        (-0.0, "0"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
        (1e21, "1e+21"),
        (1e20, "100000000000000000000"),
        (1e-7, "1e-7"),
        (0.000001, "0.000001"),
        (-1.5, "-1.5"),
        (123456.789, "123456.789"),
    ] {
        assert_eq!(number_to_string(x), node, "{x:e}");
    }
}
