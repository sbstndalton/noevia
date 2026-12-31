// The planet with its ring, drawn in dots. Every size has a drawing of its own: the smaller, the fewer and the larger its dots. A box of 48 by 48; the ring is tilted by 20 degrees and 0.27 as high
// as it is wide, and the planet's stripes and its shadow follow that tilt. One dot is 32 bits: x, y, how large, what it belongs to, how strong.
const DATA = {
  xl: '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',
  l: 'akalkGCHGZCCpo2QeWdtkG8IDZBkKI2QWOjlkE1o/ZCThv1IiegBWH8IyVhziXFYZ8n5WFuqZVhPKq1YQqqpWKEnoWGYSLGAjemFkILqOZB3itWQa+tdkGALzZBUDCWQR8xZkDuMQZCsqHFRpIl9YZrqUXCQqw2AhiutkHtMQZBwTMGQZQ0xkFmtjZBOLdGQQo3xkDbtzZC2KXEZreqBKaRrXTmaLB1Ij6zFSITtXVh57elYbq5hWGNuyVhX7yFYTE9dWECPfVg0z1VYvcqdIrULuUGq7J1RoC1pYZTuGXGJjr1wfe9NgHIvzZBmMD2QWhCZkE3Q3ZBBUP2QNPDVkLvs6SKyTclBqA6NUZ1vPVGSr91hh5BtcHxw8XBxEWWAZZHJgFnyHZBOElmQQjJxkDZyTYC2ry0irE/xMaGwoUGW0UFRi7HVYYByVWF1Es1xaXMxcF2zhXBR88GARfPhgDnzxXCZdFUijjThMYLVXUF3Nc1Ba5YpQYF2+SJ191kialepMl6X2TFSt+UxxEvY18kNQNfAbkzXr1MQ16STvNfLUmjXwhNU17f0HNetlNDXotVw15fWBNeMtoTXxTSk17t1fNexVjTXprbY15vXaNeQ1+jXhZhY13o4tNduuPjXYvkc17H3vNemeHTXmnkQ144ZkNeBmfDX50wFBeFtQRXZLkUV0A8lFcZP8SW8UKklshFZJKeR+SSdEo0kklMZJIdzmSR8dBEkcVR9JGY04SRa9TUlT5V9JUQVtSU4ldEVLPXRFSGVkQUY1LD1GxNQ5SJyNNbNKijW2MpE5eOKwPX1i2E18CytROgNvUTe7qlU1U+BVMtQRVTBMP1UtrGpZKwSSWShUuFklnNtZIuT9WSAdHFkdVThZGoVTWRetalkUzX9VEe2RVQ8FnlUMHadVCS2oUQZFnVEDlXpNQp0nRUP01EFF/JBBSERVPXPiWD120ldBebpiQXxqhUV',
  m: 'a4ZWEF3m9hCIZooQeie2EGpIkhBZ6S4QSMluEJynSbiO6JnIf6mZyG/KbchfSxXITmuJyD0rocisqFHRoGmh8JKqqgCEK4oQdSxKEGXs6hBWTWoQRk26EDZNthC5Ca2hrOsBwZ9MEeGQ7P3wgi3KAHLuehBjjw4QU8+CEEPPyhAzz74Qwss5SrdMhWmqTZGJnI59mY5vSah/7/24cVCdyGJRIchTEYnIQ7HFyDQxtci9zlVKsG9laaKQUXmUESGJhXHZmXZyfahnMwW4V7NtuEgTrbg4U6W4l5U5gojV5ZJ5tnmhanbxsVrXQbFLN1mxya0JF85RYRfB0pUXtDOVF6YUdRfI9CUXuzVJF6yWPRedVxEXjdfFF334WRdt2M0XXXkFF7XXxReouJkXmxlJF40Z2Rd+2kUX8iu91eltUeTdzpn00Q+yBMOwshS2EZYUp/JqFJmzKhSLM94UfJR+FG3VDhRe1Y4UT7X6FEBWSgQw9nX0IXZt5BKV6dUN1EGlFpKtlSIxZYXPCYmF3omRle1qFaU=',
  s: 'bqZC8FsnJvCSxurggKha8GzJbvBYKjLwQsqO8KloekmVijJ4f8uCiGkMiohRjUqIOY2SiLqKblGnTC6Rki2OwHwuruBlb5bwTjA+8DZwcvC1TmJBog+2cY4Q0qF5ccLAZFKG0E7TDuA48zLgh3cSIm+34jJXOFJBxuy9h8oTGYe1FLmHnrYFh7eXlYekmLmHkNmhh3x6SYf0a/Jl5k36hNTPlpTCEPakrrIqtJrTPrSGdDa0cdUKtFz1vrRHtkqkMhailBx2lnQKNV5FEfL2BdipUfXuCb4l',
  xs: 'ciZL8Find/CbZ9vQf0nX8GDLN/BBC/fwtSpnUZksk8B6rjPwWw9n8Dpv//Ctj48xkvEjgXdSZ7Ba01fQPZPH4MZNjhe3V2oXmlkGF3vaIhfyLGcl3C7zVMKQ63SnkpOEi5P7hG71J4RRtg90M/abVBYWayUN05q16emWtQ==',
} as const;
type Level = keyof typeof DATA;
/** The planet, the ring with the night side, and the stripe that blushes. */
type Part = 0 | 1 | 2;
interface Dot { x: number; y: number; r: number; part: Part; faint: number }
/** What her tasks do, in the sky round it: a moon while she works, a yellow meteor when something needs him, a green comet when something is ready. */
export interface LogoLights { working?: boolean; needs?: boolean; ready?: boolean }

