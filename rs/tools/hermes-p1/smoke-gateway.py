"""Requests for smoke-gateway.sh: synthetic accounts A and B against the real gateway and real instances."""
import json
import sys
import time
import urllib.error
import urllib.request

BASE = "http://127.0.0.1:%s/hermes" % sys.argv[1]
A, B = "qa-hermes-a", "qa-hermes-b"
passed = failed = 0


def call(user, method, path, body=None, extra=None, csrf=True):
    r = urllib.request.Request(BASE + path, method=method, data=None if body is None else json.dumps(body).encode())
    if user:
        r.add_header("Cookie", "cowork_session=s-%s; cowork_csrf=c-%s" % (user, user))
        r.add_header("Origin", "https://qa.noevia.test")
        if csrf:
            r.add_header("X-CSRF-Token", "c-" + user)
    if body is not None:
        r.add_header("Content-Type", "application/json")
    for k, v in (extra or {}).items():
        r.add_header(k, v)
    try:
        with urllib.request.urlopen(r, timeout=90) as x:
            return x.status, x.read().decode(), x.headers
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(), e.headers
    except OSError as e:
        return 0, str(e), {}


def t(want, got, label):
    global passed, failed
    if want == got:
        passed += 1
        print("ok   ", label, "(%s)" % (got,))
    else:
        failed += 1
        print("FAIL ", label, "want %s got %s" % (want, got))


def need(status, answer, label):
    """A step later checks depend on: stop with the answer when it is not what was expected."""
    code, body, headers = answer
    t(status, code, label)
    if code != status:
        sys.exit("stopped: " + body[:300])
    return body, headers


for _ in range(90):
    if call(A, "GET", "/v1/capabilities")[0] == 200 and call(B, "GET", "/v1/capabilities")[0] == 200:
        break
    time.sleep(2)
need(200, call(A, "GET", "/v1/capabilities"), "A reaches A's instance")
need(200, call(B, "GET", "/v1/capabilities"), "B reaches B's instance")
t(401, call(None, "GET", "/api/sessions")[0], "no credential: list")
t(401, call(None, "POST", "/v1/runs", {"input": "x"})[0], "no credential: run")
t(403, call(A, "POST", "/api/sessions", {}, csrf=False)[0], "write without CSRF")

body, _ = need(201, call(A, "POST", "/api/sessions", {"title": "synthetic-gateway"}), "A creates a session")
sid = json.loads(body)["session"]["id"]
t(200, call(A, "GET", "/api/sessions/" + sid)[0], "A reads it")
t(200, call(A, "GET", "/api/sessions/%s/messages" % sid)[0], "A reads its messages")
t(200, call(A, "POST", "/api/sessions/%s/chat" % sid, {"message": "hello"})[0], "A chats in it")
body, headers = need(200, call(A, "POST", "/api/sessions/%s/chat/stream" % sid, {"message": "hello"}), "A streams a turn")
t("text/event-stream", headers.get("Content-Type", "").split(";")[0], "as an event stream")
t(True, "event: done" in body, "the stream reaches its end")
t(True, headers.get("X-Hermes-Session-Key") is None, "the echoed session key is not passed back")
run = next(json.loads(l[5:])["run_id"] for l in body.splitlines() if l.startswith("data:") and '"run_id"' in l)
body, _ = need(202, call(A, "POST", "/v1/runs", {"input": "hello"}), "A starts a run")
run2 = json.loads(body)["run_id"]
t(200, call(A, "GET", "/v1/runs/" + run2)[0], "A reads that run")
t(200, call(A, "GET", "/v1/runs/%s/events" % run2)[0], "A reads that run's events")
body, _ = need(200, call(A, "POST", "/v1/responses", {"input": "hello"}), "A creates a response")
resp = json.loads(body)["id"]
t(200, call(A, "GET", "/v1/responses/" + resp)[0], "A reads the response")
_, headers = need(200, call(A, "POST", "/v1/chat/completions", {"messages": [{"role": "user", "content": "hello"}]}),
                  "A chat completion")
cid = headers.get("X-Hermes-Session-Id")
t(200, call(A, "GET", "/api/sessions/%s" % cid)[0], "A owns the completion's session")
body, _ = need(201, call(A, "POST", "/api/sessions/%s/fork" % sid, {}), "A forks the session")
fork = json.loads(body)["session"]["id"]
t(200, call(A, "GET", "/api/sessions/" + fork)[0], "A reads the fork")

for method, path, payload in [
    ("GET", "/api/sessions/" + sid, None), ("GET", "/api/sessions/%s/messages" % sid, None),
    ("PATCH", "/api/sessions/" + sid, {"title": "taken"}), ("DELETE", "/api/sessions/" + sid, None),
    ("POST", "/api/sessions/%s/fork" % sid, {}), ("POST", "/api/sessions/%s/chat" % sid, {"message": "x"}),
    ("GET", "/api/sessions/" + cid, None), ("GET", "/api/sessions/" + fork, None),
    ("GET", "/v1/runs/" + run, None), ("GET", "/v1/runs/" + run2, None), ("GET", "/v1/runs/%s/events" % run2, None),
    ("POST", "/v1/runs/%s/stop" % run2, {}), ("POST", "/v1/runs/%s/steer" % run2, {"text": "x"}),
    ("POST", "/v1/runs/%s/approval" % run2, {"request_id": "q", "execution_generation": 1, "choice": "once"}),
    ("GET", "/v1/responses/" + resp, None), ("DELETE", "/v1/responses/" + resp, None),
    ("POST", "/v1/runs", {"input": "x", "session_id": sid}),
    ("POST", "/v1/responses", {"input": "x", "previous_response_id": resp}),
]:
    label = path.replace(sid, "<A session>").replace(cid, "<A completion>").replace(fork, "<A fork>")
    label = label.replace(run2, "<A run>").replace(run, "<A stream run>").replace(resp, "<A response>")
    t(404, call(B, method, path, payload)[0], "B refused: %s %s" % (method, label))
t(404, call(B, "POST", "/v1/chat/completions", {"messages": [{"role": "user", "content": "x"}]},
            extra={"X-Hermes-Session-Id": sid})[0], "B refused: continues A's session by header")
t(False, sid in call(B, "GET", "/api/sessions")[1], "B's listing lacks A's session")
code, body, _ = call(A, "GET", "/api/sessions/" + sid)
t((200, True), (code, "synthetic-gateway" in body), "A's session is unchanged")
for header in ("X-Hermes-Session-Key", "X-MCP-Scope", "X_Noevia_User"):
    t(400, call(A, "GET", "/api/sessions", extra={header: "x"})[0], "client " + header)
t(404, call(A, "GET", "/p/default/api/sessions")[0], "client profile prefix")
t(400, call(A, "POST", "/v1/runs", {"input": "x", "model": "another"})[0], "client model choice")
t(400, call(A, "POST", "/v1/runs", {"input": "x", "provider": "another"})[0], "client provider choice")
t(200, call(A, "DELETE", "/api/sessions/" + fork)[0], "A deletes the fork")
t(404, call(A, "GET", "/api/sessions/" + fork)[0], "it is gone")
print("passed %d, failed %d" % (passed, failed))
sys.exit(1 if failed else 0)
