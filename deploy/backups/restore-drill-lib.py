#!/usr/bin/env python3
"""restore-drill-lib.py: synthetic data + checks for deploy/backups/restore-drill.sh (noevia#3586 restore drill).

Everything here is SYNTHETIC. It never reads a real path: callers pass a directory the drill made.
Subcommands (see restore-drill.sh for the flow):
  seed <dir> [blob-mb]       build the synthetic app data set in <dir>
  manifest <dir> <out.json>  every entry: kind, mode, uid, gid, size, sha256 / link target
  dbstate <dir> <out.json>   integrity, task rows, search hits, workflow import digest
  compare <a.json> <b.json>  exit 1 and print the differences when two manifests / dbstates differ
  evidence <dir>             the completed task's evidence file hash equals the hash stored in the DB
  write-after <dir>          a write made AFTER the backup (the data-loss window; must NOT be restored)
  reconcile <dir>            restored-app startup policy: non-terminal EXTERNAL tasks -> needs_reconcile (never executed)
  tick <dir> <sink-log>      one worker tick with a counting executor; prints external calls made
  owners <archive>           numeric uid/gid/mode of the members of a (decrypted) .tar.zst
  zcreate <archive> <base> <name> | zextract <archive> <dest>   tar.zst without a zstd binary (Python 3.14+)
  ownercheck <manifest.json> <owners.json>...   archive uid/gid/mode per member equal the source manifest
  netcheck                   prints the interfaces and tries one outbound connection (must fail)
Prints names, counts and hashes only.
"""
import hashlib, json, os, sqlite3, stat, subprocess, sys, tarfile, time

QUERIES = ["backup", "restore AND drill", '"pending task"', "reconcil*", "invoice OR receipt"]


