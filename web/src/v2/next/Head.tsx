// The next front end's header for the two pages of hers that aren't drawn in a SurfaceLayout: her screen, which takes the whole window when he wants it, and her place, a page of her own in a frame.
import { MenuButton } from '../shell/MenuButton';
import { useShell } from '../shell/shell-context';
import { NextName } from './Frame';
import { WaitingChip } from './WaitingChip';

export function NextHead({ title, heading = true }: { title: string; heading?: boolean }) {
  const phone = useShell().isMobile ? '' : undefined;
  return <header className="top print:hidden" data-mobile={phone} data-title-shown={phone} data-next-head=""><MenuButton /><NextName title={title} heading={heading} /><span className="sp" /><WaitingChip /></header>;
}
