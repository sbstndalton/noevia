// Shared HTTP/TLS line-hiccup retry helper for Node.js release verifiers.
//
// Rules:
// 1. Failures before the request is sent (name lookup, connect, TLS handshake) are
//    retried for every method: at most 3 tries total, ~10 s connect timeout per try,
//    pauses 1 s and 3 s.
// 2. After the request is sent, only GET and HEAD may be retried on a dropped
//    connection or a timeout without any answer (same limit of 3). POST, PUT,
//    PATCH, DELETE are never retried after sending.
// 3. Any HTTP answer from the app (4xx, 5xx, 502, 503, wrong content) is never
//    retried.
// 4. Every retry logs one line without tokens, cookies, headers, or query strings:
//        line hiccup: <reason>, try <k> of <max>, <path without query>
//    At the end of a run with retries, printSummary() logs the total count.
"use strict";
const http = require("http");
const https = require("https");
const net = require("net");
const tls = require("tls");

const DEFAULT_MAX_TRIES = 3;
const DEFAULT_CONNECT_TIMEOUT_MS = 10_000;
const DEFAULT_BACKOFFS_MS = [1000, 3000];
const SAFE_RETRY_METHODS = new Set(["GET", "HEAD"]);

function safePath(pathOrUrl) {
  try {
    const p = new URL(String(pathOrUrl || "/"), "http://placeholder.invalid").pathname || "/";
    return p.replace(/[\r\n]/g, "");
  } catch {
    return String(pathOrUrl || "/").split(/[?#]/)[0].replace(/[\r\n]/g, "") || "/";
  }
}

function isCertError(err) {
  const code = String(err?.code || "");
  if (
    code.startsWith("CERT_") ||
    code === "UNABLE_TO_VERIFY_LEAF_SIGNATURE" ||
    code.startsWith("UNABLE_TO_GET_ISSUER_CERT") ||
    code === "DEPTH_ZERO_SELF_SIGNED_CERT" ||
    code === "SELF_SIGNED_CERT_IN_CHAIN" ||
    code === "ERR_TLS_CERT_ALTNAME_INVALID"
  ) {
    return true;
  }
  const msg = String(err?.message || "");
  return /ERR_CERT_|self[- ]signed certificate|unable to verify/i.test(msg);
}

function reasonBeforeSend(err, inTls) {
  if (!err || isCertError(err)) return null;
  const code = String(err.code || "");
  if (code === "LINE_TLS_TIMEOUT") return "TLS handshake timed out";
  if (code === "LINE_CONNECT_TIMEOUT") return "connect timed out";
  if (
    code === "ENOTFOUND" ||
    code === "EAI_AGAIN" ||
    code === "EAI_FAIL" ||
    code === "ERR_NAME_NOT_RESOLVED"
  ) {
    return "name lookup failed";
  }
  if (code === "ECONNREFUSED") return "connection refused";
  if (code === "ECONNRESET") return inTls ? "TLS handshake failed" : "connection reset";
  if (inTls) return "TLS handshake failed";
  return "connect failed";
}

function reasonAfterSend(err) {
  if (!err) return null;
  const code = String(err.code || "");
  const msg = String(err.message || "");
  if (code === "LINE_READ_TIMEOUT" || code === "ETIMEDOUT") return "no answer before timeout";
  if (
    code === "ECONNRESET" ||
    code === "EPIPE" ||
    code === "ECONNABORTED" ||
    code === "LINE_SOCKET_CLOSED" ||
    /socket hang up/i.test(msg)
  ) {
    return "connection dropped";
  }
  return null;
}

function classifyPlaywrightError(err, method) {
  if (!err || isCertError(err)) return null;
  const msg = String(err.message || "");
  // Before-send failures are safe for every method.
  if (/ENOTFOUND|EAI_AGAIN|EAI_FAIL|ERR_NAME_NOT_RESOLVED|getaddrinfo/i.test(msg)) {
    return "name lookup failed";
  }
  if (/ECONNREFUSED|ERR_CONNECTION_REFUSED/i.test(msg)) {
    return "connection refused";
  }
  if (/handshake.*timed?\s*out|timed?\s*out.*handshake/i.test(msg)) {
    return "TLS handshake timed out";
  }
  if (/ERR_SSL_|ERR_TLS_|TLS handshake|SSL/i.test(msg)) {
    return "TLS handshake failed";
  }
  // After-send failures are safe only for GET and HEAD.
  if (!SAFE_RETRY_METHODS.has(String(method || "GET").toUpperCase())) {
    return null;
  }
  if (/timeout|timed?\s*out|ETIMEDOUT/i.test(msg)) {
    return "no answer before timeout";
  }
  if (/ECONNRESET|EPIPE|ECONNABORTED|ERR_CONNECTION_RESET|ERR_CONNECTION_CLOSED|socket hang up|aborted/i.test(msg)) {
    return "connection dropped";
  }
  return null;
}

function createTracker({ log } = {}) {
  const write = log || ((line) => console.log(line));
  let summaryPrinted = false;
  const tracker = {
    retries: 0,
    retryMs: 0,
    recordRetry(reason, nextTry, maxTries, path) {
      tracker.retries += 1;
      write(`line hiccup: ${reason}, try ${nextTry} of ${maxTries}, ${safePath(path)}`);
    },
    printSummary() {
      if (tracker.retries > 0 && !summaryPrinted) {
        summaryPrinted = true;
        write(`line hiccups retried: ${tracker.retries}`);
      }
    },
  };
  return tracker;
}

function sleepMs(ms, customSleep) {
  if (ms <= 0) return Promise.resolve();
  return customSleep ? customSleep(ms) : new Promise((r) => setTimeout(r, ms));
}

function backoffFor(attempt, backoffsMs) {
  if (!backoffsMs || !backoffsMs.length) return 0;
  return backoffsMs[Math.min(attempt - 1, backoffsMs.length - 1)];
}

function makeCodeError(code, message) {
  const e = new Error(message);
  e.code = code;
  return e;
}

function connectOnce(urlObj, connectTimeoutMs) {
  const secure = urlObj.protocol === "https:";
  const host = urlObj.hostname;
  const port = urlObj.port ? Number(urlObj.port) : secure ? 443 : 80;

  return new Promise((resolve, reject) => {
    let settled = false;
    let inTls = false;
    let raw = null;
    let tlsSock = null;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      const err = inTls
        ? makeCodeError("LINE_TLS_TIMEOUT", "TLS handshake timed out")
        : makeCodeError("LINE_CONNECT_TIMEOUT", "connect timed out");
      if (tlsSock) tlsSock.destroy();
      if (raw) raw.destroy();
      reject({ err, inTls });
    }, connectTimeoutMs);

    const fail = (err) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (tlsSock) tlsSock.destroy();
      if (raw) raw.destroy();
      reject({ err, inTls });
    };

    raw = net.connect({ host, port });
    raw.once("error", fail);
    raw.once("close", () => {
      if (!settled && !inTls) fail(makeCodeError("ECONNRESET", "connection closed before connect"));
    });
    raw.once("connect", () => {
      if (settled) return;
      if (!secure) {
        settled = true;
        clearTimeout(timer);
        raw.removeListener("error", fail);
        resolve(raw);
        return;
      }
      inTls = true;
      const servername = net.isIP(host) ? undefined : host;
      tlsSock = tls.connect({ socket: raw, servername });
      tlsSock.once("error", fail);
      tlsSock.once("close", () => {
        if (!settled) fail(makeCodeError("ECONNRESET", "TLS connection closed during handshake"));
      });
      tlsSock.once("secureConnect", () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        raw.removeListener("error", fail);
        raw.on("error", () => {}); // handled via tlsSock after handoff
        tlsSock.removeListener("error", fail);
        resolve(tlsSock);
      });
    });
  });
}

