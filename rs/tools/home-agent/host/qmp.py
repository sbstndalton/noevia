#!/usr/bin/env python3
"""Send one command to the VM's QMP socket: qmp.py SOCKET COMMAND (system_powerdown, stop, cont, query-status)."""
import json
import socket
import sys


def main(path, command):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(15)
        sock.connect(path)
        stream = sock.makefile("rw")
        stream.readline()
        for execute in ("qmp_capabilities", command):
            stream.write(json.dumps({"execute": execute}) + "\n")
            stream.flush()
            while True:
                reply = json.loads(stream.readline())
                if "return" in reply:
                    break
                if "error" in reply:
                    raise SystemExit("qmp: %s" % reply["error"].get("desc"))
        if command.startswith("query"):
            print(json.dumps(reply["return"]))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
