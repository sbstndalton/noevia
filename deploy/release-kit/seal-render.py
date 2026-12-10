#!/usr/bin/env python3
"""seal-render.py <kit dir> [--repo <noevia checkout>] : noevia#3586 for a RENDERED release kit.

cutover.sh and post.sh are not in this repository: every release renders them from the previous live kit
(agents/gate/pb<NN>/render<NN>.sh on the agent host, which copies the kit and swaps ids; the first ones came from
release-out/kit-*/gen-kit.sh). This script applies the #3586 change to such a kit, exactly once, with every anchor
asserted to occur exactly once (the render style: a changed template fails loudly, it is never patched by guess):

cutover.sh
  1. before the backup starts: `seal-backup.sh $A preflight` (the pinned age binary and recipients are in place) or
     `die crypt_not_ready` (nothing has changed yet);
  2. `cp -p $ENV $B/.env` becomes `seal-backup.sh $B env $ENV`: the backup gets env.sha256 and release-keys.env, never
     a copy of the .env (rollback-web.sh reads the SSD .env.bak.before-<id> and checks it against env.sha256);
  3. after the gzip tests and BEFORE SHA256SUMS: `seal-backup.sh $B backup` or `die backup_seal` (web-state,
     diary-state, preflight-dir, egress-control-dir, cowork.db*, index.db*, base.yml, override.yml -> .age; SHA256SUMS
     is then written over the ciphertext by the unchanged next line);
  4. before `touch $K/.attempted`: `seal-backup.sh $B envcheck $ENV` or `die env_changed_during_backup` (so the
     .env.bak.before-<id> the next line copies is the .env env.sha256 names);
  5. at the end of a verified cutover and at the end of rollback(): `seal-backup.sh $B final` (up-web.out,
     models-check.out, web-failed.log -> .age, recorded in encrypt-final.log; SHA256SUMS stays valid); a failure there
     is printed (the scanner alerts), never a rollback.
post.sh
  6. its input check names egress-control-dir.tar.gz.age (the plaintext is gone once deletion is on).
It copies deploy/release-kit/seal-backup.sh and deploy/backups/encrypt-lib.sh into the kit, then runs bash -n.
Every seal-backup.sh call runs under kit_bound like every other runtime call of the cutover. The kit's cutover then
REQUIRES the the backup host install (install-backup-crypt.sh): apply this only after it, and give qual.sh / rehearsal
sandboxes a CRYPT_CONF of their own (a sandbox crypt.conf with a throwaway recipient).
"""
import pathlib, shutil, subprocess, sys

def one(text, old, new, name):
    n = text.count(old)
    if n != 1:
        sys.exit(f"seal-render: {name}: anchor found {n} times (expected 1): {old[:70]!r}")
    return text.replace(old, new)

def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    kit = pathlib.Path(args[0])
    repo = pathlib.Path(args[args.index("--repo") + 1]) if "--repo" in args else pathlib.Path(__file__).resolve().parents[2]
    cut, post = kit / "cutover.sh", kit / "post.sh"
    for f in (cut, post, kit / "lib.sh", kit / "kit.conf"):
        if not f.is_file():
            sys.exit(f"seal-render: {f} missing")
    c = cut.read_text()
    if "seal-backup.sh" in c:
        sys.exit("seal-render: cutover.sh already carries seal-backup.sh (applied before)")
    c = one(c, 'echo "backup start $(date -u +%TZ)"; install -d -m 0700 $B',
            'kit_bound 60 bash $K/seal-backup.sh $A preflight || die crypt_not_ready  # noevia#3586\n'
            'echo "backup start $(date -u +%TZ)"; install -d -m 0700 $B', "cutover.sh preflight")
    c = one(c, "cp -p $ENV $B/.env; ",
            "{ kit_bound 60 bash $K/seal-backup.sh $B env $ENV || die seal_env; }; ", "cutover.sh env record")
    gz = "for t in web-state diary-state preflight-dir egress-control-dir; do gzip -t $B/$t.tar.gz; done\n"
    c = one(c, gz, gz + "kit_bound 1800 bash $K/seal-backup.sh $B backup || die backup_seal  # noevia#3586: ciphertext before SHA256SUMS\n",
            "cutover.sh backup seal")
    c = one(c, "touch $K/.attempted\n",
            "kit_bound 60 bash $K/seal-backup.sh $B envcheck $ENV || die env_changed_during_backup  # noevia#3586\ntouch $K/.attempted\n",
            "cutover.sh envcheck")
    fin = 'kit_bound 600 bash $K/seal-backup.sh $B final || echo "seal_final=FAILED (logs left plain in $B: the scanner alerts)"'
    c = one(c, 'echo "cutover=verified release=$V', fin + '  # noevia#3586\necho "cutover=verified release=$V', "cutover.sh final seal")
    rb = "  case $rr in 0) echo automatic_rollback=complete;;"
    i = c.find(rb)
    if i < 0 or c.count(rb) != 1:
        sys.exit("seal-render: cutover.sh rollback(): case line not found exactly once")
    j = c.index("\n", i) + 1
    c = c[:j] + "  " + fin + "  # noevia#3586\n" + c[j:]
    p = post.read_text()
    p = one(p, "$B/egress-control-dir.tar.gz; do", "$B/egress-control-dir.tar.gz.age; do", "post.sh input check")
    cut.write_text(c)
    post.write_text(p)
    for src, dst in ((repo / "deploy/release-kit/seal-backup.sh", kit / "seal-backup.sh"),
                     (repo / "deploy/backups/encrypt-lib.sh", kit / "encrypt-lib.sh")):
        shutil.copy2(src, dst)
    for f in (cut, post, kit / "seal-backup.sh", kit / "encrypt-lib.sh"):
        subprocess.run(["bash", "-n", str(f)], check=True)
    print(f"seal-render: {kit}: cutover.sh 6 edits, post.sh 1 edit, seal-backup.sh + encrypt-lib.sh copied; bash -n ok")

if __name__ == "__main__":
    main()
