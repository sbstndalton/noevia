#!/bin/sh
# Offline operator commands share the image; the HTTP runtime remains unchanged.
set -eu
case "${1:-}" in
  backup_restore|backup-restore|diary-backup-restore)
    shift
    exec /usr/local/bin/diary-backup-restore "$@"
    ;;
  config|diary-config)
    shift
    exec /usr/local/bin/diary-config "$@"
    ;;
esac
# Historical image command spelling also transfers execution directly to Rust.
case "${1:-}" in
  python|python3)
    if [ "${2:-}" = "-m" ] && [ "${3:-}" = "agent.backup_restore" ]; then
      shift 3
      exec /usr/local/bin/diary-backup-restore "$@"
    fi
    ;;
esac
# Diary S6 standalone switch (DIARY_RUST_STANDALONE; OFF by default):
# unset / "" / "0" preserves the existing hybrid/Python paths verbatim;
# "1" execs native Rust standalone directly (never invoking uvicorn or python);
# any other value refuses startup with exit code 2 without echoing the value.
case "${DIARY_RUST_STANDALONE:-}" in
  ""|0)
    ;;
  1)
    case "${1:-}" in
      /usr/local/bin/noevia-diary|noevia-diary)
        if [ "${2:-}" = "--standalone" ]; then
          exec "$@"
        fi
        ;;
    esac
    exec /usr/local/bin/noevia-diary --standalone
    ;;
  *)
    echo "diary-entrypoint: invalid DIARY_RUST_STANDALONE value (expected unset, empty, 0, or 1)" >&2
    exit 2
    ;;
esac
# R9 main mode (DIARY_MAIN=rust; unset = the line below, unchanged): the Rust Diary process becomes
# the main process on the public port and runs the image's HTTP command as its child on loopback.
if [ "${DIARY_MAIN:-}" = "rust" ] && [ "${1:-}" = "uvicorn" ] && [ "${2:-}" = "agent.app:app" ]; then
  # --no-proxy-headers: the parent connects from loopback, which uvicorn would otherwise trust.
  exec /usr/local/bin/noevia-diary --main -- uvicorn agent.app:app --host 127.0.0.1 --port 8012 --no-proxy-headers
fi
exec "$@"
