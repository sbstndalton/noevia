//! The image's helper commands, so the docling image needs no Python outside the engine itself.
//! Only these exact first arguments divert from starting the server; any other start is unchanged.
//!
//! - `healthcheck [URL]`: the HEALTHCHECK probe (docling_service::health), default
//!   `http://127.0.0.1:$DOCLING_PORT/health` (8031 unset), 5 s per socket operation. Exit 0 healthy,
//!   1 not (one line on stderr), 2 usage.
//! - `synthetic-pdfs [DIR]`: the #700 fixtures services `docling/synthetic_pdfs.py` wrote when run
//!   directly (synthetic-picture-text.pdf, synthetic-text.pdf, synthetic-blank.pdf) into DIR
//!   (default: the current directory), for pointing selftest.py at a known page.
//! - `synthetic-pdf OUT SPEC...`: one document, a page per SPEC (`KIND`, `KIND:START`,
//!   `KIND:START:COUNT` or `KIND=TEXT`; docling_service::synthetic::parse_page).
//! - `selftest FILE`: what services `docling/selftest.py` printed, through the production worker and
//!   policy: one real conversion of FILE on the operator's own host (run in the image's /app, where
//!   engine.py is), then pages, time per page, the worker's peak RSS, characters, statuses, whether
//!   Markdown tables survived and the first lines of the first five pages. Exit 0 converted, 1 failed,
//!   2 usage or not a file. Like the Python tool it prints document text: an operator tool, never
//!   run by the server.
use docling_service::{health, synthetic};
use std::{ffi::OsString, io::Write, path::Path};

pub const USAGE: &str = "usage: noevia-docling [healthcheck [URL] | synthetic-pdfs [DIR] | synthetic-pdf OUT SPEC... | selftest FILE]";

/// The exit code when `args` (without the program name) name a helper command; None = start the
/// server as before.
pub fn dispatch(args: &[OsString], port: Option<OsString>, stderr: &mut dyn Write) -> Option<i32> {
    let (first, rest) = args.split_first()?;
    let rest: Vec<String> = match rest.iter().map(|a| a.clone().into_string()).collect() {
        Ok(rest) => rest,
        Err(_) => {
            if matches!(
                first.to_str(),
                Some("healthcheck" | "synthetic-pdfs" | "synthetic-pdf" | "selftest")
            ) {
                let _ = writeln!(stderr, "{USAGE}");
                return Some(2);
            }
            return None;
        }
    };
    match first.to_str()? {
        "healthcheck" => Some(healthcheck(&rest, port, stderr)),
        "synthetic-pdfs" => Some(default_set(&rest, stderr)),
        "synthetic-pdf" => Some(one_document(&rest, stderr)),
        "selftest" => Some(selftest(&rest, &mut std::io::stdout(), stderr)),
        _ => None,
    }
}

fn healthcheck(rest: &[String], port: Option<OsString>, stderr: &mut dyn Write) -> i32 {
    let url = match rest {
        [] => {
            let port = port.map(|p| p.to_string_lossy().into_owned());
            match health::default_url(port.as_deref()) {
                Ok(url) => url,
                Err(error) => {
                    let _ = writeln!(stderr, "noevia-docling healthcheck: {error}");
                    return 1;
                }
            }
        }
        [url] => url.clone(),
        _ => {
            let _ = writeln!(stderr, "{USAGE}");
            return 2;
        }
    };
    match health::probe(&url, health::TIMEOUT) {
        Ok(_) => 0,
        Err(error) => {
            let _ = writeln!(stderr, "noevia-docling healthcheck: {error}");
            1
        }
    }
}

fn default_set(rest: &[String], stderr: &mut dyn Write) -> i32 {
    let directory = match rest {
        [] => ".",
        [directory] => directory.as_str(),
        _ => {
            let _ = writeln!(stderr, "{USAGE}");
            return 2;
        }
    };
    match synthetic::write_default_set(Path::new(directory)) {
        Ok(_) => 0,
        Err(error) => {
            let _ = writeln!(stderr, "noevia-docling synthetic-pdfs: {error}");
            1
        }
    }
}

fn one_document(rest: &[String], stderr: &mut dyn Write) -> i32 {
    let Some((out, specs)) = rest.split_first().filter(|(_, specs)| !specs.is_empty()) else {
        let _ = writeln!(stderr, "{USAGE}");
        return 2;
    };
    let mut pages = Vec::with_capacity(specs.len());
    for spec in specs {
        match synthetic::parse_page(spec) {
            Some(page) => pages.push(page),
            None => {
                let _ = writeln!(
                    stderr,
                    "noevia-docling synthetic-pdf: bad page spec {spec:?}"
                );
                return 2;
            }
        }
    }
    match synthetic::write(Path::new(out), &pages) {
        Ok(_) => 0,
        Err(error) => {
            let _ = writeln!(stderr, "noevia-docling synthetic-pdf: {error}");
            1
        }
    }
}

