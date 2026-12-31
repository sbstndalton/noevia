// Renders Novie's own words with inline `noevia-card` blocks drawn via the existing strict `genui/Renderer.tsx`.
// Never used on his messages, quotes, Diary, or nested code blocks. Never alters `genui/schema.ts` or `genui/Renderer.tsx`.
import { Fragment, useMemo, type ReactNode } from 'react';
import { MarkdownPreview } from '../../shared/markdown-preview';
import { GenUi } from '../genui/Renderer';
import { parseNovieCards, type AllowedCardType } from '../lib/novie-cards';
import { useT } from '../i18n';
import '../i18n/novie';
import './novie-cards.css';

const DRAWING_KEY: Record<AllowedCardType, Parameters<ReturnType<typeof useT>>[0]> = {
  checklist: 'novie.card.drawing.checklist',
  chart: 'novie.card.drawing.chart',
  table: 'novie.card.drawing.table',
  progress: 'novie.card.drawing.progress',
  keyvalue: 'novie.card.drawing.keyvalue',
  diagram: 'novie.card.drawing.diagram',
};

export function NovieRichText({
  text,
  at,
  streaming = false,
  cut = false,
  codeTools,
}: {
  text: string;
  at?: string;
  streaming?: boolean;
  cut?: boolean;
  codeTools?: (lang: string, code: string) => ReactNode;
}) {
  const t = useT();
  const parts = useMemo(() => parseNovieCards(text, { streaming, cut, at }), [text, streaming, cut, at]);

  return (
    <>
      {parts.map((part, i) => {
        if (part.kind === 'md') {
          return <MarkdownPreview key={i} text={part.text} autolink codeTools={codeTools} />;
        }
        if (part.kind === 'drawing') {
          return (
            <p key={i} className="nt-card-drawing" role="status" data-novie-card="drawing" data-card-hint={part.hint ?? 'card'}>
              {t(part.hint ? DRAWING_KEY[part.hint] : 'novie.card.drawing')}
            </p>
          );
        }
        if (part.kind === 'plain') {
          const words = !part.text ? t('novie.card.bad') : part.partial && !cut ? `${part.text}\n${t('novie.card.bad')}` : part.text;
          return (
            <div key={i} className="nt-card-plain" dir="auto" data-novie-card="plain">
              {words}
            </div>
          );
        }
        const types = [...new Set(part.spec.nodes.map((n) => n.type))].join(' ');
        return (
          <Fragment key={`${i} ${part.hash}`}>
            <div className="nt-card" data-novie-card={types}>
              <GenUi uiId={part.hash} spec={part.spec} fallback={part.spec.fallback} />
              {part.hasChecklist && (
                <p className="nt-card-local" data-novie-card-local="">
                  {t('novie.card.localOnly')}
                </p>
              )}
            </div>
          </Fragment>
        );
      })}
    </>
  );
}
