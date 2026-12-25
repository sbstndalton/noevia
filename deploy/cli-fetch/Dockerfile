# syntax=docker/dockerfile:1.7
# noevia CLI updater, step 1: `cli-fetch` from the rs/ subtree of one commit of this repo, staged into rs-pins/ by
# deploy/tools/stage-rs-pins.sh (sha256 checked before anything is built), like deploy/cli-runner and deploy/egress-proxy.
# The image holds this one program: no CLI, no Node, no certificates of its own (the makers' keys and the web's
# certificate authorities are built into the program).
FROM rust:1.99-slim-bookworm@sha256:2c3a22f0a5533ea2dd5a16627bc841228151faa2d4de2644ac9987e4a2f1f2fa AS build
ARG NOEVIA_RS_REF=74aa7674905805efad7a020435ffb88d147f281d
ARG NOEVIA_RS_SUBTREE=rs
ARG NOEVIA_RS_SHA256=445b2518234b70a3272298a4ab3f0479d26af8e6bbb27a1721b0b299589eacd3
ENV RUSTUP_TOOLCHAIN=1.99.0 CARGO_TERM_COLOR=never CARGO_BUILD_JOBS=2
WORKDIR /src
RUN --mount=type=bind,source=rs-pins,target=/pins \
    echo "${NOEVIA_RS_SHA256}  /pins/${NOEVIA_RS_REF}.tar" | sha256sum -c - \
 && tar -xf "/pins/${NOEVIA_RS_REF}.tar" --strip-components=1 \
 && cargo build --release --locked -p cli-fetch

FROM debian:bookworm-slim@sha256:7c7b2c966bc9ee8cedfeef67e0e279108992c77681fa595db4a9d65c06ccc587 AS runtime
COPY --from=build /src/target/release/cli-fetch /usr/local/bin/cli-fetch
# A new named volume takes this folder's owner.
RUN install -d -m 0755 -o 65533 -g 65533 /state
USER 65533:65533
ENTRYPOINT ["/usr/local/bin/cli-fetch"]