fn selftest(rest: &[String], out: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let [file] = rest else {
        let _ = writeln!(stderr, "{USAGE}");
        return 2;
    };
    let path = Path::new(file);
    let Some(meta) = std::fs::metadata(path).ok().filter(|m| m.is_file()) else {
        let _ = writeln!(out, "not a file: {file}");
        return 2;
    };
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let _ = writeln!(out, "file      {name}  ({:.1} MB)", meta.len() as f64 / 1e6);
    let directory = match std::env::current_dir() {
        Ok(directory) => directory,
        Err(_) => return 1,
    };
    let config = docling_service::Config::production(directory);
    let timeout = config.long_timeout;
    let Ok(runtime) = tokio::runtime::Runtime::new() else {
        return 1;
    };
    let started = std::time::Instant::now();
    let result = runtime.block_on(async {
        let mut worker = docling_service::Worker::new(config);
        let result = worker
            .convert(path, &name, tokio::time::Instant::now() + timeout)
            .await;
        worker.stop().await;
        result
    });
    let elapsed = started.elapsed().as_secs_f64();
    let result = match result {
        Ok(result) => result,
        Err(failure) => {
            // Loud here, unlike the server: this is the operator's own machine.
            let _ = writeln!(out, "FAILED    {failure:?}");
            return 1;
        }
    };
    let _ = summary(&result, elapsed, peak_child_rss_mb(), out);
    0
}

/// The reaped worker's peak resident set in MB (Linux reports KiB), when the platform says.
fn peak_child_rss_mb() -> Option<f64> {
    let usage =
        nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_CHILDREN).ok()?;
    Some(usage.max_rss() as f64 / 1024.0)
}

