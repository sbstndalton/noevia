'use strict';
// Review A3: a server-supplied sign-in address is opened or linked only when it is https (a home Nextcloud may be plain http).
// Anything else (javascript:, data:, a relative or broken address) closes the tab that was opened for it and fails with a plain sentence.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('httpsUrl accepts https only; webUrl accepts http and https', async () => {
  await withDom(server, {}, async (d) => {
    const { httpsUrl, webUrl } = await d.ssr('/src/v2/lib/safe-url.ts');
    assert.equal(httpsUrl('https://www.google.com/device'), 'https://www.google.com/device');
    for (const bad of ['javascript:alert(1)', 'data:text/html,x', 'http://google.com/device', '//evil.example/x', '/relative', 'not a url', '', undefined, null, 5]) assert.equal(httpsUrl(bad), undefined, String(bad));
    assert.equal(webUrl('http://nextcloud.lan/login'), 'http://nextcloud.lan/login');
    assert.equal(webUrl('https://cloud.example/login'), 'https://cloud.example/login');
    assert.equal(webUrl('javascript:alert(1)'), undefined);
    assert.equal(webUrl('ftp://x/y'), undefined);
  });
});

function fakeTab(d) {
  const tab = { location: { href: '' }, opener: 'x', closed: false, close() { this.closed = true; } };
  d.w.open = () => tab;
  return tab;
}

test('Google Drive connect (Integrations): a javascript: address is never opened; the tab closes and the failure is plain', async () => {
  const handler = (rel, method) => (rel === '/api/connectors/gdrive/connect' && method === 'POST' ? { state: 'pending', userCode: 'ABCD-EFGH', verificationUrl: 'javascript:alert(1)' } : undefined);
  await withDom(server, { handler }, async (d) => {
    const tab = fakeTab(d);
    const { connectDriveAccount } = await d.ssr('/src/v2/data/connections-api.ts');
    await assert.rejects(() => connectDriveAccount(), /not a secure web address/);
    assert.equal(tab.closed, true);
    assert.equal(tab.location.href, '');
  });
});

test('Google Drive connect (Integrations): an https address is opened with no opener', async () => {
  const handler = (rel, method) => (rel === '/api/connectors/gdrive/connect' && method === 'POST' ? { state: 'pending', userCode: 'ABCD-EFGH', verificationUrl: 'https://www.google.com/device' } : undefined);
  await withDom(server, { handler }, async (d) => {
    const tab = fakeTab(d);
    const { connectDriveAccount } = await d.ssr('/src/v2/data/connections-api.ts');
    const next = await connectDriveAccount();
    assert.equal(tab.location.href, 'https://www.google.com/device');
    assert.equal(tab.opener, null);
    assert.equal(next.verificationUrl, 'https://www.google.com/device');
  });
});

test('Google Drive connect (Backups): an http address is refused, and a status that carries one loses it before any link is drawn', async () => {
  const handler = (rel, method) => {
    if (rel === '/api/admin/offsite-backup/google/connect' && method === 'POST') return { configured: true, state: 'pending', userCode: 'A', verificationUrl: 'http://google.example/device' };
    if (rel === '/api/admin/offsite-backup') return { enabled: true, ready: true, google: { configured: true, state: 'pending', userCode: 'A', verificationUrl: 'data:text/html,x' } };
    return undefined;
  };
  await withDom(server, { handler }, async (d) => {
    const tab = fakeTab(d);
    const { connectDrive, fetchBackupStatus } = await d.ssr('/src/v2/data/backup-api.ts');
    await assert.rejects(() => connectDrive(), /not a secure web address/);
    assert.equal(tab.closed, true);
    assert.equal(tab.location.href, '');
    const status = await fetchBackupStatus();
    assert.equal(status.google.verificationUrl, undefined);
    assert.equal(status.google.userCode, 'A');
  });
});
