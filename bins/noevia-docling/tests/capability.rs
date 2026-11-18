#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! sbstndalton/noevia#1071: the native server is the only owner. NOEVIA_DOCLING_IMPL is retired:
//! an older environment file's `python` (or any other leftover) earns one warning and still gets
//! the native server, never the Python HTTP server, and a build without the capability refuses
//! before it listens or starts a worker, whatever the selector says.

const WARNING: &str = "NOEVIA_DOCLING_IMPL is retired; the native server is always used";

/// A directory where every way back to the retired Python owner leaves a marker: a `server.py`,
/// and a `python` on PATH that records any start before it runs the real interpreter.
fn planted(root: &std::path::Path) -> String {
    std::fs::write(
        root.join("server.py"),
        "open('python-owner-started','w').write('bad')",
    )
    .unwrap();
    let python = std::process::Command::new("python3")
        .args(["-c", "import sys;print(sys.executable)"])
        .output()
        .unwrap();
    assert!(python.status.success());
    let real = String::from_utf8(python.stdout).unwrap().trim().to_owned();
    let shim = root.join("python");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in *server.py) : > '{}/python-owner-started';; esac; done\nexec '{real}' \"$@\"\n",
            root.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{}", root.display(), std::env::var("PATH").unwrap())
}

#[cfg(not(feature = "native-docling"))]
#[tokio::test]
async fn featureless_build_refuses_before_any_child_for_every_selector_value() {
    for selector in [
        None,
        Some("rust"),
        Some(""),
        Some("python"),
        Some("PYTHON"),
        Some("junk"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let path = planted(root.path());
        std::fs::write(
            root.path().join("isolated_worker.py"),
            "open('spawned','w').write('bad')",
        )
        .unwrap();
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_noevia-docling"));
        match selector {
            Some(value) => command.env("NOEVIA_DOCLING_IMPL", value),
            None => command.env_remove("NOEVIA_DOCLING_IMPL"),
        };
        let child = command
            .env("DOCLING_PORT", "0")
            .env("PATH", path)
            .current_dir(root.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let output =
            tokio::time::timeout(std::time::Duration::from_secs(2), child.wait_with_output())
                .await
                .expect("feature omission did not refuse promptly")
                .unwrap();
        assert!(!output.status.success(), "{selector:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("native-docling feature required"),
            "{selector:?}: {stderr}"
        );
        let leftover = selector.is_some_and(|v| !v.is_empty() && v != "rust");
        assert_eq!(stderr.contains(WARNING), leftover, "{selector:?}: {stderr}");
        assert!(!stderr.contains("must be python or rust"), "{selector:?}");
        assert!(!root.path().join("spawned").exists(), "{selector:?}");
        assert!(
            !root.path().join("python-owner-started").exists(),
            "{selector:?}"
        );
    }
}

/// A copy of noevia-services docling/isolated_worker.py (protocol v2: a request without a path goes to the
/// target module's `follow`), without its docstring. The pinned reference worker predates v2 and cannot
/// carry the follow-up requests of the native policy; the reference server keeps running the pinned one.
#[cfg(feature = "native-docling")]
const WORKER_V2: &str = r#"import importlib
import json
import os
import struct
import sys


def main(argv):
    target = argv[2]
    if argv[1] == "--stdout-replies":
        # The native parent cannot pass arbitrary inherited descriptors without unsafe
        # platform glue. Preserve the original stdout pipe for framing, then replace
        # fd 1 itself before importing the engine: C and Python prints both go nowhere.
        reply_fd = os.dup(1)
        with open(os.devnull, "wb") as null:
            os.dup2(null.fileno(), 1)
    else:
        reply_fd = int(argv[1])
    module_name, function_name = target.split(":", 1)
    module = importlib.import_module(module_name)
    function = getattr(module, function_name)
    follow = getattr(module, "follow", None)
    # Buffered, and flushed after every frame: BufferedWriter loops until the whole frame is
    # written, whereas an unbuffered write to a pipe may be partial and truncate it.
    reply = os.fdopen(reply_fd, "wb")

    def send(payload):
        data = json.dumps(payload).encode()
        reply.write(struct.pack(">I", len(data)) + data)
        reply.flush()

    send({"ready": True})
    for line in sys.stdin.buffer:
        try:
            request = json.loads(line)
            if not isinstance(request, dict) or "path" not in request:
                if follow is None:
                    raise LookupError("no follow function")
                payload = {"ok": follow(request)}
            else:
                extra = {"figures": True} if request.get("figures") is True else {}
                # #1864: a page range, two positive integers, first <= last.
                pages = request.get("pages")
                if isinstance(pages, list) and len(pages) == 2 and all(type(n) is int and n >= 1 for n in pages) and pages[0] <= pages[1]:
                    extra["pages"] = (pages[0], pages[1])
                payload = {"ok": function(request["path"], request["name"], **extra)}
        except BaseException:
            payload = {"error": True}
        try:
            send(payload)
        except (TypeError, ValueError):
            send({"error": True})
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
"#;
#[cfg(feature = "native-docling")]
struct Running(tokio::process::Child);
#[cfg(feature = "native-docling")]
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(pid) = self.0.id().and_then(|v| i32::try_from(v).ok()) {
            let _ = nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(pid),
                nix::sys::signal::Signal::SIGTERM,
            );
        }
    }
}
#[cfg(feature = "native-docling")]
#[tokio::test]
async fn native_binary_real_worker_and_graceful_shutdown() {
    use std::{process::Stdio, time::Duration};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    // No selector (the default now), the old native value, and an older .env's `python`: all
    // three get the native server; only the leftover `python` earns the warning first.
    for selector in [None, Some("rust"), Some("python")] {
        let root = tempfile::tempdir().unwrap();
        let path = planted(root.path());
        std::fs::write(root.path().join("isolated_worker.py"), WORKER_V2).unwrap();
        // The engine half the binary asks for (engine:raw, protocol v2: sizes, then the text slices the
        // policy asks for); the worker's PID travels in the page text.
        std::fs::write(
            root.path().join("engine.py"),
            r#"import os
_text = ''
def raw(path, name):
    global _text
    _text = 'synthetic pid=%d' % os.getpid()
    return {'page_count': 1, 'pages': {'1': {'length': len(_text), 'visible': len(_text.replace(' ', ''))}}}
def follow(request):
    if request == {'release': True}:
        return None
    if set(request) == {'text', 'chars'} and request['text'] == 1:
        return {'text': _text[:request['chars']]}
    raise ValueError('no such request')
"#,
        )
        .unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_noevia-docling"));
        match selector {
            Some(value) => command.env("NOEVIA_DOCLING_IMPL", value),
            None => command.env_remove("NOEVIA_DOCLING_IMPL"),
        };
        let mut child = Running(
            command
                .env("DOCLING_PORT", port.to_string())
                .env("PATH", path)
                .current_dir(root.path())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut lines = tokio::io::BufReader::new(child.0.stderr.take().unwrap()).lines();
        let mut first = vec![];
        for _ in 0..if selector == Some("python") { 2 } else { 1 } {
            first.push(
                tokio::time::timeout(Duration::from_secs(3), lines.next_line())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap_or_default(),
            );
        }
        let mut expected = vec![];
        if selector == Some("python") {
            expected.push(WARNING);
        }
        expected.push("Docling Rust front ready");
        assert_eq!(first, expected, "{selector:?}");
        let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        socket.write_all(b"POST /extract HTTP/1.0\r\nHost: localhost\r\nX-Document-Name: x.docx\r\nContent-Length: 1\r\n\r\nx").await.unwrap();
        let mut bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), socket.read_to_end(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        assert!(bytes.starts_with(b"HTTP/1.0 200"), "{selector:?}");
        let split = bytes.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
        let result: serde_json::Value = serde_json::from_slice(&bytes[split + 4..]).unwrap();
        assert_eq!(result["total"], 1, "{result}");
        let text = result["pages"][0]["text"].as_str().unwrap();
        let worker: i32 = text
            .strip_prefix("synthetic pid=")
            .unwrap()
            .parse()
            .unwrap();
        nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(i32::try_from(child.0.id().unwrap()).unwrap()),
            nix::sys::signal::Signal::SIGTERM,
        )
        .unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(3), child.0.wait())
            .await
            .unwrap()
            .unwrap()
            .success());
        assert!(
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(worker), None).is_err(),
            "warm worker outlived native parent"
        );
        assert!(
            !root.path().join("python-owner-started").exists(),
            "{selector:?}: the retired Python owner started"
        );
    }
}
