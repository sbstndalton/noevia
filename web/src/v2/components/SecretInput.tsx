import { useState, type ComponentProps, type CSSProperties } from 'react';
import { Eye, EyeOff } from 'lucide-react';
import { Input } from './ui/input';
import { useT } from '../i18n';
import '../i18n/account';

// A key for another service. type=password makes iOS Safari offer the site login (it ignores autocomplete=off there),
// so this is a plain text box masked with CSS. The value stays in the caller's state only.
const MASK = { WebkitTextSecurity: 'disc' } as CSSProperties;

export function SecretInput(props: Omit<ComponentProps<typeof Input>, 'type'>) {
  const t = useT();
  const [shown, setShown] = useState(false);
  return (
    <span className="flex items-center gap-1">
      <Input
        {...props}
        type="text"
        name="provider-key"
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="none"
        spellCheck={false}
        data-1p-ignore=""
        data-lpignore="true"
        data-bwignore=""
        data-masked={shown ? 'false' : 'true'}
        style={shown ? undefined : MASK}
      />
      <button
        type="button"
        className="inline-flex size-control shrink-0 items-center justify-center rounded-md text-fg-muted hover:text-fg focus-visible:ring-2 focus-visible:ring-ring [&_svg]:size-4"
        aria-label={t(shown ? 'account.prov.keyHide' : 'account.prov.keyShow')}
        aria-pressed={shown}
        onClick={() => setShown((s) => !s)}
      >
        {shown ? <EyeOff aria-hidden /> : <Eye aria-hidden />}
      </button>
    </span>
  );
}
