import { cn } from '../lib/utils';
import { Button } from './ui/button';
import { Progress } from './ui/progress';
import type { UploadRow } from '../data/project-uploads';
import '../i18n/common';
import '../i18n/uploads';
import { useT } from '../i18n';

/** One line per file being added: its name, what is happening, and a bar while it is sent. Shared by the chat's attachments and the project's Files card. */
export function UploadList({ rows, onClear }: { rows: UploadRow[]; onClear?: () => void }) {
  const t = useT();
  if (!rows.length) return null;
  const finished = rows.every((r) => r.done);
  return (
    <div className="flex flex-col gap-1.5" aria-label={t('uploads.adding')} role="group">
      {rows.map((r) => (
        <div key={r.id} className="flex flex-col gap-1 rounded-md border border-border px-3 py-2 text-sm">
          <span className="flex items-center justify-between gap-2"><span className="truncate">{r.name}</span></span>
          <span className={cn('text-xs', r.failed ? 'text-danger' : 'text-fg-subtle')} role={r.failed ? 'alert' : undefined}>{r.stage}</span>
          {!r.done && r.percent !== undefined && <Progress value={r.percent} aria-label={t('uploads.progress', { name: r.name })} />}
        </div>
      ))}
      {finished && onClear && <Button size="sm" variant="ghost" className="self-end" onClick={onClear}>{t('common.dismiss')}</Button>}
    </div>
  );
}
