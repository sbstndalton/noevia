//! Rust-owned test oracle. Python is only the fixed loader for actual source.
use base64::{engine::general_purpose::STANDARD, Engine};
use js_json::JValue;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpStream, UdpSocket},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
pub type Error = Box<dyn std::error::Error>;
/// 34 before #1867, plus 22 page-range cases.
pub const CASES: usize = 56;
pub const REF: &str = "bbed9b8a5af9f66ea3133fd8ee5495013d11d6c7";
pub const HASHES: &[(&str, &str)] = &[
    (
        "server.py",
        "8289b863ca478b3d9414ff9253e665da36ed4e646b9b4a47d85bcc0b0f22f1f5",
    ),
    (
        "isolation.py",
        "ddcbf7ba223b9e1cb4277a87302fa023a17b40b7b68f40efa65fc845f45071b1",
    ),
    (
        "isolated_worker.py",
        "744d2cd0f59c43d9e082dc5869318ab8dd671563e67b9342383b7773f8f65cda",
    ),
    (
        "extract.py",
        "e435afadaf0df8a4364bd7028e33b871c94ee6451b9fc622611760b1a5e29937",
    ),
];
fn string(s: impl Into<String>) -> JValue {
    JValue::Str(s.into())
}
fn optional(s: Option<&str>) -> JValue {
    s.map(string).unwrap_or(JValue::Null)
}
/// The stand-in engine behind `engine:raw`.
const ENGINE: &str = r#"from fake_converter import extract as fake
_texts = {}
def raw(path, name, figures=False, pages=None):
    options = {}
    if figures:
        options['figures'] = True
    if pages:
        options['pages'] = tuple(pages)
    result = fake(path, name, **options)
    _texts.clear()
    _texts.update({p['number']: p['text'] for p in result['pages'] if p['text'].strip()})
    return {'page_count': result['total'], 'converted_pages': [], 'grouped_last': None,
            'pages': {str(n): {'length': len(t), 'visible': sum(1 for c in t if not c.isspace())}
                      for n, t in _texts.items()},
            'native': {} if str(name).lower().endswith('.pdf') else None,
            'pictures': 0 if figures else None}
def follow(request):
    if request == {'release': True}:
        _texts.clear()
        return None
    if set(request) == {'text', 'chars'} and request['text'] in _texts:
        return {'text': _texts[request['text']][:request['chars']]}
    raise ValueError('no such request')