function sendRequestOnce(urlObj, socket, { method, headers, body, timeoutMs }) {
  const secure = urlObj.protocol === "https:";
  const mod = secure ? https : http;
  const host = urlObj.hostname;
  const port = urlObj.port ? Number(urlObj.port) : secure ? 443 : 80;
  const pathWithQuery = `${urlObj.pathname || "/"}${urlObj.search || ""}`;
  const attemptStartMs = Date.now();

  return new Promise((resolve, reject) => {
    let settled = false;
    let timer = null;
    const clearTimer = () => {
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
    };
    const req = mod.request({
      protocol: urlObj.protocol,
      hostname: host,
      port,
      path: pathWithQuery,
      method,
      headers,
      agent: false,
      createConnection: () => socket,
    });

    const fail = (err) => {
      if (settled) return;
      settled = true;
      clearTimer();
      req.destroy();
      reject(err);
    };

    if (timeoutMs > 0) {
      timer = setTimeout(() => {
        fail(makeCodeError("LINE_READ_TIMEOUT", "no answer before timeout"));
      }, timeoutMs);
    }

    req.once("error", fail);
    req.once("close", () => {
      if (!settled) fail(makeCodeError("LINE_SOCKET_CLOSED", "connection closed without response"));
    });
    req.once("response", (res) => {
      if (settled) return;
      settled = true;
      clearTimer();
      resolve({ res, req, attemptStartMs });
    });

    if (body !== undefined && body !== null) {
      req.end(body);
    } else {
      req.end();
    }
  });
}