def sha_file(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def sha_str(s):
    return hashlib.sha256(s.encode()).hexdigest()


# ---------------------------------------------------------------- seed
def seed(root, blob_mb=32):
    os.makedirs(root, mode=0o750, exist_ok=True)
    web = os.path.join(root, "noevia-web")
    n8n = os.path.join(root, "n8n")
    for d, m in [(web, 0o750), (os.path.join(web, "data"), 0o750), (os.path.join(web, "data", "evidence"), 0o750),
                 (os.path.join(web, "data", "blobs"), 0o750), (os.path.join(web, "config"), 0o750),
                 (os.path.join(web, "private"), 0o700), (os.path.join(web, "bin"), 0o755),
                 (n8n, 0o750), (os.path.join(n8n, "workflows"), 0o750)]:
        os.makedirs(d, exist_ok=True)
        os.chmod(d, m)

    def put(path, data, mode):
        with open(path, "wb") as f:
            f.write(data if isinstance(data, bytes) else data.encode())
        os.chmod(path, mode)

    # files with specific permissions (synthetic values only)
    put(os.path.join(web, "secrets.key"), "SYNTHETIC-KEY-" + os.urandom(16).hex() + "\n", 0o600)
    put(os.path.join(web, "config", "settings.json"), json.dumps({"synthetic": True, "tier": "drill"}), 0o640)
    put(os.path.join(web, "config", "readme-world.txt"), "world readable synthetic note\n", 0o644)
    put(os.path.join(web, "bin", "run.sh"), "#!/bin/sh\necho synthetic\n", 0o755)
    put(os.path.join(web, "private", "owner-note.txt"), "synthetic private note\n", 0o600)
    put(os.path.join(web, "data", "empty.flag"), b"", 0o640)
    put(os.path.join(web, "data", "unicode-n\u00e4me.txt"), "synthetic unicode name\n", 0o640)
    put(os.path.join(web, "data", "blobs", "attachment.bin"), os.urandom(int(blob_mb) * 1024 * 1024), 0o640)
    os.symlink("data", os.path.join(web, "current"))

    # tasks.db: pending tasks (internal + external, one already dispatched), a completed task with evidence
    ev_rel = "evidence/task-0003.json"
    ev_body = json.dumps({"task": "t-0003", "receipt": "SYNTH-RECEIPT-0003", "result": "sent (synthetic)"}, sort_keys=True)
    put(os.path.join(web, "data", ev_rel), ev_body, 0o640)
    db = sqlite3.connect(os.path.join(web, "data", "tasks.db"))
    db.executescript("""
      PRAGMA journal_mode=WAL;
      CREATE TABLE tasks(id TEXT PRIMARY KEY, title TEXT, kind TEXT, state TEXT, attempts INTEGER,
                         idem_key TEXT, dispatched_at TEXT, completed_at TEXT, evidence TEXT, created_at TEXT);
      CREATE TABLE task_events(task_id TEXT, ts TEXT, event TEXT);
    """)
    rows = [
        ("t-0001", "Summarise weekly notes", "internal", "queued", 0, None, None, None, None),
        ("t-0002", "Send synthetic invoice email", "external", "queued", 0, "idem-0002", None, None, None),
        ("t-0003", "Post synthetic receipt", "external", "done", 1, "idem-0003", "2026-12-01T09:00:00Z",
         "2026-12-01T09:00:05Z", json.dumps({"file": ev_rel, "sha256": sha_str(ev_body), "receipt": "SYNTH-RECEIPT-0003"})),
        ("t-0004", "Call synthetic webhook (in flight)", "external", "dispatching", 1, "idem-0004",
         "2026-12-01T09:10:00Z", None, None),
    ]
    for r in rows:
        db.execute("INSERT INTO tasks VALUES(?,?,?,?,?,?,?,?,?,'2026-12-01T08:00:00Z')", r)
        db.execute("INSERT INTO task_events VALUES(?, '2026-12-01T08:00:00Z', 'created')", (r[0],))
    db.commit()
    db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    db.close()
    os.chmod(os.path.join(web, "data", "tasks.db"), 0o640)

    # search.db: an FTS5 index
    s = sqlite3.connect(os.path.join(web, "data", "search.db"))
    s.execute("CREATE VIRTUAL TABLE docs USING fts5(title, body)")
    docs = [
        ("Backup runbook", "The nightly backup is encrypted with age. A restore drill proves recovery."),
        ("Restore drill notes", "Restore into a fresh directory, compare checksums, never replay pending task actions."),
        ("Pending task policy", "A pending task that reached an external system is uncertain until reconcile."),
        ("Invoice template", "Invoice and receipt wording for the synthetic customer."),
        ("Reconcile checklist", "Reconciliation compares the external ledger with the task table before any retry."),
        ("Unrelated page", "Gardening notes: tomatoes need sun."),
    ]
    s.executemany("INSERT INTO docs(title, body) VALUES(?,?)", docs)
    s.commit()
    s.close()
    os.chmod(os.path.join(web, "data", "search.db"), 0o640)

    # n8n-style workflow export
    wf = {
        "name": "Synthetic invoice flow",
        "nodes": [
            {"id": "n1", "name": "Trigger", "type": "synthetic.trigger", "parameters": {"every": "1d"}},
            {"id": "n2", "name": "Build invoice", "type": "synthetic.function", "parameters": {"template": "invoice"}},
            {"id": "n3", "name": "Send mail", "type": "synthetic.http", "parameters": {"url": "https://example.invalid/send"}},
        ],
        "connections": {"Trigger": {"main": [["Build invoice"]]}, "Build invoice": {"main": [["Send mail"]]}},
    }
    put(os.path.join(n8n, "workflows", "export.json"), json.dumps(wf, indent=1, sort_keys=True), 0o640)
    print("seed ok files=%d" % sum(len(f) for _, _, f in os.walk(root)))


# ---------------------------------------------------------------- manifest / compare
def manifest(root, out):
    ents = {}
    for dp, dn, fn in os.walk(root):
        for n in sorted(dn + fn):
            p = os.path.join(dp, n)
            rel = os.path.relpath(p, root)
            st = os.lstat(p)
            e = {"mode": "%04o" % stat.S_IMODE(st.st_mode), "uid": st.st_uid, "gid": st.st_gid}
            if stat.S_ISLNK(st.st_mode):
                e.update(kind="link", target=os.readlink(p))
            elif stat.S_ISDIR(st.st_mode):
                e.update(kind="dir")
            else:
                e.update(kind="file", size=st.st_size, sha256=sha_file(p))
            ents[rel] = e
    json.dump(ents, open(out, "w"), indent=1, sort_keys=True)
    print("manifest entries=%d" % len(ents))


def compare(a, b):
    A, B = json.load(open(a)), json.load(open(b))
    bad = []
    if "integrity" not in A:
        for k in sorted(set(A) | set(B)):
            if k not in B:
                bad.append("missing %s" % k)
            elif k not in A:
                bad.append("extra %s" % k)
            elif A[k] != B[k]:
                diff = [f for f in A[k] if A[k][f] != B[k].get(f)]
                bad.append("differs %s (%s)" % (k, ",".join(diff)))
    else:
        for k in sorted(set(A) | set(B)):
            if A.get(k) != B.get(k):
                bad.append("differs %s" % k)
    for line in bad[:30]:
        print(line)
    print("compare differences=%d" % len(bad))
    sys.exit(1 if bad else 0)


# ---------------------------------------------------------------- workflow import
def import_workflow(export_path, target_db):
    wf = json.load(open(export_path))
    names = [n["name"] for n in wf["nodes"]]
    if len(set(names)) != len(names):
        raise ValueError("duplicate node names")
    for src, v in wf["connections"].items():
        if src not in names:
            raise ValueError("connection from unknown node")
        for branch in v.get("main", []):
            for t in branch:
                if t not in names:
                    raise ValueError("connection to unknown node")
    for n in wf["nodes"]:
        if not n["type"].startswith("synthetic."):
            raise ValueError("unknown node type")
    db = sqlite3.connect(target_db)
    db.execute("CREATE TABLE IF NOT EXISTS wf_node(wf TEXT, id TEXT, name TEXT, type TEXT, params TEXT)")
    db.execute("CREATE TABLE IF NOT EXISTS wf_edge(wf TEXT, src TEXT, dst TEXT)")
    for n in wf["nodes"]:
        db.execute("INSERT INTO wf_node VALUES(?,?,?,?,?)",
                   (wf["name"], n["id"], n["name"], n["type"], json.dumps(n["parameters"], sort_keys=True)))
    for src, v in sorted(wf["connections"].items()):
        for branch in v.get("main", []):
            for t in branch:
                db.execute("INSERT INTO wf_edge VALUES(?,?,?)", (wf["name"], src, t))
    db.commit()
    rows = db.execute("SELECT * FROM wf_node ORDER BY id").fetchall() + db.execute("SELECT * FROM wf_edge ORDER BY src,dst").fetchall()
    db.close()
    return {"nodes": len(wf["nodes"]), "edges": sum(len(b) for v in wf["connections"].values() for b in v.get("main", [])),
            "digest": sha_str(json.dumps(rows))}


# ---------------------------------------------------------------- db state
def dbstate(root, out):
    web = os.path.join(root, "noevia-web", "data")
    st = {}
    t = sqlite3.connect("file:%s?mode=ro&immutable=1" % os.path.join(web, "tasks.db"), uri=True)
    s = sqlite3.connect("file:%s?mode=ro&immutable=1" % os.path.join(web, "search.db"), uri=True)
    st["integrity"] = {"tasks.db": t.execute("PRAGMA integrity_check").fetchone()[0],
                       "search.db": s.execute("PRAGMA integrity_check").fetchone()[0]}
    st["tasks"] = {r[0]: {"kind": r[1], "state": r[2], "attempts": r[3], "idem": r[4], "dispatched": r[5],
                          "completed": r[6], "evidence": r[7]}
                   for r in t.execute("SELECT id,kind,state,attempts,idem_key,dispatched_at,completed_at,evidence FROM tasks ORDER BY id")}
    st["task_events"] = t.execute("SELECT count(*) FROM task_events").fetchone()[0]
    hits = {}
    for q in QUERIES:
        hits[q] = [r[0] for r in s.execute("SELECT rowid FROM docs WHERE docs MATCH ? ORDER BY rank, rowid", (q,))]
    st["search_hits"] = hits
    tmp = os.path.join(os.path.dirname(os.path.abspath(out)), ".wf-import-%d.db" % os.getpid())
    if os.path.exists(tmp):
        os.unlink(tmp)
    st["workflow"] = import_workflow(os.path.join(root, "n8n", "workflows", "export.json"), tmp)
    os.unlink(tmp)
    t.close(); s.close()
    json.dump(st, open(out, "w"), indent=1, sort_keys=True)
    print("dbstate integrity=%s tasks=%d query_hits=%d workflow_nodes=%d" % (
        ",".join(st["integrity"].values()), len(st["tasks"]), sum(len(v) for v in hits.values()), st["workflow"]["nodes"]))


def evidence(root):
    web = os.path.join(root, "noevia-web", "data")
    t = sqlite3.connect("file:%s?mode=ro&immutable=1" % os.path.join(web, "tasks.db"), uri=True)
    rows = t.execute("SELECT id, evidence FROM tasks WHERE state='done'").fetchall()
    ok = bool(rows)
    for tid, ev in rows:
        e = json.loads(ev)
        ok = ok and os.path.isfile(os.path.join(web, e["file"])) and sha_file(os.path.join(web, e["file"])) == e["sha256"]
        print("evidence %s file=%s match=%s" % (tid, e["file"], ok))
    sys.exit(0 if ok else 1)


def write_after(root):
    db = sqlite3.connect(os.path.join(root, "noevia-web", "data", "tasks.db"))
    db.execute("INSERT INTO tasks VALUES('t-0005','Written after the backup','internal','queued',0,NULL,NULL,NULL,NULL,'2026-12-01T12:00:00Z')")
    db.commit(); db.close()
    print("write-after t-0005")


# ---------------------------------------------------------------- restored-app behaviour
def reconcile(root):
    """Restore policy: a backup is a point in time. An external action that was not finished at that moment may
    have been (fully or partly) delivered AFTER it, so it is never re-run: it is held as needs_reconcile for a person.
    Internal pending tasks have no outside effect and stay queued. Terminal tasks are untouched."""
    p = os.path.join(root, "noevia-web", "data", "tasks.db")
    db = sqlite3.connect(p)
    n = 0
    for (tid,) in db.execute("SELECT id FROM tasks WHERE kind='external' AND state NOT IN ('done','failed','cancelled','needs_reconcile')").fetchall():
        db.execute("UPDATE tasks SET state='needs_reconcile' WHERE id=?", (tid,))
        db.execute("INSERT INTO task_events VALUES(?, ?, 'restore: held for reconcile, not executed')", (tid, time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())))
        n += 1
    db.commit(); db.close()
    print("reconcile held=%d" % n)


