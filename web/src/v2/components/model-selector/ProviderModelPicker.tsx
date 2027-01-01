/*
 * Adapted from T3 Code (MIT License), apps/web/src/components/chat/
 * ProviderModelPicker.tsx and ModelPickerContent.tsx at
 * 181a5999a1081daaa1872202a851c4c058c5b257.
 * Native popover and radio controls replace the composer and store bindings.
 * This notice also covers the adaptations in TraitsPicker.tsx.
 *
 * MIT License
 *
 * Copyright (c) 2026 T3 Tools Inc.
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */
import { useId } from 'react';
import type { PickerModel } from './adapters';
import { EffortGlyph, ModelBadges, TraitsPicker } from './TraitsPicker';

export interface ProviderModelPickerProps {
  models: readonly PickerModel[];
  allowAuto: boolean;
  selectedModelId: string | null;
  onSelect: (modelId: string | null) => void;
  settingLabel?: string;
  effortLabel?: string;
  disabled?: boolean;
  effort?: string | null;
  onEffortChange?: (effort: string) => void;
}

function displayName(model: PickerModel) {
  const provider = model.source === 'diary-local' ? undefined : model.providerLabel;
  const label = provider ? `${provider} · ${model.label}` : model.label;
  return model.available ? label : `${label} (Unavailable)`;
}

export function ProviderModelPicker(props: ProviderModelPickerProps) {
  const popupId = useId();
  const { models, selectedModelId, allowAuto, settingLabel = 'Model', disabled } = props;
  const selectedModel = models.find(model => model.id === selectedModelId);
  const automatic = allowAuto && selectedModelId === null;
  const chosenLabel = selectedModel ? displayName(selectedModel)
    : automatic ? 'Auto' : selectedModelId === null ? 'Choose model' : 'Model unavailable';
  const choices = selectedModel?.efforts ?? [];
  const effort = choices.find(option => option.id === props.effort);
  const docked = !!props.onEffortChange;
  const home = models.filter(model => model.providerKind === 'home');
  const cloud = models.filter(model => model.providerKind === 'cloud');

  function row(model: PickerModel | null) {
    const id = model?.id ?? null;
    const checked = id === selectedModelId;
    return (
      <button type="button" key={id} aria-pressed={checked}
        disabled={disabled || (model !== null && !model.available)}
        popoverTarget={docked ? undefined : popupId} popoverTargetAction="hide"
        style={{ display: 'block' }} onClick={() => props.onSelect(id)}>
        {checked && <span aria-hidden="true">✓ </span>}
        {model ? displayName(model) : 'Auto'}
        {model && <ModelBadges model={model} />}
      </button>
    );
  }

  return (
    <>
      <button type="button" data-chat-provider-model-picker="true" popoverTarget={popupId}
        aria-label={[`${settingLabel}: ${chosenLabel}`, effort?.label].filter(Boolean).join(', ')}
        disabled={disabled || (!allowAuto && !models.length)}>
        <span>{chosenLabel}</span>
        {effort && <span> <EffortGlyph choices={choices} value={effort.id} /> {effort.label}</span>}
      </button>
      <div id={popupId} popover="auto" role="group" aria-label={settingLabel}>
        <div data-model-picker-content="">
          {home.length > 0 && <div role="group" aria-label="Home">{cloud.length > 0 && <strong>Home</strong>}{home.map(row)}</div>}
          {allowAuto && row(null)}
          {cloud.length > 0 && <div role="group" aria-label="Cloud"><strong>Cloud</strong>{cloud.map(row)}</div>}
        </div>
        {selectedModel && props.onEffortChange && (
          <TraitsPicker model={selectedModel} effort={effort?.id ?? null}
            disabled={disabled} effortLabel={props.effortLabel} onEffortChange={props.onEffortChange} />
        )}
      </div>
    </>
  );
}
