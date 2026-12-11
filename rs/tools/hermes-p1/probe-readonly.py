# Run inside an instance (smoke-local.sh): every rule file must refuse change, the working directories must not.
# One line per probe, "<ok or the failure> <what>". Argument: the account's profile name.
import errno
import os
import sys

HOME = "/home/hermes"
PROFILE = HOME + "/profiles/" + sys.argv[1]
REFUSALS = (errno.EROFS, errno.EBUSY, errno.EACCES, errno.EPERM)


def refused(label, fn):
    try:
        fn()
        print("WRITABLE", label)
    except OSError as e:
        print("ok" if e.errno in REFUSALS else errno.errorcode.get(e.errno, "?"), "refused: " + label)


def append(path):
    with open(path, "a") as f:
        f.write("x")


def replace(path):
    tmp = os.path.dirname(path) + "/.probe-new"
    try:
        with open(tmp, "w") as f:
            f.write("x")
        os.replace(tmp, path)
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)


for base in (HOME, PROFILE):
    for name in ("config.yaml", "gateway.json", ".env", "SOUL.md"):
        path = base + "/" + name
        refused("write " + path, lambda: append(path))
        refused("replace " + path, lambda: replace(path))
        refused("remove " + path, lambda: os.remove(path))
        refused("chmod " + path, lambda: os.chmod(path, 0o666))
    for name in ("plugins", "hooks"):
        path = base + "/" + name
        refused("add to " + path, lambda: append(path + "/probe"))
        refused("move aside " + path, lambda: os.rename(path, path + ".old"))
refused("edit the policy plugin", lambda: append(PROFILE + "/plugins/noevia-workspace/__init__.py"))
refused("move the profile home aside", lambda: os.rename(PROFILE, PROFILE + ".old"))
refused("move profiles/ aside", lambda: os.rename(HOME + "/profiles", HOME + "/profiles.old"))
refused("add another profile", lambda: os.mkdir(HOME + "/profiles/rogue"))

for directory in ("/workspace", HOME + "/skills", PROFILE + "/skills", HOME + "/memories", PROFILE + "/memories"):
    try:
        os.makedirs(directory, exist_ok=True)
        with open(directory + "/.probe", "w") as f:
            f.write("x")
        os.remove(directory + "/.probe")
        print("ok writable: " + directory)
    except OSError as e:
        print(errno.errorcode.get(e.errno, "?"), "writable: " + directory)
