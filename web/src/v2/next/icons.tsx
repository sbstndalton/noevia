// The signs of the next front end, as its concept draws them: 24 by 24, a line of 1.8 with blunt ends.
const PATHS = {
  chat: 'M4 5h16v11H11l-5 4v-4H4z',
  tasks: 'M4 6.500h2M9 6.500h11M4 12h2M9 12h11M4 17.500h2M9 17.500h11',
  diary: 'M12 6C9 4 6 4 3.500 4.800v13.700C6 17.700 9 17.700 12 19.500c3-1.800 6-1.800 8.500-1V4.800C18 4 15 4 12 6zm0 0v13.500',
  code: 'M8.500 6 3 12l5.500 6M15.500 6 21 12l-5.500 6',
  screen: 'M4 5h16v11H4zM2.500 20h19',
  made: 'M4 9h11v11H4zM9 9V4h11v11h-5',
  back: 'M15 5l-7 7 7 7',
} as const;
export type NextIconName = keyof typeof PATHS;
export const NextIcon = ({ name }: { name: NextIconName }) => <svg className="nx-icon" viewBox="0 0 24 24" aria-hidden="true"><path d={PATHS[name]} /></svg>;
