import { useEffect, useState } from 'react';

// On mobile the tab bar hides while the on-screen keyboard is open, so only one fixed bottom
// element is visible at a time (spec §3.3).
export function useKeyboardOpen(): boolean {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    const onResize = () => setOpen(vv.height < window.innerHeight * 0.75);
    vv.addEventListener('resize', onResize);
    return () => vv.removeEventListener('resize', onResize);
  }, []);
  return open;
}
