import { useState } from 'react';
import type { FocusEvent, MouseEvent } from 'react';

/** The name button of a Space or coworker card (#2487, #2500). The full name is its title only while the name is cut by the
 *  card (an ellipsis or the two-line clamp): a name that is shown whole has no title, so a screen reader that exposes the title
 *  as a description does not read the name a second time after the button's own label. Measured when the pointer or focus arrives. */
export function CardNameButton({ name, label, onOpen }: { name: string; label: string; onOpen: () => void }) {
  const [cut, setCut] = useState(false);
  const measure = (e: MouseEvent<HTMLButtonElement> | FocusEvent<HTMLButtonElement>) => {
    const el = e.currentTarget;
    setCut(el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1);
  };
  return <button type="button" className="space-card-open" aria-label={label} title={cut ? name : undefined} onMouseEnter={measure} onFocus={measure} onClick={onOpen}>{name}</button>;
}
