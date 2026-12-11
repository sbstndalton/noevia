#!/usr/bin/env python3
"""The agent's only door to the home model router. Runs OUTSIDE the agent's machine.

The router (llama.cpp router mode) loads whatever model a request names and holds one at a time, and the
same port carries load/unload/slot actions. So the agent never reaches it directly. This gate:
  - forwards only GET /v1/models, GET /props, GET /health and POST /v1/chat/completions;
  - can_swap=false, autoload=false, max_swaps_per_hour=0, and these cannot be configured otherwise: a request
    naming any model but the one ALREADY loaded (or "home", meaning that one) is answered 409 and goes no
    further; what is forwarded names the loaded model and carries autoload=false;
  - copies only known request fields (no slot ids or other server knobs), and caps the output length;
  - rebuilds every message from known keys; content is text, or images given in the request itself (data:
    URIs). The router fetches an http image address itself, from this host, so no address of any kind is passed
    on (nor a "$ref" to a schema elsewhere);
  - allows one agent request at a time, waits while someone else is generating, and has a daily cap;
  - answers 503 while any pause file exists (engine windows, owner pause), and, when a watcher must be alive
    (GATE_HEARTBEAT_FILE), unless that watcher is; a pause cuts a request that is already running, streamed or
    not;
  - treats "cannot tell whether others are generating" as busy;
  - holds the router key itself (GATE_UPSTREAM_KEY_FILE); the caller's own headers are never passed on;
  - writes one JSON line per request (time, client, path, model, status, token counts) and never any text
    from a request or an answer.
Two ways to listen:
  - a unix socket (GATE_SOCKET), for a VM on this machine: file permissions decide who may connect;
  - one TCP address (GATE_LISTEN=ADDRESS:PORT, the WireGuard address), for clients elsewhere: every request
    must carry that client's own key. GATE_CLIENT_KEY_FILE holds one "name key" line per client (a lone key is
    the client called "client"). None of them is the router's key.
Standard library only.
"""

import hmac
import http.client
import http.server
import ipaddress
import json
import os
import re
import socket
import socketserver
import sys
import threading
import time
import urllib.parse

ALLOWED_FIELDS = (
    "messages", "tools", "tool_choice", "parallel_tool_calls", "temperature", "top_p", "top_k", "min_p",
    "max_tokens", "max_completion_tokens", "stream", "stream_options", "stop", "response_format",
    "presence_penalty", "frequency_penalty", "repeat_penalty", "repetition_penalty", "seed",
    "reasoning_effort", "reasoning_format", "chat_template_kwargs", "thinking_budget_tokens",
)
MAX_BODY = 16 * 1024 * 1024
ALIAS = "home"  # the name a client may use for "whatever is loaded"
# An image carried inside the request: nothing to fetch.
DATA_IMAGE = re.compile(r"data:image/[a-z0-9.+-]{1,32};base64,[A-Za-z0-9+/]*={0,2}")
CONTENT_LENGTH = re.compile(r"[0-9]{1,8}")
POLICY = {"can_swap": False, "autoload": False, "max_swaps_per_hour": 0}
KNOWN_PATHS = ("/health", "/v1/models", "/models", "/props", "/v1/chat/completions")


def check_policy(env):
    for name, fixed in (("GATE_CAN_SWAP", "false"), ("GATE_AUTOLOAD", "false"), ("GATE_MAX_SWAPS_PER_HOUR", "0")):
        if env.get(name, fixed).strip().lower() != fixed:
            raise SystemExit("%s must be %s: this gate cannot load or swap models" % (name, fixed))


def client_keys(path):
    """{key: client name} from a file of "name key" lines."""
    problem = "GATE_LISTEN needs GATE_CLIENT_KEY_FILE with one key of at least 32 characters per client"
    try:
        with open(path, encoding="ascii") as fh:
            lines = [line.split() for line in fh if line.strip() and not line.lstrip().startswith("#")]
    except (OSError, ValueError):
        raise SystemExit(problem) from None
    keys = {}
    for parts in lines:
        name, key = parts if len(parts) == 2 else ("client", parts[0]) if len(parts) == 1 else ("", "")
        if not re.fullmatch(r"[A-Za-z0-9_-]{1,32}", name) or len(key) < 32 or key in keys or name in keys.values():
            raise SystemExit(problem + " (names and keys must differ)")
        keys[key] = name
    if not keys:
        raise SystemExit(problem)
    return keys


