// Mounted once by KeepsLights for /next: drives the prototype's missing movements without editing
// NovieChat.tsx, guard files, or the dots engine.
//
// What it drives (all disabled under reduced motion, all strictly blocked on Allow cards):
//   1. State wash pool (`nx-alive-wash`) on task rows, task question card, and message box when a
//      real task transitions into `needs` or `ready` (synced +650 ms with the dot wave). Never in Diary.
//   2. FLIP glide on Tasks rows/headings when tasks arrive, leave, or change group (340 ms spring).
//   3. Subtle 200 ms / 6 px entrance on newly appended chat messages (after initial load only).
//   4. Subtle 200 ms / 3 px entrance on the header status line when its real state text changes.
//   5. Subtle 200 ms / 6 px entrance on sub-view changes inside Tasks and Diary (e.g. list <-> task).
import { useEffect, useRef } from 'react';
import { useTaskLights } from '../../lib/dots/task-lights';
import { usePrefersReducedMotion } from '../../lib/motion';
import { glideTo, snapshotBoxes, type RectBox } from './glide';
import {
  ALIVE,
  diffTaskWashes,
  hasApprovalGuard,
  isDiaryHash,
  washDelayMs,
  type ActiveWash,
} from './motion';
import { applyMorph, captureMorph, taskIdFromHash, type PendingMorph } from './task-morph';
import './alive.css';

function clearWashClasses(root: ParentNode = document): void {
  const els = root.querySelectorAll<HTMLElement>('.nx-alive-wash');
  for (const el of els) {
    el.classList.remove('nx-alive-wash', 'nx-alive-wash-ready');
    el.style.removeProperty('--nx-alive-wash-delay');
  }
}

function replayClass(el: HTMLElement, cls: string, ms: number): void {
  if (hasApprovalGuard(el)) return;
  el.classList.remove(cls);
  // Trigger reflow so the browser restarts the keyframe cleanly.
  void el.offsetWidth;
  el.classList.add(cls);
  window.setTimeout(() => el.classList.remove(cls), ms + 40);
}

