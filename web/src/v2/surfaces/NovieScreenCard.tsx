// Her view-only screen card in the talk and inside a task (contract: hub/lanes/novie/SCREEN-CARD.md).
// Shown only while the door says {"shown":true}; no Take Over, no input, no still, no reason, no "paused".
// When it goes, the canvas is cleared and shrunk to 0x0 and nothing stays in the DOM.
import { useEffect, useRef, useState } from 'react';
import { watchScreenCard, wipeCanvases, type ScreenCardTools } from '../data/novie-screen-card';
import { useT } from '../i18n';
import '../i18n/novie';
import './novie-screen-card.css';

export function NovieScreenCard({
  shown,
  task = null,
  tools,
}: {
  shown: boolean;
  task?: string | null;
  tools?: ScreenCardTools;
}) {
  const t = useT();
  const target = useRef<HTMLDivElement>(null);
  const [closedForShow, setClosedForShow] = useState(false);

  // Reset only after the door has actually stopped saying shown.
  useEffect(() => {
    if (!shown) setClosedForShow(false);
  }, [shown]);

  const active = shown && !closedForShow && (typeof document === 'undefined' || document.visibilityState !== 'hidden');

  useEffect(() => {
    const el = target.current;
    if (!active || !el) return undefined;
    const stop = watchScreenCard(el, task, () => {
      setClosedForShow(true);
    }, tools);
    return () => {
      stop();
      wipeCanvases(el);
    };
  }, [active, task, tools]);

  if (!active) return null;
  return (
    <figure className="nsc-card" data-novie-screen-card="" aria-label={t('novie.screenCard.label')}>
      <div ref={target} className="nsc-frame" aria-hidden="true" />
    </figure>
  );
}
