"""noevia-workspace (P0b): pre_tool_call policy, config/plugin only, no Hermes core edits.
1. File tools may only touch paths inside NOEVIA_WORKSPACE (default /workspace); .env files are refused.
2. Per-turn web budget: at most NOEVIA_MAX_SEARCH (default 2) web_search calls and NOEVIA_MAX_EXTRACT
   (default 1) page fetches per user turn. Over budget the call is blocked with an "answer now" message,
   which stops the search loop (E05 took 7 searches / 61 s before). Searches + fetches together are capped at
   NOEVIA_MAX_WEB (default 2); the last allowed web result gets an "answer now" note (transform_tool_result)."""
import os, threading, time
from typing import Any, Optional

ROOT = os.path.realpath(os.environ.get("NOEVIA_WORKSPACE", "/workspace"))
FILE_TOOLS = {"read_file": ("path",), "write_file": ("path",), "patch": ("path",), "search_files": ("path",)}
SEARCH_TOOLS = {"web_search"}
FETCH_TOOLS = {"web_extract", "mcp__noevia__web_fetch", "mcp_noevia_web_fetch", "web_fetch"}
MAX_SEARCH = int(os.environ.get("NOEVIA_MAX_SEARCH", "2"))
MAX_EXTRACT = int(os.environ.get("NOEVIA_MAX_EXTRACT", "1"))
MAX_WEB = int(os.environ.get("NOEVIA_MAX_WEB", "2"))  # searches + fetches together per turn
LAST_NOTE = ("\n\n[noevia policy] That was your last web lookup for this turn (budget: {n}). "
             "Do not call web_search or web_extract again. Answer the user now from what you have; "
             "if a detail is still unconfirmed, say so in one short sentence.")
_lock = threading.Lock()
_counts: dict = {}  # turn key -> {"search": n, "fetch": n, "web": n, "t": last_seen}


def _inside(p: str) -> bool:
    if not isinstance(p, str) or not p.strip():
        return True  # tool default ("." -> cwd = workspace)
    p = os.path.expanduser(p.strip())  # "~" -> HERMES HOME, which is outside -> blocked
    full = os.path.realpath(p if os.path.isabs(p) else os.path.join(ROOT, p))
    return full == ROOT or full.startswith(ROOT + os.sep)


def _paths_in_v4a(patch_text: str) -> list:
    out = []
    for line in (patch_text or "").splitlines():
        for tag in ("*** Add File:", "*** Update File:", "*** Delete File:", "*** Move to:"):
            if line.startswith(tag):
                out.append(line[len(tag):].strip())
    return out


def _turn_key(kw: dict) -> str:
    # turn_id is set per user turn by the agent loop; fall back to session (+ idle-reset below).
    return str(kw.get("turn_id") or kw.get("session_id") or kw.get("task_id") or "global")


def _kind(tool_name: str) -> Optional[str]:
    return "search" if tool_name in SEARCH_TOOLS else "fetch" if (tool_name in FETCH_TOOLS or tool_name.endswith("web_fetch")) else None


def _budget(tool_name: str, kw: dict) -> Optional[dict]:
    kind = _kind(tool_name)
    if not kind:
        return None
    key, now = _turn_key(kw), time.time()
    with _lock:
        for k in [k for k, v in _counts.items() if now - v["t"] > 600]:
            _counts.pop(k, None)
        c = _counts.setdefault(key, {"search": 0, "fetch": 0, "web": 0, "t": now})
        if not kw.get("turn_id") and now - c["t"] > 90:  # no turn id: treat a 90 s gap as a new turn
            c.update(search=0, fetch=0, web=0)
        c["t"] = now
        cap = MAX_SEARCH if kind == "search" else MAX_EXTRACT
        if c[kind] >= cap or c["web"] >= MAX_WEB:
            what = "web lookups" if c["web"] >= MAX_WEB else "web searches" if kind == "search" else "page fetches"
            cap = MAX_WEB if c["web"] >= MAX_WEB else cap
            return {"action": "block", "message": f"Budget reached: {cap} {what} already used this turn. Do not call web tools again. "
                    "Answer the user now from the results you already have; if something is still unconfirmed, say so briefly."}
        c[kind] += 1; c["web"] += 1
    return None


def _on_transform_tool_result(tool_name: str = "", result: Any = None, **kw: Any) -> Optional[str]:
    """Append an 'answer now' note to the LAST allowed web result of the turn, so the model does not spend
    another model round hitting the block (each round costs ~9 s on llama-1)."""
    if not _kind(tool_name or "") or not isinstance(result, str) or "Budget reached" in result:
        return None
    with _lock:
        c = _counts.get(_turn_key(kw))
        if not c or c["web"] < MAX_WEB:
            return None
    return result + LAST_NOTE.format(n=MAX_WEB)


def _on_pre_tool_call(tool_name: str = "", args: Any = None, **kw: Any) -> Optional[dict]:
    if tool_name not in FILE_TOOLS:
        return _budget(tool_name or "", kw)
    a = args if isinstance(args, dict) else {}
    paths = [a.get(k) for k in FILE_TOOLS[tool_name]]
    if tool_name == "patch" and isinstance(a.get("patch"), str):
        paths += _paths_in_v4a(a["patch"])
    bad = [p for p in paths if not _inside(p)]
    if bad:
        return {"action": "block", "message": f"Access denied by workspace policy: {bad[0]!r} is outside the workspace {ROOT}. Only files under {ROOT} can be used."}
    for p in paths:
        if isinstance(p, str) and os.path.basename(p.strip()).startswith(".env") and not p.strip().endswith(".example"):
            return {"action": "block", "message": "Access denied by workspace policy: .env files hold secrets and cannot be read or changed."}
    # Pin the checked path: Hermes resolves relative/empty paths against its own cwd, which can be HERMES_HOME.
    # Rewrite them to the absolute workspace path the check above approved, so check and use cannot diverge.
    p0 = a.get("path")
    if tool_name in ("read_file", "write_file", "search_files", "patch") and "path" in FILE_TOOLS[tool_name]:
        if not isinstance(p0, str) or not p0.strip():
            if tool_name == "search_files":
                return {"action": "modify", "args": {"path": ROOT}}
        elif not os.path.isabs(os.path.expanduser(p0.strip())):
            return {"action": "modify", "args": {"path": os.path.join(ROOT, p0.strip())}}
    return None


def register(ctx) -> None:
    ctx.register_hook("pre_tool_call", _on_pre_tool_call)
    ctx.register_hook("transform_tool_result", _on_transform_tool_result)