def listen_address(text):
    """("10.0.0.1", 18098) from "10.0.0.1:18098"; None when unset. Never every interface."""
    if not text:
        return None
    host, _, port = text.rpartition(":")
    try:
        address = ipaddress.IPv4Address(host)
        number = int(port)
    except ValueError:
        raise SystemExit("GATE_LISTEN must be IPV4-ADDRESS:PORT") from None
    if address.is_unspecified or not 0 <= number < 65536:
        raise SystemExit("GATE_LISTEN must name one address, not every interface")
    return str(address), number


class Config:
    def __init__(self, env=None):
        env = os.environ if env is None else env
        check_policy(env)
        self.listen = env.get("GATE_SOCKET", "/run/home-agent/gate.sock")
        url = urllib.parse.urlsplit(env.get("GATE_UPSTREAM", ""))
        if url.scheme != "http":
            raise SystemExit("GATE_UPSTREAM must be set, to http:// (the router is on this machine)")
        self.host, self.port = url.hostname, url.port or 80
        self.tcp = listen_address(env.get("GATE_LISTEN", ""))
        self.clients = client_keys(env.get("GATE_CLIENT_KEY_FILE", "")) if self.tcp else {}
        self.heartbeat = env.get("GATE_HEARTBEAT_FILE", "")
        self.heartbeat_max = float(env.get("GATE_HEARTBEAT_MAX_S", "60"))
        self.pause_files = [p for p in env.get("GATE_PAUSE_FILES", "").split(":") if p]
        self.max_tokens = int(env.get("GATE_MAX_TOKENS", "8192"))
        self.daily_requests = int(env.get("GATE_DAILY_REQUESTS", "1500"))
        self.busy_wait = float(env.get("GATE_BUSY_WAIT_S", "120"))
        self.timeout = float(env.get("GATE_UPSTREAM_TIMEOUT_S", "900"))
        self.pause_poll = float(env.get("GATE_PAUSE_POLL_S", "1"))
        # Only used after the router starts asking for a key. It stays on this side of the wall.
        self.key_file = env.get("GATE_UPSTREAM_KEY_FILE", "")

    def connection(self, timeout):
        return http.client.HTTPConnection(self.host, self.port, timeout=timeout)

    def paused(self):
        found = next((p for p in self.pause_files if os.path.exists(p)), None)
        if found:
            return found
        if self.heartbeat:
            try:
                age = abs(time.time() - os.stat(self.heartbeat).st_mtime)
            except OSError:
                return "no watcher heartbeat"
            if age > self.heartbeat_max:
                return "watcher heartbeat is old"
        return None

    def auth(self):
        if not self.key_file:
            return {}
        with open(self.key_file, encoding="ascii") as fh:
            return {"Authorization": "Bearer " + fh.read().strip()}


class Budget:
    def __init__(self, limit):
        self.limit, self.day, self.used, self.lock = limit, None, 0, threading.Lock()

    def take(self):
        with self.lock:
            today = time.strftime("%Y-%m-%d", time.gmtime())
            if today != self.day:
                self.day, self.used = today, 0
            if self.used >= self.limit:
                return False
            self.used += 1
            return True


def upstream_json(cfg, path, timeout=10):
    conn = cfg.connection(timeout)
    try:
        conn.request("GET", path, headers=cfg.auth())
        resp = conn.getresponse()
        body = resp.read(4 * 1024 * 1024)
        return json.loads(body) if resp.status == 200 else None
    finally:
        conn.close()


def loaded_model(cfg):
    """The one chat model the router currently holds, or None. Never causes a load."""
    data = upstream_json(cfg, "/v1/models")
    models = data.get("data") if isinstance(data, dict) else None
    for model in models if isinstance(models, list) else []:
        if not isinstance(model, dict) or not isinstance(model.get("status"), dict):
            continue
        if model["status"].get("value") == "loaded" and isinstance(model.get("id"), str):
            return model
    return None