const STRENGTH = [1, 0.76, 0.54, 0.34], RING: Record<Level, number> = { xl: 21.13, l: 22.03, m: 22.85, s: 23.52, xs: 23.5 }, LINE: Record<Level, number> = { xl: 0.35, l: 0.6, m: 0.9, s: 1.2, xs: 1.5 }, SKY: Record<Level, number> = { xl: 0.9, l: 1, m: 1.15, s: 1.35, xs: 1.6 };
const short = (v: number): number => Number(v.toFixed(2)), drawn = new Map<Level, Dot[]>(), allInside = new Map<Level, string>();
/** The drawing for a width in the screen's own dots. */
export const levelFor = (width: number): Level => (width >= 150 ? 'xl' : width >= 66 ? 'l' : width >= 44 ? 'm' : width >= 27 ? 's' : 'xs');

export function dotsOf(level: Level): Dot[] {
  const known = drawn.get(level);
  if (known) return known;
  const bytes = atob(DATA[level]), dots: Dot[] = [];
  for (let i = 0; i < bytes.length; i += 4) {
    const n = ((bytes.charCodeAt(i) << 24) | (bytes.charCodeAt(i + 1) << 16) | (bytes.charCodeAt(i + 2) << 8) | bytes.charCodeAt(i + 3)) >>> 0;
    dots.push({ x: ((n >>> 21) / 2047) * 48, y: (((n >>> 10) & 2047) / 2047) * 48, r: (((n >>> 4) & 63) / 63) * 3, part: ((n >>> 2) & 3) as Part, faint: n & 3 });
  }
  drawn.set(level, dots);
  return dots;
}
const circle = (x: number, y: number, r: number, a = 1): string => `<circle cx="${short(x)}" cy="${short(y)}" r="${short(r)}"${a < 1 ? ` fill-opacity="${short(a)}"` : ''}/>`;
function lights(level: Level, on: LogoLights): string {
  const k = SKY[level], big = level === 'xl' || level === 'l';
  const tail = (x: number, y: number, dx: number, dy: number, n: number, step: number, r: number, bend: number, wide: number): string => {
    let out = '';
    for (let i = n; i > 0; i -= 1) { const s = i / n, w = wide ? ((i % 2) - 0.5) * wide * 2.2 * (1 - s * 0.5) : 0, off = w - bend * 2.4 * s * s; out += circle(x + dx * step * i - dy * off, y + dy * step * i + dx * off, r * (1 - 0.62 * s) * k, 0.85 - 0.6 * s); }
    return out + circle(x, y, r * k);
  };
  let out = '';
  if (on.ready) out += `<g class="nx-lit-ready">${tail(10.2, 10.6, -0.8, -0.56, big ? 9 : 5, big ? 0.95 : 1.7, 1.25, 1.1, level === 'xs' ? 0 : 0.5)}</g>`;
  if (on.needs) out += `<g class="nx-lit-needs">${tail(38.2, 9.6, 0.72, -0.7, big ? 7 : 4, big ? 0.95 : 1.6, 1.3, 0, 0)}</g>`;
  if (on.working) {
    let moon = ''; const q = 2.3 * k;
    if (!big) moon = circle(39.4, 39.6, 1.7 * k);
    else for (let i = 0; i < 7; i += 1) { const a = (i - 1) * 1.0472 + 0.3, x = i ? Math.cos(a) * q * 0.62 : 0, y = i ? Math.sin(a) * q * 0.62 : 0; moon += circle(39.4 + x, 39.6 + y, q * 0.31, Math.max(0.35, Math.min(1, 0.78 - 0.27 * (x + y)))); }
    out += `<g class="nx-lit-working">${moon}</g>`;
  }
  return out;
}
/** What stands inside the 48 by 48 box, as SVG text. Every number in it is worked out here, and its colours are the stylesheet's (next/frame.css). */
export function logoInside(level: Level, on: LogoLights = {}): string {
  const all = Boolean(on.working && on.needs && on.ready);
  if (all) {
    const cached = allInside.get(level);
    if (cached !== undefined) return cached;
  }
  const groups = new Map<string, string>();
  for (const { x, y, r, part, faint } of dotsOf(level)) groups.set(`${part}${faint}`, (groups.get(`${part}${faint}`) ?? '') + circle(x, y, r));
  const lay = (part: Part, name: string) => [3, 2, 1, 0].map((n) => { const g = groups.get(`${part}${n}`); return g ? `<g class="${name}"${STRENGTH[n] < 1 ? ` fill-opacity="${STRENGTH[n]}"` : ''}>${g}</g>` : ''; }).join('');
  const a = RING[level], t = (20 * Math.PI) / 180, x = a * Math.cos(t), y = a * Math.sin(t);
  const line = `<path class="nx-logo-line" stroke-width="${LINE[level]}" d="M${short(24 - x)} ${short(24 + y)}A${short(a)} ${short(a * 0.27)} -20 0 0 ${short(24 + x)} ${short(24 - y)}"/>`;
  const out = lay(0, 'nx-logo-body') + lay(2, 'nx-logo-blush') + line + lay(1, 'nx-logo-ring') + lights(level, on);
  if (all) allInside.set(level, out);
  return out;
}
