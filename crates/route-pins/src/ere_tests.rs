#![allow(
    clippy::indexing_slicing,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic
)]
use super::*;

fn ere(p: &str, line: &str) -> bool {
    Regex::ere(p)
        .unwrap_or_else(|e| panic!("{p:?}: {e:?}"))
        .is_match(line, false)
}

fn bre(p: &str, line: &str) -> bool {
    Regex::bre(p)
        .unwrap_or_else(|e| panic!("{p:?}: {e:?}"))
        .is_match(line, false)
}

#[test]
fn literals_anchors_and_any() {
    assert!(ere("abc", "xxabcxx"));
    assert!(!ere("abd", "xxabcxx"));
    assert!(ere("^abc", "abcd"));
    assert!(!ere("^abc", " abc"));
    assert!(ere("abc$", "zabc"));
    assert!(!ere("abc$", "abcz"));
    assert!(ere("^$", ""));
    assert!(!ere("^$", " "));
    assert!(ere("a.c", "a-c"));
    assert!(!ere("a.c", "ac"));
    assert!(ere("", "anything"));
}

#[test]
fn brackets_as_the_assembler_writes_them() {
    // The assembler spells metacharacters as one-character brackets.
    assert!(ere(
        "framing[.]suggest[(]",
        "  const r = framing.suggest(x);"
    ));
    assert!(!ere(
        "framing[.]suggest[(]",
        "  const r = framingXsuggest(x);"
    ));
    assert!(ere(
        "^const OWNED_ROUTES = Object[.]freeze[(]new Set[(][[]'POST /a'[]][)][)];$",
        "const OWNED_ROUTES = Object.freeze(new Set(['POST /a']));"
    ));
    assert!(ere(
        "role:[[:space:]]*codeRoleEndpoint",
        "role:\t  codeRoleEndpoint,"
    ));
    assert!(ere("[^a-z]x", "Ax"));
    assert!(!ere("[^a-z]x", "ax"));
    assert!(ere("[]a]", "]"));
    assert!(ere("[a-]", "-"));
    assert!(ere("[[:upper:][:digit:]]", "a7"));
    assert!(!ere("[[:upper:][:digit:]]", "ab"));
    assert!(
        ere("x[\\]", "x\\"),
        "a backslash is literal inside brackets"
    );
}

#[test]
fn groups_alternation_and_quantifiers() {
    assert!(ere("^(foo|bar)$", "bar"));
    assert!(!ere("^(foo|bar)$", "foobar"));
    assert!(ere("ab*c", "ac"));
    assert!(ere("ab+c", "abbc"));
    assert!(!ere("ab+c", "ac"));
    assert!(ere("ab?c", "ac"));
    assert!(!ere("^ab?c$", "abbc"));
    assert!(ere("^a{2}$", "aa"));
    assert!(!ere("^a{2}$", "aaa"));
    assert!(ere("^a{2,}$", "aaaa"));
    assert!(ere("^a{1,2}b$", "aab"));
    assert!(!ere("^a{1,2}b$", "aaab"));
    assert!(ere("^(ab){2}$", "abab"));
    assert!(ere("+a", "+a"), "a leading quantifier is literal (GNU)");
    assert!(ere("^a{,2}b$", "aab"));
    assert!(!ere("^a{,2}b$", "aaab"));
    assert!(
        ere("a{x", "a{x"),
        "a brace that starts no interval is literal in ERE"
    );
    assert!(ere("^(a|b)*c$", "ababc"));
    assert!(ere("(^|[^.])require[(]", "require('x')"));
    assert!(ere("(^|[^.])require[(]", "  x = require('x')"));
    assert!(!ere("(^|[^.])require[(]", "m.require('x')"));
    assert!(ere("a|^b", "b"));
    assert!(ere("\\s+=\\s*\\w", "x =  y"));
    assert!(!ere("^\\S+$", "a b"));
}

#[test]
fn escapes() {
    assert!(ere("a\\.b", "a.b"));
    assert!(!ere("a\\.b", "axb"));
    assert!(ere("\\(req, res\\)", "bridge(req, res)"));
    assert!(ere("\\$x", "$x"));
}

#[test]
fn basic_syntax() {
    // In BRE, + ? | ( ) { } are literal and their backslashed forms are operators (GNU).
    assert!(bre("a+b", "a+b"));
    assert!(!bre("a+b", "aab"));
    assert!(bre("a\\+b", "aab"));
    assert!(bre("f(x)", "f(x)"));
    assert!(bre("\\(ab\\)\\{2\\}", "abab"));
    assert!(bre("a\\|z", "z"));
    assert!(bre("a|z", "a|z"));
    assert!(bre("*a", "*a"), "a leading star is literal");
    assert!(bre("a^b", "a^b"), "^ is an anchor only at the start");
    assert!(bre("a$b", "a$b"), "$ is an anchor only at the end");
    assert!(bre("^await importRoutes(", "await importRoutes(x)"));
}

#[test]
fn whole_line() {
    let r = Regex::ere("ab|abc").unwrap();
    assert!(r.is_match("abc", true));
    assert!(!r.is_match("abcd", true));
    assert!(r.is_match("xabcx", false));
    assert!(Regex::ere("").unwrap().is_match("", true));
    assert!(!Regex::ere("").unwrap().is_match("a", true));
}

#[test]
fn unsupported_and_invalid() {
    for p in [
        "(a)\\1", "\\bword", "\\<w", "[[.a.]]", "[[=a=]]", "a{300}", "\\d", "^*",
    ] {
        assert!(matches!(Regex::ere(p), Err(Error::Unsupported(_))), "{p}");
    }
    for p in ["(ab", "[ab", "a\\", "a{3,1}", "[z-a]", "[[:nope:]]"] {
        assert!(matches!(Regex::ere(p), Err(Error::Invalid(_))), "{p}");
    }
    assert!(matches!(Regex::bre("\\(ab"), Err(Error::Invalid(_))));
    assert!(matches!(Regex::bre("a\\{2"), Err(Error::Invalid(_))));
    assert!(matches!(Regex::bre("a\\)"), Err(Error::Invalid(_))));
}

#[test]
fn no_blow_up_on_nested_stars() {
    let r = Regex::ere("^(a*)*b$").unwrap();
    let line = "a".repeat(5000);
    assert!(!r.is_match(&line, false));
}

#[test]
fn unicode_lines() {
    assert!(ere("é.x", "aé—x"));
    assert!(ere("^.{3}$", "日本語"));
}