def others_busy(cfg, model_id):
    """True unless the router clearly says nobody is generating."""
    try:
        slots = upstream_json(cfg, "/slots?" + urllib.parse.urlencode({"model": model_id, "autoload": "false"}))
    except (OSError, ValueError, http.client.HTTPException):
        return True
    if not isinstance(slots, list):
        return True
    return any(not isinstance(s, dict) or s.get("is_processing") is not False for s in slots)


def named_another(wanted, model_id):
    return wanted not in (None, "", ALIAS, model_id)


def token_counts(tail):
    """(prompt, completion) from the end of an answer. Text inside a JSON string has its quotes escaped, so it
    cannot pass for these fields."""
    found = []
    for names in ((b"prompt_tokens", b"prompt_n"), (b"completion_tokens", b"predicted_n")):
        values = []
        for name in names:
            values = values or re.findall(rb'(?<!\\)"' + name + rb'"\s*:\s*(\d{1,9})', tail)
        found.append(int(values[-1]) if values else None)
    return tuple(found)


class Unsafe(ValueError):
    """A request the gate will not pass on. The message is fixed text, never taken from the request."""


def clean_part(part):
    """One piece of a message's content: text, or an image that is already inside the request."""
    if not isinstance(part, dict):
        raise Unsafe("a content part must be an object")
    kind = part.get("type")
    if kind == "text" and isinstance(part.get("text"), str):
        return {"type": "text", "text": part["text"]}
    if kind == "image_url":
        image = part.get("image_url")
        url = image.get("url") if isinstance(image, dict) else image
        if isinstance(url, str) and DATA_IMAGE.fullmatch(url):
            return {"type": "image_url", "image_url": {"url": url}}
        raise Unsafe("images must be data: URIs; the gate passes on no address")
    raise Unsafe("only text and data: image content is allowed")


def clean_message(message):
    if not isinstance(message, dict) or not isinstance(message.get("role"), str):
        raise Unsafe("every message needs a role")
    out = {"role": message["role"]}
    if "content" in message:
        content = message["content"]
        if isinstance(content, list):
            content = [clean_part(part) for part in content]
        elif not (content is None or isinstance(content, str)):
            raise Unsafe("content must be text or a list of parts")
        out["content"] = content
    for name in ("name", "tool_call_id", "reasoning_content"):
        if isinstance(message.get(name), str):
            out[name] = message[name]
    calls = message.get("tool_calls")
    if calls:
        if not isinstance(calls, list):
            raise Unsafe("tool_calls must be a list")
        out["tool_calls"] = []
        for call in calls:
            function = call.get("function") if isinstance(call, dict) else None
            if not isinstance(function, dict) or not isinstance(function.get("name"), str) \
                    or not isinstance(function.get("arguments", ""), str):
                raise Unsafe("a tool call needs a function name and string arguments")
            kept = {"type": "function",
                    "function": {"name": function["name"], "arguments": function.get("arguments", "")}}
            if isinstance(call.get("id"), str):
                kept["id"] = call["id"]
            out["tool_calls"].append(kept)
    return out


def remote_ref(value):
    """True if a JSON schema anywhere inside points outside itself: that too could be fetched."""
    stack = [value]
    while stack:
        item = stack.pop()
        if isinstance(item, dict):
            ref = item.get("$ref", "#")
            if not (isinstance(ref, str) and ref.startswith("#")):
                return True
            stack.extend(item.values())
        elif isinstance(item, list):
            stack.extend(item)
    return False


def clean_request(raw, model_id, max_tokens):
    """Rebuild the chat request from allowed fields only."""
    data = json.loads(raw)
    if not isinstance(data, dict) or not isinstance(data.get("messages"), list):
        raise ValueError("messages must be a list")
    out = {k: data[k] for k in ALLOWED_FIELDS if k in data}
    out["messages"] = [clean_message(m) for m in data["messages"]]
    if remote_ref([out.get("tools"), out.get("response_format")]):
        raise Unsafe("a schema may refer only to itself")
    out["model"] = model_id
    wanted = [v for k in ("max_tokens", "max_completion_tokens") for v in [out.pop(k, None)]
              if isinstance(v, int) and not isinstance(v, bool) and v > 0]
    out["max_tokens"] = min(wanted + [max_tokens])
    return json.dumps(out).encode()


