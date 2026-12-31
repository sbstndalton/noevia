import { useId } from 'react';
import { Switch } from '../components/ui/switch';
import { TRYABLE, useTrying, type NewThing } from '../data/try-new';
import { useT, type V2Key } from '../i18n';
import '../i18n/settings';
import { useNovieHome } from './novie-home';
import { isNext } from '../front';

const WORDS: Record<NewThing, V2Key> = { tasks: 'settings.tryNew.tasks', nav: 'settings.tryNew.nav' };

function Row({ thing }: { thing: NewThing }) {
  const t = useT(), id = useId();
  const { on, choose } = useTrying(thing);
  return (
    <label className="ap-line" data-try-new={thing}>
      <span className="min-w-0 flex-1">{t(WORDS[thing])}</span>
      <Switch id={id} aria-label={t(WORDS[thing])} checked={on} onCheckedChange={choose} />
    </label>
  );
}

/** At the end of Settings, Appearance, only for the accounts the server names: a switch for each thing that isn't everybody's yet. Nothing when there is none. `things`: for tests. */
export function TryNew({ things = TRYABLE }: { things?: readonly NewThing[] }) {
  const t = useT();
  const { offered } = useTrying('nav');
  const novie = useNovieHome().on;
  // Her tasks are at her door: without her there is nothing to try.
  const mine = things.filter((x) => x !== 'tasks' || novie);
  if (offered !== true || mine.length === 0 || isNext()) return null;
  return (
    <section aria-label={t('settings.tryNew.title')} data-try-new-list="" className="mt-4 flex flex-col gap-1">
      <h3 className="text-sm font-medium">{t('settings.tryNew.title')}</h3>
      <p className="text-sm text-fg-muted">{t('settings.tryNew.note')}</p>
      {mine.map((x) => <Row key={x} thing={x} />)}
    </section>
  );
}
