'use strict';
// Prints the tool catalogue of the chat harness as JSON (stdout), read from the code itself:
// built-in core tools, the in-app MCP tools (names, descriptions, input schemas, read/write),
// the storage file tools, the curated toolbox manifest and the Drive tool list.
// No network, no state, no secrets; run from anywhere: node dump-tools.cjs <repo-root>
const path = require('node:path');
const fs = require('node:fs');
const root = path.resolve(process.argv[2] || '.');
const server = path.join(root, 'core', 'server');
const out = { core: [], internal: [], storage: [], boxes: [], drive: [] };

const { CORE_TOOLS, TOOL_CAP_DEFAULT, TOOL_CAP_SMALL, TOOL_TOKEN_BUDGET_DEFAULT, TOOL_TOKEN_BUDGET_SMALL } = require(path.join(server, 'toolboxes.cjs'));
out.limits = { TOOL_CAP_DEFAULT, TOOL_CAP_SMALL, TOOL_TOKEN_BUDGET_DEFAULT, TOOL_TOKEN_BUDGET_SMALL };
for (const t of CORE_TOOLS) out.core.push({ name: t.function.name, description: t.function.description, schema: t.function.parameters });

const it = require(path.join(server, 'mcp-internal-tools.cjs'));
const defs = it.createInternalTools({});
for (const [name, d] of Object.entries(defs)) out.internal.push({ name, description: d.description, schema: d.schema || null, write: !!d.write });
for (const [name, d] of Object.entries(it.STORAGE_TOOL_DEFINITIONS || {})) out.storage.push({ name, description: d.description, schema: d.schema || null, write: !!d.write });

const { buildToolboxManifest } = require(path.join(server, 'mcp-toolbox-manifest.cjs'));
out.boxes = buildToolboxManifest({ diaryMcpWrite: true, storageTools: true }).map((b) => ({ id: b.id, server: b.server, label: b.label, description: b.description, tools: b.tools, reads: b.reads }));

const drive = JSON.parse(fs.readFileSync(path.join(server, 'gdrive-tools-list.v1.json'), 'utf8'));
out.drive = (drive.tools || []).map((t) => ({ name: t.name, label: t.label, write: !!t.write }));
process.stdout.write(JSON.stringify(out, null, 1) + '\n');
