import { House } from 'lucide-react';
import '../i18n/folders';
import { useT } from '../i18n';
import './choice-sheet.css';
import { useKnownFolders } from '../data/code-import';

/** The small sign that a folder never leaves his machines, wherever it is named. */
export function StaysHome() {
  const t = useT();
  return <span data-home="" title={t('folders.staysHomeSign')} className="stays-home"><House aria-hidden strokeWidth={1.75} /><span className="sr-only"> {t('folders.staysHomeSign')}</span></span>;
}
/** The same for a folder by its id, once the folders are read. */
export function FolderSign({ id }: { id: string | undefined }) {
  const folders = useKnownFolders();
  return id && folders.some((f) => f.id === id && f.staysHome) ? <StaysHome /> : null;
}
