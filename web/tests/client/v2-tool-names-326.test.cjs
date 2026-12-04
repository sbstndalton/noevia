'use strict';
// web#326: a tool is shown by a plain, translated label, never by its raw id. The chat tool card for the web
// search tool once read "tavily_search" (a vendor name in snake_case). Every in-app tool id the server sends is
// worded in all 9 locales without a vendor word; a third party's tool reads as its own name made readable; the
// raw id stays in a title attribute for debugging, and a search finds a tool by its id or by its label.
// Rendered in jsdom through Vite's SSR pipeline (tests/client/v2-dom-harness.cjs); layout is checked in real Chrome
// (qa/v2-tool-names-326.cjs).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { catalogue, LOCALES } = require('./i18n-catalogue.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

// Every in-app tool id, as noevia-rs main sends it:
//   bins/noevia-server/src/mcp_toolbox_manifest.json (one box per line: diary … nextcloud-cookbook),
//   bins/noevia-server/src/mcp_internal_tools.v1.json (diary_append, project_*, storage_*),
//   contracts/builtin-toolboxes.json (core, offline-wikipedia, gdrive),
//   bins/noevia-server/src/toolbox_routes.rs (the code box: read_repository, edit_file, execute_command),
//   crates/chat-prepare/src/toolboxes.rs (PAGE_SAVE = space_page_save).
const IN_APP_TOOL_IDS = [
  'get_current_time', 'read_project_file', 'wikipedia_search', 'wikipedia_read', 'drive_search_files', 'drive_read_file',
  'drive_get_metadata', 'drive_list_recent', 'drive_create_file', 'drive_update_file', 'drive_trash_file', 'read_repository',
  'edit_file', 'execute_command', 'space_page_save', 'diary_read_today', 'diary_read_month', 'diary_list_months', 'diary_append',
  'project_list_files', 'project_read_file', 'project_search', 'project_create_file', 'project_append_file',
  'project_replace_text', 'storage_list_folder', 'storage_read_file', 'storage_find_files', 'storage_write_file',
  'storage_create_folder', 'storage_delete_file', 'tavily_search', 'tavily_extract', 'tavily_research', 'tavily_crawl',
  'tavily_map', 'nc_notes_search_notes', 'nc_notes_get_note', 'nc_notes_get_attachment', 'nc_notes_create_note',
  'nc_notes_append_content', 'nc_notes_update_note', 'nc_notes_delete_note', 'nc_calendar_list_calendars',
  'nc_calendar_list_events', 'nc_calendar_get_event', 'nc_calendar_get_upcoming_events', 'nc_calendar_find_availability',
  'nc_calendar_create_event', 'nc_calendar_update_event', 'nc_calendar_delete_event', 'nc_calendar_create_meeting',
  'nc_calendar_manage_calendar', 'nc_calendar_bulk_operations', 'nc_calendar_list_todos', 'nc_calendar_search_todos',
  'nc_calendar_create_todo', 'nc_calendar_update_todo', 'nc_calendar_complete_todo', 'nc_calendar_delete_todo',
  'nc_webdav_list_directory', 'nc_webdav_read_file', 'nc_webdav_search_files', 'nc_webdav_find_by_name',
  'nc_webdav_find_by_type', 'nc_webdav_list_favorites', 'nc_webdav_write_file', 'nc_webdav_create_directory',
  'nc_webdav_move_resource', 'nc_webdav_copy_resource', 'nc_webdav_delete_resource', 'nc_webdav_list_comments',
  'nc_webdav_create_comment', 'nc_share_list', 'nc_share_get', 'nc_share_create', 'nc_share_create_public_link',
  'nc_share_update', 'nc_share_delete', 'nc_mail_list_accounts', 'nc_mail_list_mailboxes', 'nc_mail_list_messages',
  'nc_mail_get_message', 'nc_mail_get_message_source', 'nc_mail_get_attachment', 'nc_mail_set_flags', 'nc_mail_move_message',
  'nc_mail_delete_message', 'nc_mail_create_tag', 'nc_mail_set_tag', 'nc_mail_remove_tag', 'nc_mail_send_message',
  'nc_contacts_list_addressbooks', 'nc_contacts_list_contacts', 'nc_contacts_search_contacts', 'nc_contacts_create_contact',
  'nc_contacts_update_contact', 'nc_contacts_delete_contact', 'nc_contacts_create_addressbook', 'nc_contacts_delete_addressbook',
  'talk_list_conversations', 'talk_get_conversation', 'talk_get_messages', 'talk_list_participants', 'talk_list_reactions',
  'talk_send_message', 'talk_mark_as_read', 'talk_react', 'talk_remove_reaction', 'talk_create_conversation',
  'talk_add_participant', 'nc_tables_list_tables', 'nc_tables_get_schema', 'nc_tables_read_table', 'nc_tables_insert_row',
  'nc_tables_update_row', 'nc_tables_delete_row', 'deck_get_boards', 'deck_get_board', 'deck_get_board_overview',
  'deck_get_stacks', 'deck_get_stack', 'deck_get_cards', 'deck_get_card', 'deck_create_card', 'deck_update_card',
  'deck_delete_card', 'deck_get_archived_stacks', 'deck_archive_card', 'deck_unarchive_card', 'deck_reorder_card',
  'deck_move_card_to_board', 'deck_assign_user_to_card', 'deck_unassign_user_from_card', 'deck_assign_dependent_card',
  'deck_remove_dependent_card', 'deck_get_labels', 'deck_get_label', 'deck_create_board', 'deck_create_stack',
  'deck_update_stack', 'deck_delete_stack', 'deck_create_label', 'deck_update_label', 'deck_delete_label',
  'deck_assign_label_to_card', 'deck_remove_label_from_card', 'deck_get_card_comments', 'deck_list_attachments',
  'deck_create_card_comment', 'deck_update_card_comment', 'deck_delete_card_comment', 'deck_attach_file', 'deck_attach_note',
  'deck_delete_attachment', 'collectives_get_collectives', 'collectives_get_pages', 'collectives_get_page',
  'collectives_search_pages', 'collectives_get_tags', 'collectives_create_page', 'collectives_move_page',
  'collectives_set_page_emoji', 'collectives_create_tag', 'collectives_assign_tag', 'collectives_remove_tag',
  'collectives_get_trashed_pages', 'collectives_get_trashed_collectives', 'collectives_create_collective',
  'collectives_set_collective_emoji', 'collectives_trash_collective', 'collectives_restore_collective',
  'collectives_delete_collective', 'collectives_trash_page', 'collectives_restore_page', 'nc_news_list_folders',
  'nc_news_list_feeds', 'nc_news_list_items', 'nc_news_get_item', 'nc_news_get_starred_items', 'nc_news_get_unread_items',
  'nc_news_get_feed_health', 'nc_news_get_status', 'nc_cookbook_list_recipes', 'nc_cookbook_get_recipe',
  'nc_cookbook_search_recipes', 'nc_cookbook_list_categories', 'nc_cookbook_get_recipes_in_category',
  'nc_cookbook_list_keywords', 'nc_cookbook_get_recipes_with_keywords', 'nc_cookbook_import_recipe', 'nc_cookbook_create_recipe',
  'nc_cookbook_update_recipe', 'nc_cookbook_delete_recipe',
];
// Vendor, product-family and model-family words no tool label may carry.
const VENDOR = /tavily|nextcloud|google|webdav|kiwix|openai|anthropic|gemini|qwen|llama|gpt|claude|mistral|deepseek/i;