def make_handler(cfg):
    one_at_a_time = threading.BoundedSemaphore(1)
    budgets = {name: Budget(cfg.daily_requests) for name in [*cfg.clients.values(), "local"]}

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        timeout = 120

        client = "local"

        def address_string(self):
            return "agent"

        def parse_request(self):
            if not super().parse_request():
                return False
            if not cfg.clients:
                return True
            given = self.headers.get("Authorization", "").encode("utf-8", "replace")
            self.client = None
            for key, name in cfg.clients.items():
                if hmac.compare_digest(given, ("Bearer " + key).encode()):
                    self.client = name
            if self.client:
                return True
            self.drain()
            self.refuse(401, "a key is required")
            return False

        def log_message(self, fmt, *args):
            pass  # the standard lines quote the request line, which a client controls; record() is the log

        def record(self, status, model=None, tokens=(None, None)):
            path = urllib.parse.urlsplit(getattr(self, "path", "")).path
            line = {"t": time.strftime("%FT%TZ", time.gmtime()), "client": self.client or "unknown",
                    "path": path if path in KNOWN_PATHS else "other", "model": model, "status": status,
                    "prompt_tokens": tokens[0], "completion_tokens": tokens[1]}
            sys.stderr.write(json.dumps(line) + "\n")
            sys.stderr.flush()

        def reply(self, status, obj, retry=None, model=None):
            self.record(status, model)
            body = json.dumps(obj).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            if retry:
                self.send_header("Retry-After", str(retry))
            self.end_headers()
            self.wfile.write(body)
            self.close_connection = True

        def refuse(self, status, message, retry=None, model=None):
            self.reply(status, {"error": {"message": message, "code": status}}, retry, model)

        def drain(self):
            # Read the body first: hanging up with it unread can lose the answer on the way back.
            length = self.headers.get("Content-Length", "")
            if CONTENT_LENGTH.fullmatch(length) and int(length) <= MAX_BODY:
                self.rfile.read(int(length))

        def deny(self):
            self.drain()
            self.refuse(403, "not allowed through the model gate")

        def do_GET(self):
            split = urllib.parse.urlsplit(self.path)
            path = split.path
            if path not in ("/health", "/v1/models", "/models", "/props"):
                return self.refuse(403, "not allowed through the model gate")
            try:
                model = loaded_model(cfg)
            except (OSError, ValueError, http.client.HTTPException):
                return self.refuse(503, "home model router unreachable", 60)
            paused = cfg.paused()
            for wanted in urllib.parse.parse_qs(split.query).get("model", []):
                if named_another(wanted, model and model["id"]):
                    return self.refuse(409, "that model is not loaded, and this gate never loads one")
            if path == "/health":
                if paused or not model:
                    return self.refuse(503, "home model not available right now", 300)
                return self.reply(200, {"status": "ok", **POLICY})
            # Only the loaded model is ever listed (under "home" and its own name), without server paths or
            # start arguments.
            slim = []
            if model:
                meta = model.get("meta") or {}
                slim = [{"id": name, "object": "model", "owned_by": "home", "context_length": meta.get("n_ctx"),
                         "meta": {"n_ctx": meta.get("n_ctx")}, "status": {"value": "loaded"}}
                        for name in (ALIAS, model["id"])]
            if path == "/props":
                n_ctx = slim[0]["context_length"] if slim else 0
                return self.reply(200, {"model_alias": ALIAS if slim else "",
                                        "default_generation_settings": {"n_ctx": n_ctx}})
            return self.reply(200, {"object": "list", "data": slim})

        def do_POST(self):
            if urllib.parse.urlsplit(self.path).path != "/v1/chat/completions":
                return self.deny()
            length = self.headers.get("Content-Length", "")
            if not CONTENT_LENGTH.fullmatch(length) or not 0 < int(length) <= MAX_BODY \
                    or self.headers.get("Transfer-Encoding"):
                return self.refuse(411, "a Content-Length within bounds is required")
            raw = self.rfile.read(int(length))
            if cfg.paused():
                return self.refuse(503, "the home model is reserved by another job; try again later", 300)
            if not one_at_a_time.acquire(timeout=cfg.busy_wait):
                return self.refuse(429, "one agent request at a time", 30)
            try:
                self.forward(raw)
            finally:
                one_at_a_time.release()

        do_PUT = do_DELETE = do_PATCH = do_HEAD = do_OPTIONS = deny

        def forward(self, raw):
            try:
                model = loaded_model(cfg)
            except (OSError, ValueError, http.client.HTTPException):  # a bad certificate is both OS and Value error
                return self.refuse(503, "home model router unreachable", 60)
            if not model:
                return self.refuse(503, "no home model is loaded", 120)
            try:
                asked = json.loads(raw)
                body = clean_request(raw, model["id"], cfg.max_tokens)
            except Unsafe as why:
                return self.refuse(400, str(why), model=model["id"])
            except (ValueError, RecursionError):
                return self.refuse(400, "bad chat request")
            if named_another(asked.get("model"), model["id"]):
                return self.refuse(409, "that model is not loaded, and this gate never loads one", model=model["id"])
            deadline = time.monotonic() + cfg.busy_wait
            while others_busy(cfg, model["id"]):
                if time.monotonic() >= deadline:
                    return self.refuse(503, "the home model is busy with other work", 60)
                time.sleep(2)
            if cfg.paused():
                return self.refuse(503, "the home model is reserved by another job; try again later", 300)
            # The wait may have been long: still the same model, or nothing is sent.
            try:
                now_loaded = loaded_model(cfg)
            except (OSError, ValueError, http.client.HTTPException):
                now_loaded = None
            if not now_loaded or now_loaded["id"] != model["id"]:
                return self.refuse(503, "the loaded model changed while waiting; try again", 60)
            if not budgets[self.client].take():
                return self.refuse(429, "daily request limit for this client is used up", 3600, model["id"])
            self.relay(model["id"], body)

        def relay(self, model_id, body):
            """Send the request up and the answer back, hanging up on the router the moment a pause appears."""
            conn = cfg.connection(cfg.timeout)
            sent, status, tail = False, 502, b""
            wire, done, cut = None, threading.Event(), threading.Event()

            def watch():
                while not done.wait(cfg.pause_poll):
                    if cfg.paused():
                        cut.set()
                        try:
                            wire.shutdown(socket.SHUT_RDWR)  # llama.cpp drops the task when its client goes
                        except OSError:
                            pass
                        return

            try:
                headers = {"Content-Type": "application/json", **cfg.auth()}
                conn.request("POST", "/v1/chat/completions?autoload=false", body, headers)
                wire = conn.sock.dup()
                watcher = threading.Thread(target=watch, daemon=True)
                watcher.start()
                resp = conn.getresponse()
                status = resp.status
                self.send_response(resp.status)
                self.send_header("Content-Type", resp.getheader("Content-Type", "application/json"))
                self.send_header("Connection", "close")
                self.end_headers()
                sent = True
                self.close_connection = True
                while not cut.is_set():
                    chunk = resp.read1(65536)
                    if not chunk:
                        break
                    if cfg.paused():
                        cut.set()
                        break  # a window opened: drop the stream so the engine can be taken
                    tail = (tail + chunk)[-8192:]
                    self.wfile.write(chunk)
                    self.wfile.flush()
            except (OSError, http.client.HTTPException):
                self.close_connection = True
                if not sent and not cut.is_set():
                    return self.refuse(502, "home model request failed", model=model_id)
            finally:
                done.set()
                conn.close()
                if wire is not None:
                    wire.close()
            if cut.is_set():
                if not sent:
                    return self.refuse(503, "the home model is reserved by another job; try again later", 300, model_id)
                status = "paused"
            self.record(status, model_id, token_counts(tail))

    return Handler


class UnixServer(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    daemon_threads = True


class TcpServer(socketserver.ThreadingMixIn, socketserver.TCPServer):
    daemon_threads = True
    allow_reuse_address = True


def serve(cfg):
    if cfg.tcp:
        return TcpServer(cfg.tcp, make_handler(cfg))
    if os.path.exists(cfg.listen):
        os.unlink(cfg.listen)
    old = os.umask(0o117)  # rw for owner and group only
    try:
        server = UnixServer(cfg.listen, make_handler(cfg))
    finally:
        os.umask(old)
    return server


if __name__ == "__main__":
    socket.setdefaulttimeout(None)
    config = Config()
    with serve(config) as srv:
        sys.stderr.write("gate listening on %s -> %s:%s\n" % (
            "%s:%d" % config.tcp if config.tcp else config.listen, config.host, config.port))
        srv.serve_forever()