function makeSetCookieGetter(headers) {
  const sc = headers && headers["set-cookie"];
  if (!sc) return () => [];
  const arr = Array.isArray(sc) ? sc : [String(sc)];
  return () => arr;
}

async function openAttempt(urlStr, opts = {}) {
  const urlObj = new URL(urlStr);
  if (urlObj.protocol !== "http:" && urlObj.protocol !== "https:") {
    throw new Error(`unsupported URL protocol: ${urlObj.protocol}`);
  }
  const method = String(opts.method || "GET").toUpperCase();
  const headers = opts.headers || {};
  const body = opts.body;
  const timeoutMs = opts.timeoutMs ?? 30_000;
  const connectTimeoutMs = opts.connectTimeoutMs ?? DEFAULT_CONNECT_TIMEOUT_MS;
  const maxTries = opts.maxTries ?? DEFAULT_MAX_TRIES;
  const backoffsMs = opts.backoffsMs ?? DEFAULT_BACKOFFS_MS;
  const tracker = opts.tracker || createTracker();
  const connectOnly = Boolean(opts.connectOnly);
  const canRetryAfterSend = !connectOnly && SAFE_RETRY_METHODS.has(method);
  const dispPath = safePath(urlObj.pathname);

  let localRetries = 0;
  let localRetryMs = 0;

  for (let attempt = 1; attempt <= maxTries; attempt += 1) {
    const t0 = Date.now();
    let socket;
    try {
      socket = await connectOnce(urlObj, connectTimeoutMs);
    } catch (wrapped) {
      const err = wrapped?.err || wrapped;
      const inTls = Boolean(wrapped?.inTls);
      const reason = reasonBeforeSend(err, inTls);
      if (!reason || attempt >= maxTries) {
        throw err;
      }
      localRetries += 1;
      tracker.recordRetry(reason, attempt + 1, maxTries, dispPath);
      await sleepMs(backoffFor(attempt, backoffsMs), opts.sleep);
      const dt = Date.now() - t0;
      localRetryMs += dt;
      tracker.retryMs += dt;
      continue;
    }

    try {
      const out = await sendRequestOnce(urlObj, socket, { method, headers, body, timeoutMs });
      return { ...out, lineRetries: localRetries, retryMs: localRetryMs, timeoutMs };
    } catch (sendErr) {
      if (canRetryAfterSend && attempt < maxTries) {
        const reason = reasonAfterSend(sendErr);
        if (reason) {
          localRetries += 1;
          tracker.recordRetry(reason, attempt + 1, maxTries, dispPath);
          await sleepMs(backoffFor(attempt, backoffsMs), opts.sleep);
          const dt = Date.now() - t0;
          localRetryMs += dt;
          tracker.retryMs += dt;
          continue;
        }
      }
      throw sendErr;
    }
  }
  throw new Error("unreachable retry loop exit");
}