const CALLS = [
  { name: 'tavily_search', args: '{"query":"weather"}', status: 'done', result: 'ok' },
  { name: 'wikipedia_search', args: '{"query":"otters"}', status: 'done', result: 'ok' },
  { name: 'diary_read_month', args: '{"month":"2026-12"}', status: 'done', result: 'ok' },
  { name: 'acme_lookup_customer', args: '{"id":"7"}', status: 'done', result: 'ok' },
];

test('chat tool cards: "tavily_search" reads "Web search", nothing visible says tavily, and the raw id is the title', async () => {
  await withDom(server, { role: 'member', hash: '#/chat' }, async (d) => {
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    await d.mount(d.React.createElement(ToolCalls, { calls: CALLS }));
    await d.waitFor(() => d.qa('ul li button').length === CALLS.length, { what: 'four tool cards' });
    const labels = d.qa('ul li button').map((b) => b.querySelector('span').textContent);
    assert.deepEqual(labels, ['Web search', 'Wikipedia search', 'Read diary month', 'Acme lookup customer']);
    assert.equal(/tavily/i.test(d.text()), false, `no vendor name in: ${d.text()}`);
    assert.equal(/_/.test(labels.join(' ')), false, `no snake_case id shown: ${labels.join(' | ')}`);
    const titles = d.qa('ul li button span[title]').map((s) => s.getAttribute('title'));
    assert.deepEqual(titles, CALLS.map((c) => c.name), 'each card keeps its raw id in a title attribute');
  });
});

