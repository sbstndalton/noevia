// The words of an upload, shared by the chat's attachments and the project's Files card: what each stage says, the line once a file is stored and
// a failed upload in plain words. They live apart from projects-model.ts so the chat (always loaded) does not carry the Projects catalogue.
import type { UploadProgress } from '../../shared/api';
import { storageCodeText, uploadUnreadableReason, uploadWaitingReason } from '../../shared/source-status';
import { uploadLimit } from '../../shared/sources';
import { plainError } from './errors';
import '../i18n/uploads';
import { t } from '../i18n';
import { formatSize } from '../i18n/format';

export const sizeText = (bytes: number): string => formatSize(bytes);

/** Why one chosen file cannot be added, or null when it can. The size limit is classic's (25 MB, PDFs 60 MB). */
export function fileProblem(file: { name: string; size: number }): string | null {
  const limit = uploadLimit(file.name);
  if (file.size > limit) return t('uploads.tooBig', { name: file.name, size: sizeText(file.size), limit: sizeText(limit) });
  return null;
}

/** The plain words for a failed upload: a storage code, else a server sentence written for people, else the fallback. */
export function uploadFailureMessage(err: unknown, fallback = t('uploads.addFailedTry')): string {
  const coded = storageCodeText((err as { code?: unknown } | null)?.code);
  if (coded) return coded;
  return plainError(err, fallback);
}

/** What the progress line says for each stage of an upload. */
export function stageText(value: UploadProgress): string {
  switch (value.stageKey) {
    case 'sending': return t('uploads.sending');
    case 'busy': return t('uploads.busy');
    case 'received': return t('uploads.received');
    case 'queued': return t('uploads.queued');
    case 'saved': return t('uploads.saved');
    default: return value.stage || t('uploads.working');
  }
}

type UploadResult = Parameters<typeof uploadUnreadableReason>[0] & { attachment?: { reduction?: { note: string } } };

/** The line shown once a file is stored: saved, saved under another name, or kept but not readable. */
export function uploadOutcome(result: UploadResult, savedAs: string, original: string): { text: string; failed: boolean } {
  const unreadable = uploadUnreadableReason(result);
  if (unreadable) return { text: unreadable.replace(/^Not readable/, t('uploads.keptUnread')), failed: true };
  const parts = [
    savedAs !== original ? t('uploads.savedAs', { savedAs, original }) : t('uploads.saved'),
    result?.attachment?.reduction?.note,
    uploadWaitingReason(result) && t('uploads.willRead'),
  ].filter(Boolean);
  return { text: parts.join(' · '), failed: false };
}
