# Connectors, safe mail, and generative UI (spec for backend + v2)

Owner wishes, 2026-11-28. Order of work: (1) markdown + testing fixes (in progress), (2) connectors + approval cards, (3) generative UI.

## 1. Connectors (Google Calendar, Gmail, Drive, others)
- Reuse the existing Customise -> Connectors / Plugins (MCP) path and the write-approval cards (#666, #769 untrusted-text flag).
- Each connector has separate **read** and **write** toggles, and a per-connector **auto-approve** switch.
- Optional global **Full auto** mode: visible banner, audit log of every action, one-click kill switch, default OFF, never enabled on the owner account without his explicit yes. The untrusted-text (prompt-injection) guard stays on in Full auto.
- Model providers (ChatGPT / Gemini) connect only as API providers (local-first rule); connectors work the same whichever model drives them.

## 2. Mail policy (owner decision)
- **Default: READ-ONLY.** Agent may read mail and tell the owner (Agents -> Feed summaries/alerts). It must never send, reply, forward, delete, label, archive or draft.
- Enforce at the connector: request only a read-only Google scope; do not expose write tools. A prompt rule alone is not enough.
- **Opt-in "draft + send with approval":** separate compose/send scope requested only when enabled. Agent drafts; an approval card shows recipient, subject, full body; owner may edit; Approve sends, Reject discards. Send is NEVER auto-approved, even in Full auto. Delete/archive/label/forward stay off.

## 3. Generative UI in chat (like ChatGPT "Intelligent UI" / Gemini "Dynamic View")
- Default (OpenAI-style): fixed component catalog + streaming renderer. Components: choice buttons, form, stepper/checklist, table, chart, diagram, code/diff, approval card, progress/timeline, collapsible explainer. Model emits a small JSON UI spec as a tool call; text streams first, the UI appears progressively. Schema-validated; invalid spec falls back to plain text.
- User interactions (button, form submit) return to the agent as a structured tool result / message.
- Optional (Gemini-style, big models only, off by default): model-written HTML/CSS/JS in a sandboxed iframe, no network, no cookies, no parent access.
- Never let the model inject arbitrary HTML/JS into the main page.
- Small local models: keep the schema tiny, give few-shot examples, constrain output with JSON grammar.
- Backend needs: a `render_ui` tool + schema, system-prompt guidance on when to use UI vs text, interaction callback route, audit log. v2 needs: the renderer, interaction handling, approval-card component.