def tick(root, sink):
    """One worker pass with a counting executor. It only picks 'queued' tasks. An external task that gets here is
    executed: it appends to the sink (the synthetic outside world). The drill asserts the restored sink stays empty."""
    p = os.path.join(root, "noevia-web", "data", "tasks.db")
    db = sqlite3.connect(p)
    calls = 0
    for tid, kind, idem in db.execute("SELECT id, kind, idem_key FROM tasks WHERE state='queued' ORDER BY id").fetchall():
        if kind == "external":
            with open(sink, "a") as f:
                f.write("%s %s\n" % (tid, idem))
            calls += 1
        db.execute("UPDATE tasks SET state='done', completed_at=?, attempts=attempts+1 WHERE id=?",
                   (time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), tid))
    db.commit(); db.close()
    print("tick external_calls=%d" % calls)


# ---------------------------------------------------------------- misc
def owners(path):
    out = {}
    try:
        with tarfile.open(path, "r:zst") as t:  # Python 3.14+
            for m in t:
                out[m.name] = [m.uid, m.gid, "%04o" % (m.mode & 0o7777)]
    except Exception:
        r = subprocess.run(["tar", "-I", "zstd", "--numeric-owner", "-tvf", path], capture_output=True, text=True, check=True)
        for line in r.stdout.splitlines():
            parts = line.split(None, 5)
            uid, gid = parts[1].split("/")
            mode = 0
            for i, c in enumerate(parts[0][1:10]):
                if c in "rwxsStT":
                    mode |= 1 << (8 - i)
            out[parts[5].split(" -> ")[0].rstrip("/")] = [int(uid), int(gid), "%04o" % mode]
    print(json.dumps(out, sort_keys=True))


