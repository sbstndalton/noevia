// A6 native-app sign-in approval page: rules and wording, pure. The calls are classic's own components/device/device-api.ts.
import { DeviceApiError } from '../../shared/device-api';
import '../i18n/setup';
import { t } from '../i18n';

export { isDevicePath, codeFromSearch } from './device-route';

/** Why a lookup or an approval did not work, in plain words, from the refusal's status. The server's own text is not shown. */
export function deviceProblem(e: unknown): string {
  const status = e instanceof DeviceApiError ? e.status : 0;
  if (status === 404 || status === 400) return t('setup.device.unknownCode');
  if (status === 429) return t('setup.device.tooMany');
  return t('setup.device.wrong');
}

export const CODE_LETTERS = 8;
/** The code is eight letters, shown as two groups of four. */
export const codeComplete = (code: string) => code.replace('-', '').length === CODE_LETTERS;

export const deviceText = () => ({
  title: t('setup.device.title'),
  intro: t('setup.device.intro'),
  compare: t('setup.device.compare'),
  warning: t('setup.device.warning'),
  notOn: t('setup.device.notOn'),
});