function readBodyText(res, remainingMs) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let settled = false;
    let timer = null;
    const done = (fn, val) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      fn(val);
    };
    if (remainingMs > 0) {
      timer = setTimeout(() => {
        res.destroy();
        done(reject, makeCodeError("LINE_READ_TIMEOUT", "response body timed out"));
      }, remainingMs);
    }
    res.on("data", (c) => chunks.push(c));
    res.once("end", () => done(resolve, Buffer.concat(chunks).toString("utf8")));
    res.once("error", (err) => done(reject, err));
    res.once("aborted", () => done(reject, makeCodeError("LINE_SOCKET_CLOSED", "response aborted")));
  });
}

async function request(urlStr, opts = {}) {
  const { res, attemptStartMs, lineRetries, retryMs, timeoutMs } = await openAttempt(urlStr, opts);
  const elapsed = Date.now() - attemptStartMs;
  const remaining = timeoutMs > 0 ? Math.max(1000, timeoutMs - elapsed) : 0;
  // Response received: NEVER retry regardless of status code or body read outcome.
  const text = await readBodyText(res, remaining);
  const getSetCookie = makeSetCookieGetter(res.headers);
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {}
  return {
    status: res.statusCode || 0,
    ok: (res.statusCode || 0) >= 200 && (res.statusCode || 0) < 300,
    headers: { ...res.headers, getSetCookie },
    text,
    json,
    lineRetries,
    retryMs,
    attemptMs: Date.now() - attemptStartMs,
  };
}

async function openStream(urlStr, opts = {}) {
  // Streams and long chat answers: ONLY rule 1 (before-send retries).
  const { res, req, attemptStartMs, lineRetries, retryMs } = await openAttempt(urlStr, {
    ...opts,
    connectOnly: true,
  });
  const getSetCookie = makeSetCookieGetter(res.headers);
  return {
    status: res.statusCode || 0,
    ok: (res.statusCode || 0) >= 200 && (res.statusCode || 0) < 300,
    headers: { ...res.headers, getSetCookie },
    res,
    req,
    attemptStartMs,
    lineRetries,
    retryMs,
  };
}

async function retryPlaywright(fn, method, urlStr, opts = {}) {
  const maxTries = opts.maxTries ?? DEFAULT_MAX_TRIES;
  const backoffsMs = opts.backoffsMs ?? DEFAULT_BACKOFFS_MS;
  const tracker = opts.tracker || createTracker();
  const dispPath = safePath(urlStr);

  for (let attempt = 1; attempt <= maxTries; attempt += 1) {
    const t0 = Date.now();
    try {
      return await fn();
    } catch (err) {
      const reason = classifyPlaywrightError(err, method);
      if (!reason || attempt >= maxTries) {
        throw err;
      }
      tracker.recordRetry(reason, attempt + 1, maxTries, dispPath);
      await sleepMs(backoffFor(attempt, backoffsMs), opts.sleep);
      tracker.retryMs += Date.now() - t0;
    }
  }
  throw new Error("unreachable retry loop exit");
}

module.exports = {
  DEFAULT_MAX_TRIES,
  DEFAULT_CONNECT_TIMEOUT_MS,
  DEFAULT_BACKOFFS_MS,
  SAFE_RETRY_METHODS,
  safePath,
  isCertError,
  reasonBeforeSend,
  reasonAfterSend,
  classifyPlaywrightError,
  createTracker,
  request,
  openStream,
  retryPlaywright,
};
