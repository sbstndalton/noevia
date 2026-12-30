// The box a password or a recovery code is typed into, and the pause her door wants after wrong ones: one for all places (NoviePassword.tsx, FreshPassword.tsx).
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Eye, EyeOff } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import '../i18n/password';
import { useT } from '../i18n';
import './novie-password.css';

const inMinutes = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
/** The seconds her door still wants, rounded up: never less than it said. */
export function useSeconds(ends: number): number {
  const [now, setNow] = useState(() => Date.now()), left = Math.max(0, Math.ceil((ends - now) / 1000));
  useEffect(() => {
    setNow(Date.now());
    if (ends <= Date.now()) return undefined;
    const timer = window.setInterval(() => { setNow(Date.now()); if (ends <= Date.now()) window.clearInterval(timer); }, 250);
    return () => window.clearInterval(timer);
  }, [ends]);
  return left;
}
export function Pause({ ends, left }: { ends: number; left: number }) {
  const t = useT();
  // Said once when it begins and once when it is over, not with every second.
  const said = useMemo(() => t('password.pause', { time: inMinutes(Math.max(0, Math.ceil((ends - Date.now()) / 1000))) }), [ends, t]);
  if (!ends) return null;
  return (
    <>
      <p role="timer" aria-live="off" className="np-pause" data-novie-pause={left}>{left > 0 ? t('password.pause', { time: inMinutes(left) }) : t('password.now')}</p>
      <p role="status" className="sr-only">{left > 0 ? said : t('password.now')}</p>
    </>
  );
}

/** Who has what he types: his password's own object, or the one for a single thing (data/novie-fresh.ts). */
interface Words<B extends string> { typed: (box: B) => string; type: (box: B, word: string) => void }
/** One box for a password. What he types stays out of what is drawn: the box and the talk's own object have it, no attribute of the page. */
export function Word<B extends string>({ words, box, label, fill, describedBy, invalid, focus }: { words: Words<B>; box: B; label: string; fill: 'current-password' | 'new-password' | 'off'; describedBy?: string; invalid?: boolean; focus?: boolean }) {
  const t = useT();
  const id = useId(), field = useRef<HTMLInputElement>(null);
  const [shown, setShown] = useState(false);
  // Also when it was wiped while the box stands there.
  useLayoutEffect(() => { const el = field.current, word = words.typed(box); if (el && el.value !== word) { el.value = word; if (!word) setShown(false); } });
  useEffect(() => { if (focus) field.current?.focus(); }, [focus]);
  return (
    <div className="np-word">
      <label htmlFor={id}>{label}</label>
      <span>
        <Input id={id} ref={field} type={shown ? 'text' : 'password'} name={fill === 'off' ? 'recovery' : fill} autoComplete={fill} autoCapitalize="none" autoCorrect="off" spellCheck={false} className="np-box" data-novie-word={box}
          aria-describedby={describedBy} aria-invalid={invalid || undefined} onChange={(e) => words.type(box, e.target.value)} />
        <Button type="button" variant="ghost" size="icon" className="np-eye" data-novie-word-show={box} aria-label={t(shown ? 'password.hide' : 'password.show')} aria-pressed={shown} onClick={() => setShown((v) => !v)}>{shown ? <EyeOff aria-hidden /> : <Eye aria-hidden />}</Button>
      </span>
    </div>
  );
}
/** For the browser's password manager: an entry of its own, so that it neither takes nor replaces the one for Noevia. */
export const Whose = () => <input type="text" name="username" autoComplete="username" value="Novie" readOnly tabIndex={-1} aria-hidden className="sr-only" />;
