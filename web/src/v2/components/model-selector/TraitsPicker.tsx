/*
 * Adapted from T3 Code (MIT License), T3 Tools Inc., revision
 * 181a5999a1081daaa1872202a851c4c058c5b257, apps/web/src/components/chat/
 * TraitsPicker.tsx, ComposerModelEffort.tsx and EffortGlyph.tsx.
 * Full MIT notice in ProviderModelPicker.tsx.
 */
import { useId } from 'react';
import type { EffortChoice, PickerModel } from './adapters';

const NAMED_LEVELS = new Set(['ultracode', 'max', 'default', 'auto', 'ultra', 'persistent']);
const OFF_LEVELS = new Set(['off', 'none']);

export function EffortGlyph({ choices, value }: {
  choices: readonly EffortChoice[];
  value: string;
}) {
  const levels = choices.filter(option => !NAMED_LEVELS.has(option.id));
  if (levels.length < 2 || levels.length > 7) return null;
  if (OFF_LEVELS.has(levels[levels.length - 1].id)) levels.reverse();
  const index = levels.findIndex(option => option.id === value);
  if (index < 0) return null;
  const startsAtOff = OFF_LEVELS.has(levels[0].id);
  const count = startsAtOff ? levels.length - 1 : levels.length;
  const filled = startsAtOff ? index : index + 1;
  const maxBar = 12;
  const step = Math.max(1, Math.round(maxBar / 2 / Math.max(count - 1, 1)));
  const width = 4 * count - 2;
  return (
    <svg aria-hidden="true" width={width} height={14} viewBox={`0 0 ${width} 14`}
      data-composer-effort-glyph data-composer-control-icon>
      {Array.from({ length: count }, (_, i) => {
        const barHeight = maxBar - (count - 1 - i) * step;
        return (
          <rect key={i} x={i * 4} y={maxBar - barHeight} width={2} height={barHeight}
            fill="currentColor" opacity={i < filled ? 1 : 0.4} />
        );
      })}
    </svg>
  );
}

export function ModelBadges({ model }: { model: PickerModel }) {
  const resident = model.available === true && model.status === 'ready' && model.isResident === true;
  return (
    <>
      {model.vision && <span data-trait="vision"> Vision</span>}
      {model.reasoning && <span data-trait="reasoning"> Reasoning</span>}
      {model.providerKind === 'home' && (
        <span data-resident={resident}>
          {resident ? ' In memory' : model.status === 'sleeping' ? ' Sleeping'
            : model.status === 'loading' ? ' Loading'
            : model.isResident === false ? ' Not in memory' : ' Residency unknown'}
        </span>
      )}
    </>
  );
}

export interface TraitsPickerProps {
  model: PickerModel;
  effort: string | null;
  onEffortChange: (effort: string) => void;
  disabled?: boolean;
  effortLabel?: string;
}

export function TraitsPicker({ model, effort, onEffortChange, disabled, effortLabel = 'Thinking effort' }: TraitsPickerProps) {
  const name = useId();
  const choices = model.efforts ?? [];
  return (
    <section data-model-picker-effort="" aria-label={model.label}>
      <strong>{model.label}</strong>
      <ModelBadges model={model} />
      {choices.length > 0 && (
        <fieldset disabled={disabled || !model.available}>
          <legend>{effortLabel}</legend>
          {choices.map(option => (
            <label key={option.id} style={{ display: 'block' }}>
              <input type="radio" name={name} data-effort-level="" value={option.id}
                checked={option.id === effort} onChange={() => onEffortChange(option.id)} />
              <EffortGlyph choices={choices} value={option.id} /> {option.label}
              {option.isDefault && <small> (Default)</small>}
              {option.description && <small> {option.description}</small>}
            </label>
          ))}
        </fieldset>
      )}
    </section>
  );
}
