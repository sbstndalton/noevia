import { useEffect, useRef, useState } from 'react';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { Input } from '../components/ui/input';
import { cn } from '../lib/utils';
import { plainError } from '../lib/errors';
import { downloadBody, parseModelPaste, preferredChoice, type PasteResult, type RepoChoice } from '../data/hf-paste';
import { GetModelError, fetchFreeSpace, fetchRepoPreview, startDownload, type RepoPreview } from '../data/engine-api';
import { useT, type V2Key } from '../i18n';
import { formatSizeGB } from '../i18n/format';

/** Sizes in decimal GB, one decimal, the same way the model list prints a model's size. */
const formatSize = (bytes: number) => formatSizeGB(bytes / 1e9);
import '../i18n/engine';
import '../i18n/common';

// "Get a model": paste a Hugging Face link or id, see exactly what would be downloaded (file, quant, size, whether it fits), then start
// it. Uses the model service's own repository listing and download queue (data/engine-api.ts). Administrators only (the page decides).
// Nothing is downloaded before the person presses the Download button.

type Look =
  | { state: 'idle' }
  | { state: 'loading'; repo: string }
  | { state: 'ready'; preview: RepoPreview; want: { file: string | null; quant: string | null } }
  | { state: 'url'; url: string; filename: string; host: string }
  | { state: 'failed'; text: string };

const PASTE_ERROR: Record<Extract<PasteResult, { kind: 'error' }>['reason'], V2Key> = {
  empty: 'engine.get.errEmpty', notModel: 'engine.get.errNotModel', badRepo: 'engine.get.errBadRepo', notGguf: 'engine.get.errNotGguf', insecure: 'engine.get.errInsecure',
  credentials: 'engine.get.errCredentials', badFile: 'engine.get.errBadFile',
};
const baseName = (p: string) => (p.split('/').pop() ?? p).toLowerCase();
/** Whether a choice is the file or quant that was pasted. */
const isWanted = (c: RepoChoice, want: { file: string | null; quant: string | null }) => (want.file
  ? c.path.toLowerCase() === want.file.toLowerCase() || baseName(c.path) === baseName(want.file)
  : !!want.quant && ((c.quant ?? '').toLowerCase() === want.quant.toLowerCase() || c.path.toLowerCase().includes(want.quant.toLowerCase())));
const FIT: Record<string, { key: V2Key; variant: 'success' | 'warning' | 'destructive' }> = {
  fits: { key: 'engine.get.fits', variant: 'success' }, tight: { key: 'engine.get.tight', variant: 'warning' },
  oom: { key: 'engine.get.oom', variant: 'destructive' }, impossible: { key: 'engine.get.impossible', variant: 'destructive' },
};