export function NextAlive() {
  const lights = useTaskLights();
  const reduced = usePrefersReducedMotion();
  const prevStates = useRef<Map<string, 'working' | 'needs' | 'ready'> | null>(null);
  const washes = useRef<Map<string, ActiveWash>>(new Map());
  const timers = useRef<Map<string, number>>(new Map());
  const washEpoch = useRef(0);

  // 1. Track real task state transitions into `needs` / `ready` and paint washes.
  useEffect(() => {
    const now = performance.now();
    const { states, washes: nextWashes } = diffTaskWashes(
      prevStates.current,
      lights.tasks,
      lights.known,
      now,
      reduced,
      washes.current,
    );
    prevStates.current = lights.known ? states : prevStates.current;
    washes.current = nextWashes;

    if (reduced || isDiaryHash(window.location.hash)) {
      clearWashClasses();
      return;
    }

    const applyWashes = () => {
      const t = performance.now();
      if (isDiaryHash(window.location.hash)) {
        clearWashClasses();
        return;
      }
      clearWashClasses();
      for (const [id, w] of washes.current) {
        const delay = washDelayMs(w, t);
        if (delay === null) {
          washes.current.delete(id);
          continue;
        }
        const targets: HTMLElement[] = [];
        const rows = document.querySelectorAll<HTMLElement>(`[data-task="${typeof CSS !== 'undefined' ? CSS.escape(id) : id}"]`);
        for (const row of rows) targets.push(row);
        // Active task question card inside that task.
        const openTask = document.querySelector<HTMLElement>('[data-next-task="here"]');
        const hashId = decodeURIComponent((window.location.hash.split(/[?#]/, 1)[0] ?? '').split('/')[3] ?? '');
        if (openTask && hashId === id) {
          const askCard = openTask.querySelector<HTMLElement>('[data-task-question]');
          if (askCard) targets.push(askCard);
        }
        // Active message box showing this task's question (never on Allow cards).
        const chatAsk = document.querySelector<HTMLElement>(`[data-next-ask="${typeof CSS !== 'undefined' ? CSS.escape(id) : id}"]`);
        const box = chatAsk?.closest<HTMLElement>('.nx-box-asks');
        if (box) targets.push(box);

        for (const el of targets) {
          if (hasApprovalGuard(el)) continue;
          el.classList.add('nx-alive-wash');
          if (w.state === 'ready') el.classList.add('nx-alive-wash-ready');
          el.style.setProperty('--nx-alive-wash-delay', `${delay}ms`);
        }
      }
    };

    const epoch = ++washEpoch.current;
    applyWashes();
    for (const [, tid] of timers.current) window.clearTimeout(tid);
    timers.current.clear();
    for (const [id, w] of washes.current) {
      const left = Math.max(0, w.at + ALIVE.poolMs - performance.now());
      const tid = window.setTimeout(() => {
        if (washEpoch.current !== epoch) return;
        washes.current.delete(id);
        applyWashes();
      }, left + 30);
      timers.current.set(id, tid);
    }
  }, [lights, reduced]);

  // 2–5. DOM observers for Tasks glide, newly appended chat messages, status line, and sub-view changes.
  useEffect(() => {
    if (reduced) {
      clearWashClasses();
      return undefined;
    }

    let lastTaskSnap = new Map<string, RectBox>();
    let lastSearchSnap = new Map<string, RectBox>();
    let pendingMorph: PendingMorph | null = null;
    let lastHash = window.location.hash;
    let lastStatusText = '';
    let chatMounted = false;
    let chatInitTimer = 0;
    const seenMsgs = new WeakSet<Element>();
    let glideRaf = 0;
    let searchRaf = 0;

    const markExistingMessages = () => {
      for (const el of document.querySelectorAll('.nt-col > .nt-msg, .nt-col > .nxc-waiting li')) {
        seenMsgs.add(el);
      }
    };
    markExistingMessages();
    chatInitTimer = window.setTimeout(() => {
      markExistingMessages();
      chatMounted = true;
    }, 350);

    const scheduleGlide = () => {
      if (glideRaf) return;
      glideRaf = requestAnimationFrame(() => {
        glideRaf = 0;
        const ws = document.querySelector('.nxt-ws');
        if (!ws || hasApprovalGuard(ws)) { lastTaskSnap = new Map(); return; } // older places would be wrong ones later
        if (pendingMorph?.kind === 'task') {
          const openId = taskIdFromHash(window.location.hash);
          const target = openId === pendingMorph.id
            ? ws.querySelector<HTMLElement>('.nxt-name')
            : ws.querySelector<HTMLElement>(`[data-task="${typeof CSS !== 'undefined' ? CSS.escape(pendingMorph.id) : pendingMorph.id}"] .nxt-row-b`);
          if (target && applyMorph(target, pendingMorph, performance.now(), false)) {
            pendingMorph = null;
          }
        }
        if (lastTaskSnap.size > 0) {
          glideTo(ws, lastTaskSnap, false, false);
        }
        lastTaskSnap = snapshotBoxes(ws);
      });
    };

    const scheduleSearchGlide = () => {
      if (searchRaf) return;
      searchRaf = requestAnimationFrame(() => {
        searchRaf = 0;
        const box = document.querySelector('#next-search-results');
        if (!box || hasApprovalGuard(box)) {
          lastSearchSnap = new Map();
          return;
        }
        if (lastSearchSnap.size > 0) {
          glideTo(box, lastSearchSnap, false, false);
        }
        lastSearchSnap = snapshotBoxes(box);
      });
    };

    const onClickCapture = (e: Event) => {
      const target = e.target instanceof Element ? e.target : null;
      if (!target || hasApprovalGuard(target)) return;
      // Task row -> open title FLIP morph (340 ms spring).
      const row = target.closest<HTMLElement>('[data-task]');
      if (row) {
        const id = row.getAttribute('data-task');
        if (id) pendingMorph = captureMorph(id, row.querySelector('.nxt-row-b') ?? row, 'task', performance.now());
        return;
      }
      // Open task "All tasks" -> return row title FLIP morph (340 ms spring).
      if (target.closest('[data-next-all]')) {
        const openId = taskIdFromHash(window.location.hash);
        const heading = document.querySelector<HTMLElement>('.nxt-name');
        if (openId && heading) pendingMorph = captureMorph(openId, heading, 'task', performance.now());
        return;
      }
      // Made tile -> open preview card FLIP morph (420 ms spring).
      const tile = target.closest<HTMLElement>('.nxm-tile');
      if (tile) {
        pendingMorph = captureMorph('made', tile, 'shot', performance.now());
      }
    };

    const onHash = () => {
      const nextHash = window.location.hash;
      const prevHash = lastHash;
      lastHash = nextHash;

      if (isDiaryHash(nextHash)) {
        clearWashClasses();
        pendingMorph = null;
      }

      // Re-seed chat seen set when switching routes so historic messages never animate in.
      chatMounted = false;
      window.clearTimeout(chatInitTimer);
      markExistingMessages();
      chatInitTimer = window.setTimeout(() => {
        markExistingMessages();
        chatMounted = true;
      }, 350);

      // Sub-view transition inside Tasks (list <-> task detail) or Diary (today <-> cal <-> files).
      const inTasks = (h: string) => h.startsWith('#/agents/our-tasks');
      const inDiary = isDiaryHash;
      if (inTasks(prevHash) && inTasks(nextHash) && prevHash !== nextHash) {
        requestAnimationFrame(() => {
          const ws = document.querySelector('.nxt-ws');
          if (ws && !hasApprovalGuard(ws)) {
            if (pendingMorph?.kind === 'task') {
              const openId = taskIdFromHash(nextHash);
              const morphTarget = openId === pendingMorph.id
                ? ws.querySelector<HTMLElement>('.nxt-name')
                : ws.querySelector<HTMLElement>(`[data-task="${typeof CSS !== 'undefined' ? CSS.escape(pendingMorph.id) : pendingMorph.id}"] .nxt-row-b`);
              if (morphTarget && applyMorph(morphTarget, pendingMorph, performance.now(), false)) {
                pendingMorph = null;
              }
            }
          }
          const target = document.querySelector<HTMLElement>('.nxt-tv, .nxt-board-page');
          if (target && !hasApprovalGuard(target)) {
            replayClass(target, 'nx-alive-page-in', ALIVE.arriveMs);
          }
        });
      } else if (inDiary(prevHash) && inDiary(nextHash) && prevHash !== nextHash) {
        requestAnimationFrame(() => {
          const target = document.querySelector<HTMLElement>('[data-diary-talk] .thread');
          if (target && !hasApprovalGuard(target)) {
            replayClass(target, 'nx-alive-page-in', ALIVE.arriveMs);
          }
        });
      } else if (nextHash.startsWith('#/settings') && prevHash.startsWith('#/settings') && prevHash !== nextHash) {
        requestAnimationFrame(() => {
          const target = document.querySelector<HTMLElement>('[data-settings-page] .sbody > [data-settings-section]');
          if (target && !hasApprovalGuard(target)) {
            replayClass(target, 'nx-alive-page-in', ALIVE.arriveMs);
          }
        });
      }
      lastTaskSnap = new Map();
      lastSearchSnap = new Map();
    };

    const observer = new MutationObserver((mutations) => {
      let sawTaskChange = false;
      let sawSearchChange = false;
      for (const m of mutations) {
        if (m.type === 'childList') {
          const target = m.target instanceof Element ? m.target : null;
          if (target?.closest('.nxt-ws, .nxt-cols, .nxt-group')) {
            sawTaskChange = true;
          }
          if (target?.closest('#next-search-results')) {
            sawSearchChange = true;
          }
          // Made tile preview modal opened: FLIP-morph from the clicked tile (420 ms spring).
          if (pendingMorph?.kind === 'shot') {
            for (const node of m.addedNodes) {
              if (!(node instanceof HTMLElement)) continue;
              const openEl = node.matches('[data-novie-made-open]') ? node : node.querySelector<HTMLElement>('[data-novie-made-open]');
              if (openEl && applyMorph(openEl, pendingMorph, performance.now(), false)) {
                pendingMorph = null;
                break;
              }
            }
          }
          if (chatMounted && target?.closest('.nt-col')) {
            for (const node of m.addedNodes) {
              if (!(node instanceof HTMLElement)) continue;
              if (seenMsgs.has(node)) continue;
              if (hasApprovalGuard(node)) continue;
              if (node.matches('.nt-msg') && !node.nextElementSibling) {
                seenMsgs.add(node);
                replayClass(node, 'nx-alive-msg-in', ALIVE.arriveMs);
              } else if (node.matches('.nxc-waiting li')) {
                seenMsgs.add(node);
                replayClass(node, 'nx-alive-msg-in', ALIVE.arriveMs);
              } else if (node.matches('.nt-msg')) {
                seenMsgs.add(node);
              }
            }
          }
        }
        // Status line change under her name.
        if (m.type === 'characterData' || m.type === 'childList') {
          const statusEl = (m.target instanceof Element ? m.target : m.target.parentElement)?.closest<HTMLElement>('[data-next-her]');
          if (statusEl && !hasApprovalGuard(statusEl)) {
            const text = (statusEl.textContent ?? '').trim();
            if (text && lastStatusText && text !== lastStatusText) {
              replayClass(statusEl, 'nx-alive-status-in', ALIVE.statusMs);
            }
            if (text) lastStatusText = text;
          }
        }
      }
      if (sawTaskChange) scheduleGlide();
      if (sawSearchChange) scheduleSearchGlide();
    });

    const initialWs = document.querySelector('.nxt-ws');
    if (initialWs) lastTaskSnap = snapshotBoxes(initialWs);
    const initialSearch = document.querySelector('#next-search-results');
    if (initialSearch) lastSearchSnap = snapshotBoxes(initialSearch);
    const initialStatus = document.querySelector<HTMLElement>('[data-next-her]');
    if (initialStatus) lastStatusText = (initialStatus.textContent ?? '').trim();

    observer.observe(document.body, {
      subtree: true,
      childList: true,
      characterData: true,
    });
    document.addEventListener('click', onClickCapture, true);
    window.addEventListener('hashchange', onHash);

    return () => {
      observer.disconnect();
      document.removeEventListener('click', onClickCapture, true);
      window.removeEventListener('hashchange', onHash);
      window.clearTimeout(chatInitTimer);
      if (glideRaf) cancelAnimationFrame(glideRaf);
      if (searchRaf) cancelAnimationFrame(searchRaf);
      for (const [, tid] of timers.current) window.clearTimeout(tid);
      timers.current.clear();
    };
  }, [reduced]);

  return null;
}