"#;
/// A copy of noevia-services docling/isolated_worker.py (protocol v2: a request without a path goes to the
/// target module's `follow`), without its docstring. The pinned reference worker predates v2 and cannot
/// carry the follow-up requests of the native policy; the reference server keeps running the pinned one.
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
/// [`prepare`], then the protocol v2 worker in place of the pinned one: for the native server's
/// `engine:raw` target (the reference HTTP server keeps the pinned worker, so call [`prepare`] for it).
#[allow(dead_code)] // used by the native-policy qualification tests only
pub fn prepare_native(source: &Path, target: &Path) -> Result<Vec<String>, Error> {
    let formats = prepare(source, target)?;
    std::fs::write(target.join("isolated_worker.py"), WORKER_V2)?;
    Ok(formats)
}
pub fn prepare(source: &Path, target: &Path) -> Result<Vec<String>, Error> {
    for (name, expected) in HASHES {
        let bytes = std::fs::read(source.join(name))?;
        if format!("{:x}", Sha256::digest(&bytes)) != *expected {
            return Err(format!("source hash mismatch: {name}").into());
        }
    }
    let source_text = std::fs::read_to_string(source.join("extract.py"))?;
    let literal = source_text
        .split_once("SUPPORTED = {")
        .and_then(|(_, s)| s.split_once('}').map(|(s, _)| s))
        .ok_or("pinned SUPPORTED literal missing")?;
    let mut formats = Vec::new();
    for token in literal.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let value = token
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .ok_or("unsupported pinned literal")?;
        if !value.starts_with('.') || !value.chars().skip(1).all(|c| c.is_ascii_alphanumeric()) {
            return Err("unsupported pinned suffix".into());
        }
        formats.push(value.to_owned());
    }
    formats.sort();
    if formats.len() != 17 {
        return Err("pinned format count changed".into());
    }
    for name in [
        "server.py",
        "isolation.py",
        "isolated_worker.py",
        "fake_converter.py",
    ] {
        std::fs::copy(source.join(name), target.join(name))?;
    }
    let list = serde_json::to_string(&formats)?;
    std::fs::write(target.join("extract.py"),format!("from fake_converter import extract as fake\nSUPPORTED=set({list})\ndef extract(path,name,**options):\n result=fake(path,name,**options)\n result.pop('pid',None)\n return result\n"))?;
    // The same stand-in engine for the native policy (engine.py's protocol v2): its pages as the engine's
    // sizes (only pages with text, the input's own count, an empty text layer for PDFs, no pictures), and
    // `follow` answering the text slices the policy asks for.
    std::fs::write(target.join("engine.py"), ENGINE)?;
    Ok(formats)
}
// Fixed loader only: imports the pinned HTTP owner, binds before reporting ready,
// and keeps its lifetime tied to the Rust-owned stdin pipe. No cases/HTTP policy.
const LOADER: &str = "import sys,threading,socket\nsys.path.insert(0,sys.argv[1])\nimport server\nh=server.ThreadingHTTPServer(('127.0.0.1',0),server.Handler)\nthreading.Thread(target=h.serve_forever,daemon=True).start()\nsocket.socket(socket.AF_INET,socket.SOCK_DGRAM).sendto((str(h.server_address[1])+':'+str(sys.version_info.major)+'.'+str(sys.version_info.minor)).encode(),('127.0.0.1',int(sys.argv[2])))\ntry:sys.stdin.buffer.read()\nfinally:h.shutdown();h.server_close();server.runner.close()\n";
pub struct Server {
    child: Child,
    pub port: u16,
    pub production: bool,
}
impl Server {
    pub fn start(directory: &Path) -> Result<Self, Error> {
        let ready_socket = UdpSocket::bind("127.0.0.1:0")?;
        ready_socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut child = Command::new("python3")
            .args(["-c", LOADER])
            .arg(directory)
            .arg(ready_socket.local_addr()?.port().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let result = (|| {
            let mut bytes = [0u8; 64];
            let size = ready_socket.recv(&mut bytes)?;
            let ready = std::str::from_utf8(bytes.get(..size).ok_or("ready count")?)?;
            let (port, version) = ready
                .trim()
                .split_once(':')
                .ok_or("loader readiness missing")?;
            Ok::<_, Error>((port.parse()?, version == "3.12"))
        })();
        match result {
            Ok((port, production)) => Ok(Self {
                child,
                port,
                production,
            }),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}
#[allow(dead_code)] // used by the qualification tests, not by gen-fixtures
pub fn exchange(
    port: u16,
    method: &str,
    path: &str,
    length: Option<&str>,
    name: Option<&str>,
    data: &[u8],
) -> Result<JValue, Error> {
    exchange_pages(port, method, path, length, name, None, data)
}
/// #1867: with an `X-Document-Pages` header when `pages` is given.
pub fn exchange_pages(
    port: u16,
    method: &str,
    path: &str,
    length: Option<&str>,
    name: Option<&str>,
    pages: Option<&str>,
    data: &[u8],
) -> Result<JValue, Error> {
    let mut socket = TcpStream::connect(("127.0.0.1", port))?;
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    socket.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut header = format!("{method} {path} HTTP/1.0\r\nHost: localhost\r\n");
    if let Some(n) = length {
        header.push_str(&format!("Content-Length: {n}\r\n"));
    }
    if let Some(n) = name {
        header.push_str(&format!("X-Document-Name: {n}\r\n"));
    }
    if let Some(p) = pages {
        header.push_str(&format!("X-Document-Pages: {p}\r\n"));
    }
    header.push_str("\r\n");
    socket.write_all(header.as_bytes())?;
    socket.write_all(data)?;
    let mut reply = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        match socket.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if reply
                    .len()
                    .checked_add(n)
                    .is_none_or(|n| n > 4 * 1024 * 1024)
                {
                    return Err("oracle reply cap".into());
                }
                reply.extend_from_slice(chunk.get(..n).ok_or("read count")?);
            }
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => break,
            Err(e) => return Err(e.into()),
        }
    }
    let split = reply
        .windows(4)
        .position(|b| b == b"\r\n\r\n")
        .ok_or("HTTP delimiter missing")?;
    let headers = std::str::from_utf8(reply.get(..split).ok_or("headers missing")?)?;
    let body = reply
        .get(split.checked_add(4).ok_or("offset")?..)
        .ok_or("body missing")?;
    let status = headers
        .split_whitespace()
        .nth(1)
        .ok_or("status missing")?
        .parse::<u16>()?;
    let field = |key: &str| {
        headers
            .lines()
            .find_map(|l| {
                l.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map(|(_, v)| v.trim())
            })
            .ok_or("header missing")
    };
    let size = field("content-length")?.parse::<usize>()?;
    if body.len() != if method == "HEAD" { 0 } else { size } {
        return Err("incomplete HTTP response".into());
    }
    let kind = field("content-type")?;
    let body = if kind == "application/json" {
        js_json::parse(std::str::from_utf8(body)?).map_err(|_| "oracle JSON invalid")?
    } else {
        string(std::str::from_utf8(body)?)
    };
    Ok(JValue::obj([
        ("status", JValue::Num(f64::from(status))),
        ("type", string(kind)),
        ("body", body),
    ]))
}
pub fn generate(source: &Path, output: &Path) -> Result<(), Error> {
    let directory = tempfile::tempdir()?;
    let formats = prepare(source, directory.path())?;
    let server = Server::start(directory.path())?;
    if std::env::var("CI").is_ok() && !server.production {
        return Err("mandatory oracle interpreter must be Python3.12".into());
    }
    type Case = (
        &'static str,
        &'static str,
        Option<&'static str>,
        Option<String>,
        Vec<u8>,
    );
    let mut cases: Vec<Case> = vec![];
    macro_rules! case {
        ($m:expr,$p:expr,$l:expr,$n:expr,$d:expr) => {
            cases.push(($m, $p, $l, $n.map(str::to_owned), $d.to_vec()));
        };
    }
    case!("GET", "/health", None, None::<&str>, b"");
    case!("GET", "//health", None, None::<&str>, b"");
    case!("GET", "/health?x=1", None, None::<&str>, b"");
    case!("POST", "/unknown", None, None::<&str>, b"");
    case!("POST", "/extract", None, Some("x.md"), b"");
    case!("POST", "/extract", Some("26214401"), Some("x.md"), b"");
    case!("POST", "/extract", Some("1"), None::<&str>, b"");
    case!("POST", "/extract", Some("1"), Some("x/y.md"), b"");
    case!("POST", "/extract", Some("1"), Some("x\\y.md"), b"");
    cases.push(("POST", "/extract", Some("1"), Some("x".repeat(201)), vec![]));
    cases.push((
        "POST",
        "/extract",
        Some("1"),
        Some("x".repeat(200)),
        b"x".to_vec(),
    ));
    case!("POST", "/extract", Some("1"), Some("x.zip"), b"x");
    case!("POST", "/extract", Some("1"), Some("x.md "), b"x");
    case!("POST", "/extract", Some("+1"), Some("x.DOCX"), b"x");
    case!(
        "POST",
        "/extract",
        Some("1_0"),
        Some("x.docx"),
        b"abcdefghij"
    );
    case!("POST", "/extract", Some("4"), Some("x.docx"), b"BOOM");
    // #1711: Markdown is read as text by core and is not a Docling input.
    case!("POST", "/extract", Some("1"), Some("x.md"), b"x");
    for suffix in formats {
        cases.push((
            "POST",
            "/extract",
            Some("1"),
            Some(format!("x{suffix}")),
            b"x".to_vec(),
        ));
    }
    // #1867: page ranges (X-Document-Pages), PDFs only, and the ranged body cap.
    let mut ranged: Vec<(Option<&'static str>, &'static str, &'static str)> = vec![];
    for pages in [
        "1-3",
        " 2-2 ",
        "1-200",
        "999801-999801",
        "",
        "0-1",
        "3-2",
        "1-201",
        "a-b",
        "7",
        "-3",
        "1-2-3",
        "+1-2",
        "1 -2",
        "1234567-1234568",
        "\u{663}-\u{664}",
    ] {
        ranged.push((Some("1"), "x.pdf", pages));
    }
    ranged.push((Some("1"), "x.PDF", "4-5"));
    ranged.push((Some("1"), "x.docx", "1-2"));
    ranged.push((Some("1"), "x.pdf ", "1-2"));
    ranged.push((Some("26214401"), "x.pdf", ""));
    ranged.push((Some("100663297"), "x.pdf", "1-2"));
    ranged.push((None, "x.pdf", "1-2"));
    let mut rows = vec![];
    let mut push = |method: &str,
                    path: &str,
                    length: Option<&str>,
                    name: Option<&str>,
                    pages: Option<&str>,
                    data: &[u8]|
     -> Result<(), Error> {
        let mut expected = exchange_pages(server.port, method, path, length, name, pages, data)?;
        // #3097: the retired Python server echoed arbitrary suffixes in 415 replies; the native
        // contract only echoes an ASCII alphanumeric extension of at most 16 characters.
        if expected.get("status").as_num() == Some(415.0) {
            if let Some(err) = expected.get("body").get("error").as_str() {
                if let Some(rest) = err
                    .strip_prefix("This worker cannot read .")
                    .and_then(|s| s.strip_suffix('.'))
                {
                    let safe = (1..=16).contains(&rest.len())
                        && rest.bytes().all(|b| b.is_ascii_alphanumeric());
                    if !safe {
                        expected = JValue::obj([
                            ("status", JValue::Num(415.0)),
                            ("type", string("application/json")),
                            (
                                "body",
                                JValue::obj([(
                                    "error",
                                    string("This worker cannot read this file format."),
                                )]),
                            ),
                        ]);
                    }
                }
            }
        }
        rows.push(JValue::obj([
            ("method", string(method)),
            ("path", string(path)),
            ("length", optional(length)),
            ("name", optional(name)),
            ("pages", optional(pages)),
            ("data", string(STANDARD.encode(data))),
            ("expected", expected),
        ]));
        Ok(())
    };
    for (method, path, length, name, data) in cases {
        push(method, path, length, name.as_deref(), None, &data)?;
    }
    for (length, name, pages) in ranged {
        let data: &[u8] = if length == Some("1") { b"x" } else { b"" };
        push("POST", "/extract", length, Some(name), Some(pages), data)?;
    }
    if rows.len() != CASES {
        return Err("oracle case count changed".into());
    }
    let fixture = JValue::obj([
        ("services", string(REF)),
        (
            "sources",
            JValue::obj(HASHES.iter().map(|(n, h)| (*n, string(*h)))),
        ),
        ("cases", JValue::Arr(rows)),
    ]);
    let text = js_json::stringify_pretty(&fixture).ok_or("oracle serialization failed")?;
    std::fs::write(output, format!("{text}\n"))?;
    println!("actual Python Docling HTTP goldens: {CASES}");
    Ok(())
}