def ownercheck(man, *files):
    M = json.load(open(man))
    bad = n = 0
    for f in files:
        for name, (uid, gid, mode) in json.load(open(f)).items():
            m = M.get(name)
            n += 1
            if m is None or [m["uid"], m["gid"], m["mode"]] != [uid, gid, mode]:
                bad += 1
                print("owner mismatch %s" % name)
    print("ownercheck members=%d mismatches=%d" % (n, bad))
    sys.exit(1 if bad or not n else 0)


def zcreate(archive, base, name):
    with tarfile.open(archive, "w:zst") as t:
        t.add(os.path.join(base, name), arcname=name)


def zextract(archive, dest):
    with tarfile.open(archive, "r:zst") as t:
        members = t.getmembers()
        t.extractall(dest, members=members, filter="tar")
        # extractall does not always apply the recorded mode (directories 0700, files masked by umask) on every Python
        # build: set the recorded modes explicitly, like tar -p does
        for m in members:
            if not m.issym():
                os.chmod(os.path.join(dest, m.name), m.mode & 0o7777)


def netcheck():
    import socket
    ifs = sorted(l.split(":")[0].strip() for l in open("/proc/net/dev").read().splitlines()[2:])
    s = socket.socket()
    s.settimeout(2)
    try:
        s.connect(("192.0.2.1", 53))  # TEST-NET-1: nothing real
        reach = True
    except OSError:
        reach = False
    print("interfaces=%s outbound=%s" % (",".join(ifs), "REACHABLE" if reach else "blocked"))
    sys.exit(1 if reach else 0)


def main(a):
    c = a[0] if a else ""
    if c == "seed": seed(a[1], a[2] if len(a) > 2 else 32)
    elif c == "manifest": manifest(a[1], a[2])
    elif c == "dbstate": dbstate(a[1], a[2])
    elif c == "compare": compare(a[1], a[2])
    elif c == "evidence": evidence(a[1])
    elif c == "write-after": write_after(a[1])
    elif c == "reconcile": reconcile(a[1])
    elif c == "tick": tick(a[1], a[2])
    elif c == "owners": owners(a[1])
    elif c == "ownercheck": ownercheck(a[1], *a[2:])
    elif c == "zcreate": zcreate(a[1], a[2], a[3])
    elif c == "zextract": zextract(a[1], a[2])
    elif c == "netcheck": netcheck()
    else:
        print(__doc__); sys.exit(2)


if __name__ == "__main__":
    main(sys.argv[1:])