fn summary(
    result: &serde_json::Value,
    elapsed: f64,
    peak: Option<f64>,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let pages = result["pages"].as_array().map_or(&[][..], Vec::as_slice);
    let text = |p: &serde_json::Value| p["text"].as_str().unwrap_or("").to_owned();
    let chars: usize = pages.iter().map(|p| text(p).chars().count()).sum();
    writeln!(
        out,
        "pages     {} of {}",
        pages.len(),
        result["total"].as_i64().unwrap_or(0)
    )?;
    writeln!(
        out,
        "time      {elapsed:.1}s total, {:.2}s/page",
        elapsed / pages.len().max(1) as f64
    )?;
    if let Some(peak) = peak {
        writeln!(
            out,
            "peak RSS  {peak:.0} MB   (models load on the first convert, so a"
        )?;
        writeln!(
            out,
            "          second run of the same file is the steady-state number)"
        )?;
    }
    writeln!(out, "text      {chars} characters")?;
    let mut statuses = std::collections::BTreeMap::<String, usize>::new();
    for p in pages {
        *statuses
            .entry(p["status"].as_str().unwrap_or("").to_owned())
            .or_default() += 1;
    }
    let statuses: Vec<String> = statuses.iter().map(|(s, n)| format!("{s}={n}")).collect();
    writeln!(out, "status    {}", statuses.join(", "))?;
    if pages.iter().any(|p| text(p).contains('|')) {
        writeln!(
            out,
            "tables    Markdown pipe tables present — table structure survived"
        )?;
    } else {
        writeln!(
            out,
            "tables    none detected (fine if the document has none)"
        )?;
    }
    writeln!(out)?;
    for p in pages.iter().take(5) {
        let body = text(p);
        let head: String = body
            .lines()
            .take(3)
            .collect::<Vec<_>>()
            .join(" / ")
            .chars()
            .take(160)
            .collect();
        writeln!(
            out,
            "  [{:>3}] {:<9} {head}",
            p["number"].as_i64().unwrap_or(0),
            p["status"].as_str().unwrap_or("")
        )?;
    }
    if pages.len() > 5 {
        writeln!(out, "  … {} more", pages.len() - 5)?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn run(args: &[&str], port: Option<&str>) -> (Option<i32>, String) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let mut err = Vec::new();
        let code = dispatch(&args, port.map(OsString::from), &mut err);
        (code, String::from_utf8(err).unwrap())
    }

    #[test]
    fn other_starts_are_the_server() {
        for args in [
            &[][..],
            &["serve"],
            &["--help"],
            &["Healthcheck"],
            &["healthcheck-x"],
        ] {
            assert_eq!(run(args, None).0, None, "{args:?}");
        }
    }

    #[test]
    fn usage_errors_exit_2() {
        for args in [
            &["healthcheck", "a", "b"][..],
            &["synthetic-pdfs", "a", "b"],
            &["synthetic-pdf"],
            &["synthetic-pdf", "out.pdf"],
            &["synthetic-pdf", "out.pdf", "text:x"],
        ] {
            let (code, err) = run(args, None);
            assert_eq!(code, Some(2), "{args:?}");
            assert!(!err.is_empty());
        }
    }

    #[test]
    fn non_unicode_helper_arguments_are_usage_errors() {
        use std::os::unix::ffi::OsStringExt;
        let args = vec![
            OsString::from("synthetic-pdfs"),
            OsString::from_vec(vec![0xff]),
        ];
        assert_eq!(dispatch(&args, None, &mut Vec::new()), Some(2));
        let args = vec![OsString::from("serve"), OsString::from_vec(vec![0xff])];
        assert_eq!(dispatch(&args, None, &mut Vec::new()), None);
    }

    #[test]
    fn bad_port_is_unhealthy_not_a_probe_elsewhere() {
        let (code, err) = run(&["healthcheck"], Some("not-a-port"));
        assert_eq!(code, Some(1));
        assert!(err.contains("DOCLING_PORT"), "{err}");
    }

    #[test]
    fn writes_the_default_set_and_one_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        assert_eq!(run(&["synthetic-pdfs", path], None).0, Some(0));
        for (name, kind) in synthetic::DEFAULT_SET {
            let lines = if kind == "blank" {
                Vec::new()
            } else {
                synthetic::default_lines()
            };
            let expected = synthetic::build(&[synthetic::Page::new(kind, lines)]).unwrap();
            assert_eq!(
                std::fs::read(dir.path().join(name)).unwrap(),
                expected,
                "{name}"
            );
        }
        let out = dir.path().join("mixed.pdf");
        let code = run(
            &[
                "synthetic-pdf",
                out.to_str().unwrap(),
                "text",
                "picture-text:20",
                "blank",
            ],
            None,
        )
        .0;
        assert_eq!(code, Some(0));
        let expected = synthetic::build(&[
            synthetic::Page::new("text", synthetic::default_lines()),
            synthetic::Page::new("picture-text", synthetic::page_lines(12, 20)),
            synthetic::Page::new("blank", Vec::new()),
        ])
        .unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), expected);
        let (code, err) = run(
            &["synthetic-pdf", out.to_str().unwrap(), "text=\u{2014}"],
            None,
        );
        assert_eq!(code, Some(1));
        assert!(err.contains("Latin-1"), "{err}");
        let missing = dir.path().join("no/such/dir");
        assert_eq!(
            run(&["synthetic-pdfs", missing.to_str().unwrap()], None).0,
            Some(1)
        );
    }

    #[test]
    fn selftest_usage_and_missing_files() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        assert_eq!(selftest(&[], &mut out, &mut err), 2);
        assert_eq!(
            selftest(&["/nonexistent/x.pdf".into()], &mut out, &mut err),
            2
        );
        assert!(String::from_utf8_lossy(&out).contains("not a file: /nonexistent/x.pdf"));
    }

    #[test]
    fn selftest_summary_matches_the_python_tool() {
        let result = serde_json::json!({
            "pages": (1..=7).map(|n| serde_json::json!({
                "number": n, "status": if n == 2 { "blank" } else { "native" },
                "text": if n == 1 { "| a | b |\nline two\nthree\nfour".to_owned() } else { format!("page {n}") },
            })).collect::<Vec<_>>(),
            "total": 9,
        });
        let mut out = Vec::new();
        summary(&result, 3.5, Some(2048.0), &mut out).unwrap_or(());
        let out = String::from_utf8_lossy(&out);
        assert!(out.contains("pages     7 of 9\n"), "{out}");
        assert!(out.contains("time      3.5s total, 0.50s/page\n"), "{out}");
        assert!(out.contains("peak RSS  2048 MB"), "{out}");
        assert!(out.contains("status    blank=1, native=6\n"), "{out}");
        assert!(
            out.contains("tables    Markdown pipe tables present"),
            "{out}"
        );
        assert!(
            out.contains("  [  1] native    | a | b | / line two / three\n"),
            "{out}"
        );
        assert!(out.contains("  … 2 more\n"), "{out}");
    }
}
