<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/noevia-lockup-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/brand/noevia-lockup-light.svg">
  <img alt="noevia" src="docs/brand/noevia-lockup-light.svg" height="44">
</picture>

# noevia-web

The noevia React client (UI v2; the classic client was removed): `src/v2` (the app) and `src/shared`
(modules it uses), `ui-v2.html` (the page), `public/`, `vite.v2.config.ts`, build scripts, client tests
(`tests/client/`) and the browser QA (`qa/`: the offline stub server and `qa/v2-smoke.cjs`).

    npm run dev      # http://localhost:5174/  (also /ui-v2.html); /api goes to UI_PROXY_TARGET or :8021
    npm run build    # dist/: ui-v2.html and the same page as index.html, assets in /v2-assets/
    npm run preview  # serves dist/ `contracts/` is a pinned
copy of [noevia-core](https://github.com/sbstndalton/noevia-core)'s `contracts/`.

Split out of [sbstndalton/noevia](https://github.com/sbstndalton/noevia) `apps/web/` by
`tools/repo-split` (issue #952, ADR 0001). Every file except this README and `.github/` is noevia
history filtered to the client paths; the last commit names the noevia SHA it was cut from
(`Split-Source:`).

This repo is the source of truth for these paths since the cutover (noevia #952, cut at noevia
`f42f65f1`). A release uses the SHA pinned as `NOEVIA_WEB_REF` in noevia's
`release/versions.lock`; bump it there to ship a change made here.

## CI

`.github/workflows/ci.yml` builds a noevia-shaped workspace (noevia `main` for the integration
files, noevia-core and noevia-services `main`, this checkout on top) and runs the client typecheck,
the `src`/`server` boundary check, the client tests, the frontend build, and the web image build.
Releases are assembled in noevia from the SHA pinned in `release/versions.lock`.
