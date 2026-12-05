import { Component, type ErrorInfo, type ReactNode } from 'react';
import '../i18n/common';
import { useT } from '../i18n';
import { NoeviaMark } from '../components/NoeviaMark';
import { Button } from '../components/ui/button';

function Failed() {
  const t = useT(); // follows the language as its words arrive, so the page is not stuck in English
  return (
    <div role="alert" className="flex h-dvh-shell flex-col items-center justify-center gap-3 bg-bg px-6 text-center text-fg">
      <NoeviaMark className="size-9" />
      <h1 className="font-display text-xl">{t('common.boundary.title')}</h1>
      <p className="max-w-sm text-sm text-fg-muted">{t('common.boundary.body')}</p>
      <Button variant="brand" onClick={() => window.location.reload()}>{t('common.boundary.reload')}</Button>
    </div>
  );
}

/** Review B6: the one catch around the whole page. A screen that throws while rendering would otherwise leave a blank page; this says so in the
 *  person's language and offers a reload. It shows no error text (a stack is not for a person), and only logs it to the console. */
export class ErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  componentDidCatch(error: unknown, info: ErrorInfo) { console.error('noevia: a screen failed to render', error, info.componentStack); }
  render() { return this.state.failed ? <Failed /> : this.props.children; }
}
