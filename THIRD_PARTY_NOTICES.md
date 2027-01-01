# Third-party notices

## scratchhax/model-loader

`apps/web/server/gguf-meta.cjs` and `apps/web/server/llamacpp-autoconfig.cjs` adapt the
GGUF metadata reader and KV-cache/projector sizing from
[scratchhax/model-loader](https://github.com/scratchhax/model-loader) at commit
`e11a6ec307fa405144678930d507046163369b46`, under the MIT License. The full source is
folded into `services/model-manager` (see its `UPSTREAM.md`); noevia's changes are in git
history after the import commit:

```
MIT License

Copyright (c) 2026 scratchhax

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## noVNC (MPL-2.0)

The "Novie's computer" page uses noVNC (npm `@novnc/novnc` 1.7.0, unchanged), https://novnc.com,
Copyright (C) 2022 The noVNC authors, under the Mozilla Public License 2.0
(https://www.mozilla.org/MPL/2.0/). It is bundled into the web app's JavaScript. Its source is
https://github.com/novnc/noVNC/tree/v1.7.0. It contains pako, Copyright (C) 2014-2016 Vitaly Puzrin
and Andrei Tuputcyn, MIT License.

## Motion (MIT)

`apps/web/src/motion/` uses Motion (npm `motion` 14.0.0 and its `framer-motion` and
`motion-dom` dependencies), https://motion.dev, Copyright (c) 2018 Framer B.V., MIT License.
It is bundled into the web app's JavaScript.

## Inter, Source Serif 4 and Kodchasan (SIL Open Font License 1.1)

`apps/web/src/styles/system/fonts/` self-hosts the variable web fonts (latin subsets, as
packaged by Fontsource):

- Inter, Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter).
- Source Serif 4, Copyright 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name
  'Source' (https://github.com/adobe-fonts/source-serif).
- Kodchasan, Copyright 2018 The Kodchasan Project Authors (https://github.com/cadsondemak/Kodchasan).

They are licensed under the SIL Open Font License, Version 1.1:
https://openfontlicense.org/open-font-license-official-text/. The fonts are bundled with the
web app unmodified and are not sold on their own.

## Onest, Kodchasan, SUSE and SUSE Mono (SIL Open Font License 1.1)

`web/src/v2/fonts/` self-hosts latin subsets of these fonts. The licence text is beside them
(`OFL-onest.txt`, `OFL-kodchasan.txt`, `OFL-suse.txt`):

- Onest, Copyright 2021 The Onest Project Authors (https://github.com/googlefonts/onest).
- Kodchasan, Copyright 2018 The Kodchasan Project Authors (https://github.com/cadsondemak/Kodchasan).
- SUSE and SUSE Mono, Copyright 2025 The SUSE Project Authors (https://github.com/SUSE/suse-font).

They are licensed under the SIL Open Font License, Version 1.1:
https://openfontlicense.org/open-font-license-official-text/. They were cut down to the latin
characters and converted to WOFF2, and are not sold on their own.

## KaTeX (MIT) and KaTeX fonts (SIL Open Font License 1.1)

noevia-web renders chat math with KaTeX (npm `katex` 0.16.22), https://katex.org, Copyright (c)
2013-2020 Khan Academy and other contributors, MIT License. KaTeX is bundled with the web app's
JavaScript. Its stylesheet and the KaTeX fonts (KaTeX_Main, KaTeX_Math, KaTeX_AMS and the other
KaTeX_* families, bundled unmodified) ship with the app; the fonts are licensed under the SIL Open
Font License, Version 1.1: https://openfontlicense.org/open-font-license-official-text/. The
fonts are not sold on their own.

## Impeccable (Apache-2.0)

`.claude/skills/impeccable/` is the Impeccable agent skill v4.3.1 from
https://github.com/pbakaus/impeccable, Apache License 2.0 (`.claude/skills/impeccable/LICENSE`).
Development tooling only; not part of the shipped image.

## EvanZhouDev/openai-oauth and openai/codex (Apache-2.0)

`apps/web/server/chatgpt-oauth.cjs` (Sign in with ChatGPT, #447) is a CommonJS rewrite, with no
dependency on either package, of logic from two Apache-2.0 projects. Neither package is installed.

- [openai-oauth](https://github.com/EvanZhouDev/openai-oauth) at commit
  `ec7dab2fcd8dab9da970a7a2b5dc34046c94905e`: the OAuth token exchange and refresh requests, the
  ChatGPT account-id claim, the Codex backend request headers and the Responses request
  normalisation (`packages/core/src/runtime.ts`), and the Responses-to-chat-completions mapping
  (`packages/openai-oauth/src/chat-*.ts`). Its NOTICE:

  ```
  OpenAI OAuth
  Copyright 2026 Evan Zhou and OpenAI OAuth contributors

  https://github.com/EvanZhouDev/openai-oauth

  This product is licensed under the Apache License, Version 2.0.
  ```

- [OpenAI Codex](https://github.com/openai/codex): the device-code sign-in endpoints and flow
  (`codex-rs/login/src/device_code_auth.rs`). Its NOTICE begins:

  ```
  OpenAI Codex
  Copyright 2025 OpenAI
  ```

- Fixes from openai-oauth's open pull requests and issues, and from forks, all under the same
  Apache-2.0 licence and re-implemented here rather than copied: tool strictness defaulting to
  false (PR #44, augusto-rehfeldt@27f3a60); `json_schema` response_format (PRs #9/#40,
  cruzanstx@06aa1b0); stripping `prompt_cache_retention` / `safety_identifier` / sampling fields
  (PR #38, issue #22, PR #7, dongmin-j-lee@cb52448); rebuilding output from streamed items (PR #11,
  YangKeao@7633d09); explicit error frames instead of 200 + a cut-off stream (issue #39);
  reasoning summaries (YangKeao@d72dec5, twaldin@b471a45); completed/incomplete terminal handling,
  soft refresh failures and the model allowlist from
  [plgonzalezrx8/openai-oauth](https://github.com/plgonzalezrx8/openai-oauth) (1bc2913, 3b04587).
  Protocol headers were checked against openai/codex itself (commit `985cf47`), not taken from
  QuartzWarrior@7100902.

Changes: rewritten in CommonJS for the web server; per-user encrypted token storage through
`secrets.cjs` instead of `~/.codex/auth.json`; single-flight refresh; the device-code flow instead
of the loopback redirect; no Vercel AI SDK. Full licence text:
`apps/web/server/LICENSE-APACHE-2.0.txt`.

## CopilotKit/OpenDots (MIT)

Parts of the Spaces and Coworkers pages in [noevia-web](https://github.com/sbstndalton/noevia-web) adapt web
components from [CopilotKit/OpenDots](https://github.com/CopilotKit/OpenDots) at commit
`46eaf96c9e3802adc972ceafd8f20f99bda34e70`, under the MIT License (Copyright (c) Atai Barkai). Each adapted
file carries the notice in its header. Only the web components were adapted; the thread, agent runtime and
telemetry code was not used. The adapted files (noevia-web path <- upstream path):

- `src/page-autosave.ts` <- `src/client/editor/autosave.ts`
- `src/components/spaces/usePageAutosave.ts` <- `src/client/editor/use-page-autosave.ts`
- `src/components/spaces/PageEditor.tsx` <- `src/client/PageDocument.tsx` (editor chrome only)
- `src/components/spaces/SpacePages.tsx` <- `src/client/SpaceLibrary.tsx`
- `src/components/spaces/SpaceLibrary.tsx` <- `src/client/SpaceNav.tsx` and `src/client/SpaceLibrary.tsx`
- `src/components/coworkers/CoworkerSettings.tsx` and the default-Space rule in `src/coworker-form.ts` <- `src/client/WorkspaceDialog.tsx`

```
The MIT License

Copyright (c) Atai Barkai

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## CopilotKit/OpenDuet (MIT)

The order of a task's row and page, its states and its groups (`web/src/v2/surfaces/NovieTasks.tsx`) follow
[CopilotKit/OpenDuet](https://github.com/CopilotKit/OpenDuet) at commit `3aa593b4`, under the MIT License.
The code is our own; no file of theirs, and nothing of their server, was taken over:

```
MIT License

Copyright (c) 2026 CopilotKit

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## ag-ui-protocol/ag-ui (MIT)

`crates/ag-ui-core` in noevia-rs is vendored from
[ag-ui-protocol/ag-ui](https://github.com/ag-ui-protocol/ag-ui), path
`sdks/community/rust/crates/ag-ui-core`, at commit
`8a951d14144e7dde986ccec23364e01a36111a63`, under the MIT License, and extended
there (an interrupt event; string ids). The changes are listed in
`crates/ag-ui-core/VENDORED.md`:

```
MIT License

Copyright (c) 2025

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## d3-force and d3-zoom (ISC)

The lazy-loaded "Her notes" map (`web/src/v2/surfaces/NovieNotesMap.tsx`) uses
`d3-force` (`3.0.1`) for deterministic note layout and `d3-zoom` (`3.0.1`) for pan/pinch/wheel
gestures, along with their transitive helpers: `d3-dispatch` (`3.0.2`), `d3-quadtree` (`3.0.2`),
`d3-timer` (`3.0.2`), `d3-color` (`3.1.1`), `d3-drag` (`3.0.1`), `d3-interpolate` (`3.0.2`),
`d3-selection` (`3.0.1`), and `d3-transition` (`3.0.2`).
They are loaded only when the map view is opened and licensed under the ISC License:

```
ISC License

Copyright 2010-2023 Mike Bostock

Permission to use, copy, modify, and/or distribute this software for any purpose
with or without fee is hereby granted, provided that the above copyright notice
and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH
REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT,
INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM
LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR
OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
PERFORMANCE OF THIS SOFTWARE.
```

## d3-ease (BSD-3-Clause)

`d3-ease` (`3.0.2`, transitive helper of `d3-transition` / `d3-zoom`) is licensed under the
BSD-3-Clause License:

```
Copyright 2010-2021 Mike Bostock
Copyright 2001 Robert Penner
All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this
  list of conditions and the following disclaimer.

* Redistributions in binary form must reproduce the above copyright notice,
  this list of conditions and the following disclaimer in the documentation
  and/or other materials provided with the distribution.

* Neither the name of the author nor the names of contributors may be used to
  endorse or promote products derived from this software without specific prior
  written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
