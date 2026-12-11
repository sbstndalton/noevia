# Native OCR (#1071): noevia-ocr from sbstndalton/noevia-rs is the only owner of every OCR route
# (it reads DOCX through the docx-text library). It is pinned to one noevia-rs commit of this
# repo's history, staged into rs-pins/ (deploy/tools/stage-rs-pins.sh) as a tar whose sha256 is
# checked before anything is built. Built on bookworm (glibc 2.36), the same Debian as the runtime base below. The retired
# Python server is the test oracle at services bbed9b8, never part of this image.
FROM rust:1.99-slim-bookworm@sha256:2c3a22f0a5533ea2dd5a16627bc841228151faa2d4de2644ac9987e4a2f1f2fa AS native
# Merged Rust runtime dependency; checksum verified below.
ARG NOEVIA_RS_REF=37cc9e71a811956c0211177a1333d048e343d40f
ARG NOEVIA_RS_SHA256=cd2cbc7704b6090bf9a9474a3155149d67404205c1330832e52c28c1637ba2ba
# The source's rust-toolchain.toml names 1.99.0 plus clippy/rustfmt; pin to the image's own
# toolchain so the build never downloads components it does not need.
ENV RUSTUP_TOOLCHAIN=1.99.0 CARGO_TERM_COLOR=never
WORKDIR /src
# The noevia-rs snapshot comes from this repo's own history, never from GitHub: deploy/tools/stage-rs-pins.sh
# (assemble-release.sh runs it for every release tree) writes `git archive --prefix=noevia-rs-<ref>/ <ref>` of
# NOEVIA_RS_REF to rs-pins/<ref>.tar in this build context; NOEVIA_RS_SHA256 is that tar's sha256, checked before
# anything is built. No token or secret is involved.
RUN --mount=type=bind,source=rs-pins,target=/pins \
    echo "${NOEVIA_RS_SHA256}  /pins/${NOEVIA_RS_REF}.tar" | sha256sum -c - \
 && tar -xf "/pins/${NOEVIA_RS_REF}.tar" --strip-components=1 \
 && cargo build --release --locked -p noevia-ocr --features native-ocr

# No interpreter: the native server and the external poppler, tesseract (eng+deu) and ghostscript
# engines only.
FROM debian:bookworm-slim@sha256:7c7b2c966bc9ee8cedfeef67e0e279108992c77681fa595db4a9d65c06ccc587
RUN apt-get update \
 && apt-get install -y --no-install-recommends libgcc-s1 ghostscript poppler-utils tesseract-ocr tesseract-ocr-eng tesseract-ocr-deu \
 && rm -rf /var/lib/apt/lists/*
COPY --from=native /src/target/release/noevia-ocr /usr/local/bin/noevia-ocr
RUN noevia-ocr --features > /tmp/ocr-features && grep -qx native-ocr /tmp/ocr-features && rm /tmp/ocr-features
USER 65534:65534
ENV OMP_THREAD_LIMIT=1
EXPOSE 8030
HEALTHCHECK --interval=30s --timeout=6s --start-period=10s --retries=3 CMD ["/usr/local/bin/noevia-ocr", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/noevia-ocr"]