test('chat tool cards: a third-party tool reads as its own name made readable; in German the in-app ones translate', async () => {
  await withDom(server, { role: 'member', hash: '#/chat', language: 'de-DE' }, async (d) => {
    const { registerCatalogue } = await d.ssr('/src/shared/i18n/core.ts');
    const { DE_DE } = await d.ssr('/src/shared/i18n/de-DE.ts');
    registerCatalogue('de-DE', DE_DE);
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    await d.mount(d.React.createElement(ToolCalls, { calls: CALLS }));
    await d.waitFor(() => d.qa('ul li button').length === CALLS.length, { what: 'four tool cards' });
    const labels = d.qa('ul li button').map((b) => b.querySelector('span').textContent);
    assert.equal(labels[0], 'Websuche');
    assert.equal(labels[3], 'Acme lookup customer');
    assert.equal(/tavily/i.test(d.text()), false);
  });
});

test('every in-app tool id has a label in all 9 locales, and no label carries a vendor word', () => {
  assert.equal(IN_APP_TOOL_IDS.length, new Set(IN_APP_TOOL_IDS).size, 'the fixture has no duplicates');
  for (const loc of LOCALES) {
    const cat = catalogue(loc);
    for (const id of IN_APP_TOOL_IDS) {
      const text = cat[`tool.label.${id}`];
      assert.equal(typeof text === 'string' && text.trim().length > 0, true, `${loc} words ${id}`);
      assert.equal(VENDOR.test(text), false, `${loc} tool.label.${id} = ${text}`);
      assert.equal(text.includes('_'), false, `${loc} tool.label.${id} is words, not an id: ${text}`);
      assert.equal(text.charAt(0), text.charAt(0).toLocaleUpperCase(loc), `${loc} tool.label.${id} starts with a capital: ${text}`);
    }
    const extra = Object.keys(cat).filter((k) => k.startsWith('tool.label.') && !IN_APP_TOOL_IDS.includes(k.slice('tool.label.'.length)));
    assert.deepEqual(extra, [], `${loc} words only tools the server has`);
  }
});

const PERMITTED = [
  { id: 'web-search', label: 'Web search', description: 'Search the web', source: 'mcp', inApp: true, state: 'available', reason: null, active: true,
    tools: [
      { name: 'tavily_search', description: 'Search the web', write: false, permission: 'allowed', reason: null },
      { name: 'tavily_extract', description: 'Read pages', write: false, permission: 'allowed', reason: null },
      { name: 'tavily_newthing', description: 'A tool this build has no words for', write: false, permission: 'allowed', reason: null },
    ] },
  { id: 'acme-crm', label: 'Acme CRM', description: 'Look up customers', source: 'mcp', state: 'available', reason: null, active: true,
    tools: [{ name: 'acme_lookup_customer', description: 'Find a customer', write: false, permission: 'allowed', reason: null }] },
];

