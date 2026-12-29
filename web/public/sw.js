'use strict';
// Service worker for phone notices ("Novie wrote").
// Only install/activate (skipWaiting + clients.claim), push, notificationclick and pushsubscriptionchange.
// No fetch handler, no cache, no storage.
// Words come strictly from the closed kind list and the ?lang= parameter in this worker's URL.

const NOTICE_TAG = 'noevia-notice';
const NOTICE_ICON = '/icon-192.png';
const NOVIE_HASH = '/#/agents';
const APP_PATHS = new Set(['/', '/ui-v2.html', '/index.html']);

const COPY = {
  'en-GB': { title: 'Noevia', 'novie-wrote': 'Novie wrote to you.', test: 'Test notice from Noevia.', unknown: 'Noevia: something new' },
  'en-US': { title: 'Noevia', 'novie-wrote': 'Novie wrote to you.', test: 'Test notice from Noevia.', unknown: 'Noevia: something new' },
  'de-DE': { title: 'Noevia', 'novie-wrote': 'Novie hat dir geschrieben.', test: 'Testbenachrichtigung von Noevia.', unknown: 'Noevia: etwas Neues' },
  'es-ES': { title: 'Noevia', 'novie-wrote': 'Novie te escribió.', test: 'Aviso de prueba de Noevia.', unknown: 'Noevia: algo nuevo' },
  'fr-FR': { title: 'Noevia', 'novie-wrote': 'Novie vous a écrit.', test: 'Notification de test de Noevia.', unknown: 'Noevia : du nouveau' },
  'it-IT': { title: 'Noevia', 'novie-wrote': 'Novie ti ha scritto.', test: 'Avviso di prova da Noevia.', unknown: 'Noevia: qualcosa di nuovo' },
  'nb-NO': { title: 'Noevia', 'novie-wrote': 'Novie skrev til deg.', test: 'Testvarsel fra Noevia.', unknown: 'Noevia: noe nytt' },
  'nl-NL': { title: 'Noevia', 'novie-wrote': 'Novie heeft je geschreven.', test: 'Testmelding van Noevia.', unknown: 'Noevia: iets nieuws' },
  'pt-BR': { title: 'Noevia', 'novie-wrote': 'Novie escreveu para você.', test: 'Aviso de teste da Noevia.', unknown: 'Noevia: algo novo' },
  'sv-SE': { title: 'Noevia', 'novie-wrote': 'Novie skrev till dig.', test: 'Testnotis från Noevia.', unknown: 'Noevia: något nytt' },
};

const KNOWN_KINDS = new Set(['novie-wrote', 'test']);

function workerLocale() {
  try {
    const lang = new URL(self.location.href).searchParams.get('lang') || '';
    return Object.prototype.hasOwnProperty.call(COPY, lang) ? lang : 'en-GB';
  } catch {
    return 'en-GB';
  }
}

function noticeForPayload(rawText) {
  const words = COPY[workerLocale()];
  let kind = null;
  if (typeof rawText === 'string' && rawText.length > 0 && rawText.length <= 512) {
    try {
      const parsed = JSON.parse(rawText);
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed) && parsed.v === 1 && typeof parsed.kind === 'string' && KNOWN_KINDS.has(parsed.kind)) {
        kind = parsed.kind;
      }
    } catch {
      kind = null;
    }
  }
  if (!kind) return { title: words.unknown, options: { tag: NOTICE_TAG, icon: NOTICE_ICON } };
  return { title: words.title, options: { body: words[kind], tag: NOTICE_TAG, icon: NOTICE_ICON } };
}

function canShowNovie(clientUrl) {
  try {
    const u = new URL(clientUrl);
    return u.origin === self.location.origin && APP_PATHS.has(u.pathname);
  } catch {
    return false;
  }
}

// The address does not tell a signed-out page from the app, so the window is asked. One that is asleep does not answer in time: then a new one opens.
const ANSWER_MS = 1000;
function isSignedIn(client) {
  return new Promise((resolve) => {
    const channel = new MessageChannel();
    const done = (yes) => { clearTimeout(timer); channel.port1.close(); resolve(yes); };
    const timer = setTimeout(() => done(false), ANSWER_MS);
    channel.port1.onmessage = (event) => done(event.data === true);
    try { client.postMessage({ type: 'noevia:can-open' }, [channel.port2]); } catch { done(false); }
  });
}

// Activate updates and language changes immediately so controlled tabs do not stay on a stale worker.
self.addEventListener('install', (event) => {
  event.waitUntil(self.skipWaiting());
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

self.addEventListener('push', (event) => {
  let raw = '';
  try {
    raw = event && event.data && typeof event.data.text === 'function' ? event.data.text() : '';
  } catch {
    raw = '';
  }
  const notice = noticeForPayload(raw);
  event.waitUntil(self.registration.showNotification(notice.title, notice.options));
});

self.addEventListener('notificationclick', (event) => {
  if (event && event.notification && typeof event.notification.close === 'function') {
    event.notification.close();
  }
  const target = new URL(NOVIE_HASH, self.location.origin).href;
  event.waitUntil((async () => {
    const list = (await self.clients.matchAll({ type: 'window', includeUncontrolled: true })).filter((c) => canShowNovie(c.url));
    const able = await Promise.all(list.map(isSignedIn));
    for (const client of list.filter((_, i) => able[i])) {
      try {
        await client.focus();
        client.postMessage({ type: 'noevia:open-novie' });
        return;
      } catch {
        // Focus failed for this window; try another or open a new window.
      }
    }
    await self.clients.openWindow(target);
  })());
});

self.addEventListener('pushsubscriptionchange', (event) => {
  event.waitUntil((async () => {
    const list = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
    for (const client of list) {
      if (typeof client.postMessage === 'function') {
        try { client.postMessage({ type: 'noevia:push-subscription-changed' }); } catch { /* ignore */ }
      }
    }
  })());
});