export function GetModel({ onQueued }: { onQueued?: () => void }) {
  const t = useT();
  const [text, setText] = useState('');
  const [look, setLook] = useState<Look>({ state: 'idle' });
  const [picked, setPicked] = useState<string | null>(null);
  const [free, setFree] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState('');
  const [startError, setStartError] = useState('');
  const asked = useRef(0);
  useEffect(() => { let on = true; void fetchFreeSpace().then((v) => { if (on) setFree(v); }); return () => { on = false; }; }, []);

  const check = async (raw: string) => {
    const mine = ++asked.current;
    setDone(''); setStartError('');
    const r = parseModelPaste(raw);
    if (r.kind === 'error') { setLook({ state: 'failed', text: t(PASTE_ERROR[r.reason]) }); return; }
    if (r.kind === 'url') { setLook({ state: 'url', url: r.url, filename: r.filename, host: r.host }); return; }
    setLook({ state: 'loading', repo: r.repo });
    try {
      const preview = await fetchRepoPreview(r.repo);
      if (mine !== asked.current) return;
      const want = { file: r.file, quant: r.quant };
      setPicked(preferredChoice(preview.choices, want)?.key ?? null);
      setLook({ state: 'ready', preview, want });
    } catch (e) {
      if (mine !== asked.current) return;
      const err = e as GetModelError;
      // Only the newest lookup answers (the `mine` check above); which refusal it was decides the sentence.
      setLook({ state: 'failed', text: err.code === 'rateLimited' ? t('engine.get.errRateLimited')
        : err.code === 'hubUnreachable' ? t('engine.get.errHubDown')
        : err.code === 'repoUnavailable' || err.status === 404 ? t('engine.get.errNoRepo', { repo: r.repo })
        : err.status === 401 || err.status === 403 ? t('engine.api.adminOnly') : plainError(e, t('engine.get.errLookup')) });
    }
  };

  const choice: RepoChoice | null = look.state === 'ready' ? look.preview.choices.find((c) => c.key === picked) ?? null : null;
  const start = async () => {
    if (busy) return;
    const body = look.state === 'url' ? { url: look.url, filename: look.filename } : look.state === 'ready' && choice ? downloadBody(look.preview.repo, choice) : null;
    if (!body) return;
    const label = look.state === 'url' ? look.filename : choice!.path.split('/').pop() ?? choice!.path;
    // A lookup started while this download was being queued is the person's next step: the answer must not wipe it.
    const lookup = asked.current;
    setBusy(true); setStartError('');
    try {
      const queued = await startDownload(body);
      setDone(queued.length > 1 ? t('engine.get.queuedWith', { file: label, n: String(queued.length - 1) }) : t('engine.get.queued', { file: label }));
      if (lookup === asked.current) { setLook({ state: 'idle' }); setText(''); }
      onQueued?.();
    } catch (e) {
      const err = e as GetModelError;
      if (lookup !== asked.current) return;
      setStartError(err.status === 409 ? t('engine.get.errBusy') : err.status === 401 || err.status === 403 ? t('engine.api.adminOnly') : plainError(e, t('engine.get.errStart')));
    } finally { setBusy(false); }
  };

  const tooBig = !!choice && free !== null && choice.bytes > free;
  return (
    <section aria-labelledby="v2-get-title" className="flex flex-col gap-3">
      <div>
        <h2 id="v2-get-title" className="text-sm font-medium text-fg">{t('engine.get.title')}</h2>
        <p className="text-xs text-fg-subtle">{t('engine.get.hint')}</p>
      </div>
      <form className="flex flex-col gap-2 sm:flex-row" onSubmit={(e) => { e.preventDefault(); void check(text); }}>
        <Input
          aria-label={t('engine.get.fieldLabel')}
          placeholder={t('engine.get.placeholder')}
          value={text}
          autoCapitalize="none" autoCorrect="off" spellCheck={false}
          aria-invalid={look.state === 'failed' ? true : undefined}
          aria-describedby="v2-get-result"
          onChange={(e) => { setText(e.target.value); if (look.state === 'failed') setLook({ state: 'idle' }); }}
          onPaste={(e) => { const v = e.clipboardData?.getData('text'); if (v) { e.preventDefault(); setText(v.trim()); void check(v); } }}
          className="w-full min-w-0 font-mono text-sm sm:flex-1"
        />
        <Button type="submit" variant="secondary" disabled={!text.trim() || look.state === 'loading'}>{look.state === 'loading' ? t('engine.get.checking') : t('engine.get.check')}</Button>
      </form>
      <div id="v2-get-result" aria-live="polite" className="flex flex-col gap-3">
        {look.state === 'failed' && <p role="alert" className="text-sm text-danger">{look.text}</p>}
        {look.state === 'loading' && <p role="status" className="text-sm text-fg-subtle">{t('engine.get.lookingUp', { repo: look.repo })}</p>}
        {look.state === 'url' && (
          <div className="flex flex-col gap-2 rounded-lg bg-field p-3">
            <p className="break-all text-sm text-fg">{t('engine.get.directFile', { file: look.filename })}</p>
            <p className="break-all text-sm text-fg-muted">{t('engine.get.directFrom', { host: look.host })}</p>
            <p className="text-xs text-fg-subtle">{t('engine.get.directNote')}</p>
          </div>
        )}
        {look.state === 'ready' && look.preview.choices.length === 0 && <p role="alert" className="text-sm text-fg-muted">{t('engine.get.noFiles', { repo: look.preview.repo })}</p>}
        {look.state === 'ready' && look.preview.choices.length > 0 && (
          <div className="flex flex-col gap-2 rounded-lg bg-field p-3">
            <p className="break-all text-sm font-medium text-fg">{look.preview.repo}</p>
            {look.preview.gated && <p className="text-xs text-warning">{t('engine.get.gated')}</p>}
            {/* Follows what was pasted, not the file picked below: choosing another file does not make the pasted one appear or vanish. */}
            {(look.want.file || look.want.quant) && !look.preview.choices.some((c) => isWanted(c, look.want)) && (
              <p className="text-xs text-warning">{t('engine.get.wantMissing', { want: look.want.file ?? look.want.quant ?? '' })}</p>
            )}
            <fieldset className="flex min-w-0 flex-col gap-1">
              <legend className="mb-1 text-xs text-fg-muted">{t('engine.get.chooseFile')}</legend>
              {look.preview.choices.map((c) => {
                const fit = c.fit ? FIT[c.fit] : null;
                return (
                  <label key={c.key} className={cn('flex min-h-touch cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 hover:bg-hover', picked === c.key && 'bg-selected')}>
                    <input type="radio" name="v2-get-choice" className="shrink-0" checked={picked === c.key} onChange={() => setPicked(c.key)} />
                    <span className="flex min-w-0 flex-1 flex-col">
                      <span className="text-sm font-medium text-fg">{c.quant ?? t('engine.get.noQuant')}</span>
                      <span className="truncate font-mono text-xs text-fg-subtle" title={c.path}>{c.path}{c.shards ? ` · ${t('engine.get.parts', { n: String(c.shards) })}` : ''}</span>
                    </span>
                    {/* Size and fit stay together on the right; on a phone the badge sits under the size instead of being hidden. */}
                    <span className="flex shrink-0 flex-col items-end gap-1 sm:flex-row sm:items-center sm:gap-3">
                      <span className="text-xs tabular-nums text-fg-muted">{formatSize(c.bytes)}</span>
                      {fit && <Badge variant={fit.variant}>{t(fit.key)}</Badge>}
                    </span>
                  </label>
                );
              })}
            </fieldset>
          </div>
        )}
        {(look.state === 'url' || choice) && (
          <div className="flex flex-col gap-2">
            {choice && <p className="text-sm text-fg">{t('engine.get.summary', { file: choice.path.split('/').pop() ?? choice.path, size: formatSize(choice.bytes), quant: choice.quant ?? t('engine.get.noQuant') })}</p>}
            {free !== null && <p className={cn('text-xs', tooBig ? 'text-danger' : 'text-fg-subtle')}>{tooBig ? t('engine.get.noRoom', { free: formatSize(free) }) : t('engine.get.free', { free: formatSize(free) })}</p>}
            {choice?.fit && FIT[choice.fit]?.variant === 'destructive' && <p className="text-xs text-warning">{t('engine.get.fitWarn')}</p>}
            <Button variant="brand" className="self-start" disabled={busy || tooBig} onClick={() => void start()}>
              {busy ? t('engine.get.starting') : choice ? t('engine.get.download', { size: formatSize(choice.bytes) }) : t('engine.get.downloadFile')}
            </Button>
            {startError && <p role="alert" className="text-sm text-danger">{startError}</p>}
          </div>
        )}
        {done && <p role="status" className="text-sm text-fg-muted">{done}</p>}
      </div>
    </section>
  );
}
