'use strict';
// Service worker for phone notices ("Novie wrote").
// Only push, notificationclick and pushsubscriptionchange. No fetch handler, no cache, no storage.
// Words come strictly from the closed kind list and the ?lang= parameter in this worker's URL.

const NOTICE_TAG = 'noevia-notice';
const NOTICE_ICON = '/icon-192.png';
const NOVIE_HASH = '/#/agents';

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
    const list = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
    for (const client of list) {
      let sameOrigin = false;
      try {
        sameOrigin = new URL(client.url).origin === self.location.origin;
      } catch {
        sameOrigin = false;
      }
      if (!sameOrigin) continue;
      if (typeof client.postMessage === 'function') {
        try { client.postMessage({ type: 'noevia:open-novie' }); } catch { /* ignore */ }
      }
      if (typeof client.focus === 'function') {
        await client.focus();
        return;
      }
    }
    if (typeof self.clients.openWindow === 'function') {
      await self.clients.openWindow(target);
    }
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
