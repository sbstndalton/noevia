// Her view-only screen card in the talk and inside a task (contract: hub/lanes/novie/SCREEN-CARD.md).
// Shown only while the door says {"shown":true}; no Take Over, no input, no still, no reason, no "paused".
// When it goes, the canvas is cleared and shrunk to 0x0 and nothing stays in the DOM.
import { useEffect, useRef, useState } from 'react';
import { watchScreenCard, wipeCanvases, type ScreenCardTools } from '../data/novie-screen-card';
import { useT } from '../i18n';
import '../i18n/next';
import '../i18n/novie';
import './novie-screen-card.css';

function hasPicture(el: HTMLElement): boolean {
  const c = el.querySelector('canvas');
  return !!c && c.width > 0 && c.height > 0;
}

export function NovieScreenCard({
  shown,
  task = null,
  openHref,
  tools,
}: {
  shown: boolean;
  task?: string | null;
  openHref?: string;
  tools?: ScreenCardTools;
}) {
  const t = useT();
  const target = useRef<HTMLDivElement>(null);
  const [closedForShow, setClosedForShow] = useState(false);
  const [ready, setReady] = useState(false);

  // Reset only after the door has actually stopped saying shown.
  useEffect(() => {
    if (!shown) {
      setClosedForShow(false);
      setReady(false);
    }
  }, [shown]);

  const active = shown && !closedForShow && (typeof document === 'undefined' || document.visibilityState !== 'hidden');

  useEffect(() => {
    const el = target.current;
    if (!active || !el) {
      setReady(false);
      return undefined;
    }
    const syncReady = () => {
      if (hasPicture(el)) setReady(true);
    };
    const obs = typeof MutationObserver === 'function' ? new MutationObserver(syncReady) : null;
    obs?.observe(el, { childList: true, subtree: true, attributes: true, attributeFilter: ['width', 'height'] });
    syncReady();
    const stop = watchScreenCard(el, task, () => {
      setReady(false);
      setClosedForShow(true);
    }, tools);
    return () => {
      obs?.disconnect();
      stop();
      wipeCanvases(el);
      setReady(false);
    };
  }, [active, task, tools]);

  if (!active) return null;
  return (
    <figure
      className={openHref ? 'nsc-card nx-shot' : 'nsc-card'}
      data-novie-screen-card=""
      data-ready={ready ? '' : undefined}
      aria-label={t('novie.screenCard.label')}
    >
      <div ref={target} className="nsc-frame" aria-hidden="true" />
      {openHref && ready && (
        <a className="nx-shot-cap nsc-cap" href={openHref} data-novie-screen-card-open="">
          <strong>{t('next.menu.screen')}</strong>
          <small>{t('next.menu.live')}</small>
          <small>{t('novie.thing.open')}</small>
        </a>
      )}
    </figure>
  );
}