test('catalogue search: a tool is found by its raw id and by its label, and its row shows the label', async () => {
  const { filterCatalogue } = await server.ssrLoadModule('/src/shared/tool-catalogue.ts');
  const en = catalogue('en-GB');
  const t = (k) => en[k] ?? k;
  const tools = (q) => filterCatalogue(PERMITTED, q, t).filter((r) => r.kind === 'tool');
  assert.deepEqual(tools('tavily_extract').map((r) => [r.name, r.label]), [['tavily_extract', 'Read a web page']], 'by id');
  assert.deepEqual(tools('read a web page').map((r) => r.name), ['tavily_extract'], 'by label');
  assert.deepEqual(tools('newthing').map((r) => r.label), ['Newthing'], 'an unworded in-app id loses its vendor prefix');
  assert.deepEqual(tools('acme_lookup').map((r) => r.label), ['Acme lookup customer'], 'a third-party tool keeps its own name');
  for (const r of filterCatalogue(PERMITTED, 'search', t)) if (r.boxId === 'web-search') assert.equal(/tavily/i.test(r.label), false, r.label);
});

test('Settings > Integrations tool search: a tool is found by its raw id and by its label', async () => {
  const { groupTools } = await server.ssrLoadModule('/src/v2/lib/connections-model.ts');
  const DRIVE = [
    { name: 'drive_search_files', label: 'drive_search_files', write: false, mode: 'allow' },
    { name: 'drive_trash_file', label: 'drive_trash_file', write: true, mode: 'ask' },
  ];
  const found = (q) => groupTools(DRIVE, q).flatMap((g) => g.tools.map((x) => [x.name, x.label]));
  assert.deepEqual(found('drive_trash'), [['drive_trash_file', 'Move a drive file to the bin']]);
  assert.deepEqual(found('search drive files'), [['drive_search_files', 'Search drive files']]);
});

test('Agents > Access: each tool in a box reads as its label, with the raw id as its title', async () => {
  const handler = (rel) => {
    if (rel.startsWith('/api/toolboxes/permitted')) return { mode: 'chat', boxes: PERMITTED };
    if (rel === '/api/toolboxes') return { toolboxes: PERMITTED.map((b) => ({ id: b.id, label: b.label, description: b.description, source: b.source, inApp: b.inApp, toolCount: b.tools.length, estTokens: 100 })), mcp: { enabled: true } };
    return undefined;
  };
  await withDom(server, { role: 'member', hash: '#/agents', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { AccessTab } = await d.ssr('/src/v2/surfaces/Agents.tsx');
    await d.mount(d.React.createElement(AccessTab, { lean: true }));
    await d.waitFor(() => d.text().includes('Acme CRM'), { what: 'the live tool list' });
    for (const trigger of d.qa('button[aria-expanded="false"]').filter((b) => /Web search|Acme CRM/.test(b.textContent))) await d.click(trigger);
    // The tool rows of both opened boxes (each row: its name, then its permission).
    const rows = () => d.qa('div[data-state="open"] > span').map((row) => row.firstElementChild);
    await d.waitFor(() => rows().length === 4, { what: 'the four tool rows of the opened boxes' });
    assert.deepEqual(rows().map((n) => n.textContent), ['Web search', 'Read a web page', 'Newthing', 'Acme lookup customer']);
    assert.deepEqual(rows().map((n) => n.getAttribute('title')), ['tavily_search', 'tavily_extract', 'tavily_newthing', 'acme_lookup_customer']);
    assert.equal(/tavily/i.test(d.text()), false, `no vendor name in: ${d.text()}`);
  });
});

test('a declined write names the tool by its label, as the card did', async () => {
  const { pausedNoteText } = await server.ssrLoadModule('/src/shared/chat-labels.ts');
  const { translate, translatePlural } = await server.ssrLoadModule('/src/shared/i18n/core.ts');
  const t = Object.assign((k, p) => translate('en-GB', k, p), { plural: (k, n, p) => translatePlural('en-GB', k, n, p) });
  const text = pausedNoteText(t, { reason: 'declined', applied: 0, declined: ['nc_share_create_public_link', 'acme_send'] });
  assert.equal(text.includes('Create a public link'), true, text);
  assert.equal(text.includes('Acme send'), true, text);
  assert.equal(/_/.test(text), false, `no raw id in: ${text}`);
});
