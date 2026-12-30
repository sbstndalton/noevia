'use strict';
// Service worker for phone notices ("Novie wrote", and the alarms about her password).
// Only install/activate (skipWaiting + clients.claim), push, notificationclick and pushsubscriptionchange.
// No fetch handler, no cache, no storage.
// Words come strictly from the closed kind list and the ?lang= parameter in this worker's URL; the page to open from its ?page=.

// An alarm has a tag of its own: what she wrote never takes its place.
const NOTICE_TAG = 'noevia-notice';
const NOTICE_ICON = '/icon-192.png';
// The page he switched it on from is the one a press opens (?page= in this worker's URL); a window of the other one is left alone.
const NEXT = new URL(self.location.href).searchParams.get('page') === 'next';
const NOVIE = NEXT ? '/next#/agents' : '/#/agents';
const APP_PATHS = new Set(NEXT ? ['/next', '/next/', '/ui-next.html'] : ['/', '/ui-v2.html', '/index.html']);

const COPY = {
  'en-GB': { title: 'Noevia', 'novie-wrote': 'Novie wrote to you.', 'new-device': 'A new device opened Novie.', 'password-changed': 'The password for Novie was changed or removed.', 'wrong-tries': 'Too many wrong passwords for Novie.', test: 'Test notice from Noevia.', unknown: 'Noevia: something new' },
  'en-US': { title: 'Noevia', 'novie-wrote': 'Novie wrote to you.', 'new-device': 'A new device opened Novie.', 'password-changed': 'The password for Novie was changed or removed.', 'wrong-tries': 'Too many wrong passwords for Novie.', test: 'Test notice from Noevia.', unknown: 'Noevia: something new' },
  'de-DE': { title: 'Noevia', 'novie-wrote': 'Novie hat dir geschrieben.', 'new-device': 'Ein neues Gerät hat Novie geöffnet.', 'password-changed': 'Das Passwort für Novie wurde geändert oder entfernt.', 'wrong-tries': 'Zu viele falsche Passwörter für Novie.', test: 'Testbenachrichtigung von Noevia.', unknown: 'Noevia: etwas Neues' },
  'es-ES': { title: 'Noevia', 'novie-wrote': 'Novie te escribió.', 'new-device': 'Un dispositivo nuevo abrió Novie.', 'password-changed': 'La contraseña de Novie se cambió o se quitó.', 'wrong-tries': 'Demasiadas contraseñas incorrectas para Novie.', test: 'Aviso de prueba de Noevia.', unknown: 'Noevia: algo nuevo' },
  'fr-FR': { title: 'Noevia', 'novie-wrote': 'Novie vous a écrit.', 'new-device': 'Un nouvel appareil a ouvert Novie.', 'password-changed': 'Le mot de passe de Novie a été modifié ou supprimé.', 'wrong-tries': 'Trop de mots de passe incorrects pour Novie.', test: 'Notification de test de Noevia.', unknown: 'Noevia : du nouveau' },
  'it-IT': { title: 'Noevia', 'novie-wrote': 'Novie ti ha scritto.', 'new-device': 'Un nuovo dispositivo ha aperto Novie.', 'password-changed': 'La password di Novie è stata cambiata o rimossa.', 'wrong-tries': 'Troppe password errate per Novie.', test: 'Avviso di prova da Noevia.', unknown: 'Noevia: qualcosa di nuovo' },
  'nb-NO': { title: 'Noevia', 'novie-wrote': 'Novie skrev til deg.', 'new-device': 'En ny enhet åpnet Novie.', 'password-changed': 'Passordet for Novie ble endret eller fjernet.', 'wrong-tries': 'For mange feil passord for Novie.', test: 'Testvarsel fra Noevia.', unknown: 'Noevia: noe nytt' },
  'nl-NL': { title: 'Noevia', 'novie-wrote': 'Novie heeft je geschreven.', 'new-device': 'Een nieuw apparaat heeft Novie geopend.', 'password-changed': 'Het wachtwoord voor Novie is gewijzigd of verwijderd.', 'wrong-tries': 'Te veel verkeerde wachtwoorden voor Novie.', test: 'Testmelding van Noevia.', unknown: 'Noevia: iets nieuws' },
  'pt-BR': { title: 'Noevia', 'novie-wrote': 'Novie escreveu para você.', 'new-device': 'Um novo dispositivo abriu a Novie.', 'password-changed': 'A senha da Novie foi alterada ou removida.', 'wrong-tries': 'Muitas senhas erradas para a Novie.', test: 'Aviso de teste da Noevia.', unknown: 'Noevia: algo novo' },
  'sv-SE': { title: 'Noevia', 'novie-wrote': 'Novie skrev till dig.', 'new-device': 'En ny enhet öppnade Novie.', 'password-changed': 'Lösenordet för Novie ändrades eller togs bort.', 'wrong-tries': 'För många fel lösenord för Novie.', test: 'Testnotis från Noevia.', unknown: 'Noevia: något nytt' },
};

const KNOWN_KINDS = new Set(['novie-wrote', 'new-device', 'password-changed', 'wrong-tries', 'test']);
const ALARMS = new Set(['new-device', 'password-changed', 'wrong-tries']);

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
  return { title: words.title, options: { body: words[kind], tag: ALARMS.has(kind) ? `${NOTICE_TAG}-${kind}` : NOTICE_TAG, icon: NOTICE_ICON } };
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
  const target = new URL(NOVIE, self.location.origin).href;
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
