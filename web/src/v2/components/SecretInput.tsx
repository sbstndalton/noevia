import { useState, type ComponentProps, type CSSProperties } from 'react';
import { Eye, EyeOff } from 'lucide-react';
import { Input } from './ui/input';
import { useT } from '../i18n';
import '../i18n/account';

// A key for another service. type=password makes iOS Safari offer the site login (it ignores autocomplete=off there),
// so this is a plain text box masked with CSS. The value stays in the caller's state only.
const MASK = { WebkitTextSecurity: 'disc' } as CSSProperties;

// Checked at render, not at load, so the answer is the browser's own. Where the mask is not drawn (older Firefox) the typed key would show in
// clear text, so the box falls back to type=password with autocomplete=new-password: that keeps the key hidden and stops saved logins being offered.
function canMaskWithCss(): boolean {
  try {
    return typeof CSS !== 'undefined' && typeof CSS.supports === 'function' && CSS.supports('-webkit-text-security', 'disc');
  } catch {
    return false;
  }
}

export function SecretInput(props: Omit<ComponentProps<typeof Input>, 'type'>) {
  const t = useT();
  const [shown, setShown] = useState(false);
  const cssMask = canMaskWithCss();
  return (
    <span className="flex items-center gap-1">
      <Input
        {...props}
        type={cssMask || shown ? 'text' : 'password'}
        name="provider-key"
        autoComplete={cssMask ? 'off' : 'new-password'}
        autoCorrect="off"
        autoCapitalize="none"
        spellCheck={false}
        data-1p-ignore=""
        data-lpignore="true"
        data-bwignore=""
        aria-description={t('account.prov.keySecret')}
        data-masked={shown ? 'false' : 'true'}
        data-mask={cssMask ? 'css' : 'password'}
        style={shown || !cssMask ? undefined : MASK}
      />
      <button
        type="button"
        className="inline-flex size-control shrink-0 items-center justify-center rounded-md text-fg-muted hover:text-fg focus-visible:ring-2 focus-visible:ring-ring [&_svg]:size-4"
        aria-label={t(shown ? 'account.prov.keyHide' : 'account.prov.keyShow')}
        onClick={() => setShown((s) => !s)}
      >
        {shown ? <EyeOff aria-hidden /> : <Eye aria-hidden />}
      </button>
    </span>
  );
}
