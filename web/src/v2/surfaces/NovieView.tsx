// The one window for what he opens over Novie's page himself: a large picture, a preview, the list of what opens her. It lies over the whole page on any screen, and a question of hers or
// a new device waits five minutes at most behind it. It is never shut for him: a line at its top says who asks, and one press closes it and leads there.
import { createContext, useContext, useRef, type ComponentProps, type ReactNode } from 'react';
import { ArrowDown } from 'lucide-react';
import { DialogContent, DialogDescription, DialogHeader, DialogTitle } from '../components/ui/dialog';
import '../i18n/novie';
import { useT } from '../i18n';

/** Who asks him something on the page right now. Hers comes first, as on the page. */
export type Behind = 'question' | 'device' | null;
export const BehindContext = createContext<Behind>(null);

/** Where the talk stands when a question is met at its beginning. With the moving background the talk begins higher up (`--dots-above`): the question stands where it does without. */
export const metAtTop = (talk: HTMLElement, ask: HTMLElement): number => ask.offsetTop - 24 - (parseFloat(getComputedStyle(talk).getPropertyValue('--dots-above')) || 0);

/** Where the question or the card stands: in view, and with the focus, for a keyboard and a screen reader. false: it is gone meanwhile. */
function lead(): boolean {
  const el = document.querySelector<HTMLElement>('[data-novie-ask]') ?? document.querySelector<HTMLElement>('[data-novie-new-device], [data-novie-needs="device"]'), talk = el?.closest<HTMLElement>('.nt-scroll');
  if (el && talk) talk.scrollTop = metAtTop(talk, el);
  el?.focus({ preventScroll: true });
  return !!el;
}

export function NovieView({ title, about, close, children, ...rest }: { title: ReactNode; about?: ReactNode; close: () => void; children: ReactNode } & Omit<ComponentProps<typeof DialogContent>, 'title' | 'about' | 'children'>) {
  const t = useT();
  const behind = useContext(BehindContext), goes = useRef(false);
  return (
    <DialogContent {...(about ? {} : { 'aria-describedby': undefined })} {...rest} onCloseAutoFocus={(e) => { if (goes.current) { goes.current = false; if (lead()) e.preventDefault(); } }}>
      {/* In the head, which stays while the rest scrolls. */}
      <DialogHeader>
        <DialogTitle>{title}</DialogTitle>
        {about && <DialogDescription>{about}</DialogDescription>}
        <div role="alert">
          {behind && <button type="button" data-novie-behind={behind} className="nt-behind" onClick={() => { goes.current = true; close(); }}><ArrowDown aria-hidden className="size-4 flex-none" /> {t(behind === 'question' ? 'novie.newQuestion' : 'novie.new.title')}</button>}
        </div>
      </DialogHeader>
      {children}
    </DialogContent>
  );
}
