#!/bin/sh
# Fixed, source-only supervisor selector. This is CMD, not ENTRYPOINT:
# code-verify's explicit native command bypasses this sandbox-only selector.
set -eu

fail() {
    printf '%s\n' "code-sandbox: $1" >&2
    exit 2
}

# CODE_HARNESS_BRIDGE_IMPL=js|rust (default js): which pi bridge the supervisor starts. rust swaps the
# image's JS bridge (node /srv/pi-acp-bridge.cjs) for the native port at its fixed image path, under
# either supervisor. It only replaces that JS bridge, and a missing binary never falls back to it.
harness_bridge=/usr/local/libexec/noevia/harness-bridge/code-harness-bridge
bridge_impl="${CODE_HARNESS_BRIDGE_IMPL-js}"
case "$bridge_impl" in
    js)
        ;;
    rust)
        case "${CODE_HARNESS_COMMAND:-}" in
            node|/usr/local/bin/node)
                ;;
            *)
                fail "native harness bridge replaces only the image's pi bridge"
                ;;
        esac
        [ "${CODE_HARNESS_ARGS:-}" = /srv/pi-acp-bridge.cjs ] ||
            fail "native harness bridge replaces only the image's pi bridge"
        [ -f "$harness_bridge" ] && [ -x "$harness_bridge" ] && [ ! -L "$harness_bridge" ] ||
            fail "native harness bridge is unavailable"
        export CODE_HARNESS_COMMAND="$harness_bridge" CODE_HARNESS_ARGS=
        ;;
    *)
        fail "unknown CODE_HARNESS_BRIDGE_IMPL"
        ;;
esac

case "${CODE_SANDBOX_SUPERVISOR_IMPL-node}" in
    node)
        exec /usr/local/bin/node /srv/supervisor.cjs
        ;;
    rust)
        supervisor=/usr/local/libexec/noevia/code-sandbox-supervisor
        helper=/usr/local/libexec/noevia/code-sandbox-session-exec
        [ -f "$supervisor" ] && [ -x "$supervisor" ] && [ ! -L "$supervisor" ] ||
            fail "native supervisor is unavailable"
        [ -f "$helper" ] && [ -x "$helper" ] && [ ! -L "$helper" ] ||
            fail "native session helper is unavailable"
        [ "${SANDBOX_BRIDGE_IMPL:-}" = rust ] ||
            fail "native supervisor requires SANDBOX_BRIDGE_IMPL=rust"
        # Only image-reviewed harness paths are accepted. Never resolve the
        # client or operator PATH when selecting what the supervisor execs.
        case "${CODE_HARNESS_COMMAND:-}" in
            opencode|/usr/local/bin/opencode)
                harness=/usr/local/bin/opencode
                ;;
            node|/usr/local/bin/node)
                harness=/usr/local/bin/node
                ;;
            "$harness_bridge")
                # Only as chosen above, never named directly by the operator.
                [ "$bridge_impl" = rust ] ||
                    fail "native harness command is not an image-reviewed path"
                harness=$harness_bridge
                ;;
            *)
                fail "native harness command is not an image-reviewed path"
                ;;
        esac
        [ -f "$harness" ] && [ -x "$harness" ] ||
            fail "native harness executable is unavailable"
        export CODE_HARNESS_COMMAND="$harness"
        # The bridge preflight: sandbox-bridge-wasm.cjs ensure() through Node (default), or its native
        # port (noevia-rs reviewed-source code-sandbox-image-check bridge-wasm: same lock, same module
        # path, same refusals) at its fixed path. Neither falls back to the other.
        case "${SANDBOX_BRIDGE_PREFLIGHT_IMPL-node}" in
            node)
                /usr/local/bin/node -e 'require("/srv/sandbox-bridge-wasm.cjs").ensure()' ||
                    fail "pinned sandbox bridge preflight failed"
                ;;
            rust)
                check=/usr/local/libexec/noevia/image-check/code-sandbox-image-check
                [ -f "$check" ] && [ -x "$check" ] && [ ! -L "$check" ] ||
                    fail "native image check is unavailable"
                "$check" bridge-wasm ||
                    fail "pinned sandbox bridge preflight failed"
                ;;
            *)
                fail "unknown SANDBOX_BRIDGE_PREFLIGHT_IMPL"
                ;;
        esac
        exec "$supervisor"
        ;;
    *)
        fail "unknown CODE_SANDBOX_SUPERVISOR_IMPL"
        ;;
esac
