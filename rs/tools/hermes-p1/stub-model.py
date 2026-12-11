# A scripted stand-in for a model, run on an instance's own loopback (offline checks only). A user message
# holding `CALL {"tool":..,"args":..}` asks Hermes for that tool call; the tool result is echoed back.
import json, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
def text_of(m):
    c = m.get("content")
    if isinstance(c, list): return " ".join(str(x.get("text", "")) for x in c if isinstance(x, dict))
    return str(c or "")
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        self.reply({"object": "list", "data": [{"id": "synthetic-model", "object": "model", "context_length": 131072}]})
    def reply(self, obj):
        b = json.dumps(obj).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
        msgs = body.get("messages", [])
        last = msgs[-1] if msgs else {}
        call = None
        if last.get("role") == "tool":
            content = "TOOLRESULT " + text_of(last)[:1500]
        else:
            words = text_of(last)
            if "CALL " in words:
                spec = json.loads(words.split("CALL ", 1)[1].strip())
                call = {"id": "call_%d" % time.time_ns(), "type": "function",
                        "function": {"name": spec["tool"], "arguments": json.dumps(spec["args"])}}
            content = "" if call else "ok"
        msg = {"role": "assistant", "content": content}
        if call: msg["tool_calls"] = [call]
        finish = "tool_calls" if call else "stop"
        base = {"id": "x", "model": "synthetic-model", "created": int(time.time())}
        usage = {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        if not body.get("stream"):
            return self.reply({**base, "object": "chat.completion", "usage": usage,
                               "choices": [{"index": 0, "message": msg, "finish_reason": finish}]})
        delta = dict(msg)
        if call: delta["tool_calls"] = [{**call, "index": 0}]
        self.send_response(200); self.send_header("Content-Type", "text/event-stream"); self.end_headers()
        for d, f in ((delta, None), ({}, finish)):
            chunk = {**base, "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": d, "finish_reason": f}]}
            self.wfile.write(("data: %s\n\n" % json.dumps(chunk)).encode())
        self.wfile.write(("data: %s\n\ndata: [DONE]\n\n" % json.dumps({**base, "object": "chat.completion.chunk", "choices": [], "usage": usage})).encode())
        self.close_connection = True
ThreadingHTTPServer(("127.0.0.1", 9999), H).serve_forever()
