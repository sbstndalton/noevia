// Engine Live memory bar (stacked segments) for a Theme Studio palette.
//
// The ten curated presets get their two segment tones from tokens.css (a colour-mix of the preset's own text and card, proven 3:1 in
// tests/client/v2-engine-seg-contrast.test.cjs). A Theme Studio palette is the person's own pick of four colours, so those mixes can land anywhere:
// text close to the card, a mid-grey card, an accent equal to the text. CSS cannot promise a minimum gap, so for a custom palette the tones are
// worked out here when the palette is applied (theme.ts sets them inline as --seg-model, --seg-kv and, only when needed, --seg-track).
//
// What it guarantees (WCAG 1.4.11, 3:1): the two tones are 3:1 from each other, and each is 3:1 from the bar track (the --field wash over the card)
// and from the card itself (the legend swatch). It starts from the same tones tokens.css derives, keeps them when they already pass, and otherwise
// moves each one the shortest distance in oklab lightness (its hue is kept). Two solid tones cannot both be 3:1 from a track whose relative luminance
// sits in roughly 0.067-0.10 or 0.30-0.40 (there is no room on either side), so there the track itself is nudged the smallest step that makes room;
// and when the card is in one of those bands the legend swatch cannot reach 3:1 from it whatever its colour, so only the bar is guaranteed.
// The card and the track are re-derived here from the same rules as tokens.css; the test compares them with the stylesheet's own values.

export type SegPalette = {
  /** The Theme Studio surface (#rrggbb). Ignored in true black, where the card steps up from #000 in the text tint. */
  surface: string;
  text: string;
  accent: string;
  /** The page is dark (light otherwise). */
  dark: boolean;
  /** Dark + true black: the card is the black ladder of tokens.css, not the picked surface. */
  trueBlack?: boolean;
};
export type SegTones = {
  model: string;
  kv: string;
  /** An opaque bar track, only when the natural one (the --field wash) leaves no room for two tones; null keeps the wash. */
  track: string | null;
};

/** The ratio asked for is 3:1; a little extra so that rounding to 8-bit hex cannot dip below it. */
export const SEG_MIN_RATIO = 3.05;
/** Share of the text colour in the --field wash (tokens.css: 7% dark, 5.5% light). */
export const FIELD_SHARE = { dark: 0.07, light: 0.055 } as const;

type Rgb = [number, number, number]; // 0-255
type Lab = [number, number, number];
type Cand = { hex: string; lab: Lab; lum: number };

const parse = (v: string): Rgb | null => {
  const m = /^#?([0-9a-f]{6})$/i.exec(v.trim());
  if (!m) return null;
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
};
const hexOf = (rgb: Rgb): string => '#' + rgb.map((v) => Math.round(Math.max(0, Math.min(255, v))).toString(16).padStart(2, '0')).join('');

const toLinear = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const fromLinear = (c: number) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);

function toLab(rgb: Rgb): Lab {
  const [R, G, B] = rgb.map((v) => toLinear(v / 255));
  const l = Math.cbrt(0.4122214708 * R + 0.5363325363 * G + 0.0514459929 * B);
  const m = Math.cbrt(0.2119034982 * R + 0.6806995451 * G + 0.1073969566 * B);
  const s = Math.cbrt(0.0883024619 * R + 0.2817188376 * G + 0.6299787005 * B);
  return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
}
/** Linear-light sRGB for an oklab colour, not clamped (so a caller can tell whether it is inside the gamut). */
function linearOf([L, a, b]: Lab): Rgb {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s];
}
const labToRgb = (lab: Lab): Rgb => linearOf(lab).map((v) => fromLinear(Math.min(1, Math.max(0, v))) * 255) as Rgb;
const mixLab = (a: Lab, wa: number, b: Lab): Lab => [a[0] * wa + b[0] * (1 - wa), a[1] * wa + b[1] * (1 - wa), a[2] * wa + b[2] * (1 - wa)];

/** WCAG relative luminance of an 8-bit colour. */
const lumOf = (rgb: Rgb): number => {
  const [r, g, b] = rgb.map((v) => toLinear(Math.round(v) / 255));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const ratio = (x: number, y: number): number => (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);

const cand = (rgb: Rgb): Cand => { const hex = hexOf(rgb); const px = parse(hex) as Rgb; return { hex, lab: toLab(px), lum: lumOf(px) }; };

/** The oklab colour with lightness `L` and the hue of `lab`, with as much of its chroma as the sRGB gamut allows at that lightness. */
function atLightness(lab: Lab, L: number): Rgb {
  const fits = (s: number) => linearOf([L, lab[1] * s, lab[2] * s]).every((v) => v >= -0.0005 && v <= 1.0005);
  if (fits(1)) return labToRgb([L, lab[1], lab[2]]);
  let [lo, hi] = [0, 1];
  for (let i = 0; i < 12; i++) { const mid = (lo + hi) / 2; if (fits(mid)) lo = mid; else hi = mid; }
  return labToRgb([L, lab[1] * lo, lab[2] * lo]);
}

const STEPS = 200;
/** Every lightness step of one hue, as 8-bit colours. */
const ladder = (lab: Lab): Cand[] => Array.from({ length: STEPS + 1 }, (_, i) => cand(atLightness(lab, i / STEPS)));

/** The two tones nearest to their natural lightness that each keep `MIN` from every luminance in `from` and from each other. */
function nearest(a: Cand[], b: Cand[], natA: Lab, natB: Lab, from: number[]): [Cand, Cand] | null {
  const ok = (c: Cand) => from.every((x) => ratio(c.lum, x) >= SEG_MIN_RATIO);
  const [fa, fb] = [a.filter(ok), b.filter(ok)];
  let best: [Cand, Cand] | null = null;
  let cost = Infinity;
  for (const x of fa) {
    const cx = Math.abs(x.lab[0] - natA[0]);
    if (cx >= cost) continue;
    for (const y of fb) {
      const c = cx + Math.abs(y.lab[0] - natB[0]);
      if (c < cost && ratio(x.lum, y.lum) >= SEG_MIN_RATIO) { cost = c; best = [x, y]; }
    }
  }
  return best;
}

/** The card the bar sits on, as tokens.css paints it: the picked surface, or in true black the black ladder (#000 80% / text 20%, in oklab). */
export function segCard(p: Pick<SegPalette, 'surface' | 'text' | 'dark' | 'trueBlack'>): string | null {
  const [surface, text] = [parse(p.surface), parse(p.text)];
  if (!surface || !text) return null;
  return p.dark && p.trueBlack ? hexOf(labToRgb(mixLab([0, 0, 0], 0.8, toLab(text)))) : hexOf(surface);
}

/** The bar track: the --field wash (the text colour at a few percent) over the card, composited in sRGB as a browser paints it. */
export function segTrack(card: string, text: string, dark: boolean): string | null {
  const [c, t] = [parse(card), parse(text)];
  if (!c || !t) return null;
  const a = dark ? FIELD_SHARE.dark : FIELD_SHARE.light;
  return hexOf([0, 1, 2].map((i) => t[i] * a + c[i] * (1 - a)) as Rgb);
}

/** The two bar tones (and, if no pair of tones can fit on the natural track, a nudged track) for one applied palette. Null for a colour that is not #rrggbb. */
export function segTones(p: SegPalette): SegTones | null {
  const [cardHex, textRgb, accentRgb] = [segCard(p), parse(p.text), parse(p.accent)];
  if (!cardHex || !textRgb || !accentRgb) return null;
  const trackHex = segTrack(cardHex, p.text, p.dark) as string;
  const [card, track] = [cand(parse(cardHex) as Rgb), cand(parse(trackHex) as Rgb)];
  const [text, accent] = [toLab(textRgb), toLab(accentRgb)];
  // The tones tokens.css derives for this theme (dark: a mid tone and the text; light: the text and a mid tone), each with a tenth of the accent.
  const tint = (lab: Lab) => mixLab(accent, 0.1, lab);
  const midDark = tint(mixLab(text, 0.475, card.lab));
  const midLight = tint(mixLab(text, 0.525, card.lab));
  const natModel = p.dark ? midDark : tint(text);
  const natKv = p.dark ? text : midLight;
  const [nm, nk] = [cand(labToRgb(natModel)), cand(labToRgb(natKv))];
  const passes = (m: Cand, k: Cand, from: number[]) => [m, k].every((c) => from.every((x) => ratio(c.lum, x) >= SEG_MIN_RATIO)) && ratio(m.lum, k.lum) >= SEG_MIN_RATIO;
  const against = [track.lum, card.lum];
  if (passes(nm, nk, against)) return { model: nm.hex, kv: nk.hex, track: null };

  const [lm, lk] = [ladder(natModel), ladder(natKv)];
  const fit = nearest(lm, lk, natModel, natKv, against);
  if (fit) return { model: fit[0].hex, kv: fit[1].hex, track: null };

  // No pair fits between this track and this card: move the track the smallest step (in lightness) to somewhere one does, the card itself first
  // (the bar then sits flush on it), and if the card is in a band no tone can clear, give up the legend swatch and keep the bar.
  const options = [...ladder(toLab(parse(trackHex) as Rgb)), card].sort((x, y) => Math.abs(x.lab[0] - track.lab[0]) - Math.abs(y.lab[0] - track.lab[0]));
  for (const from of [(t: Cand) => [t.lum, card.lum], (t: Cand) => [t.lum]]) {
    for (const t of options) {
      const pair = nearest(lm, lk, natModel, natKv, from(t));
      if (pair) return { model: pair[0].hex, kv: pair[1].hex, track: t.hex };
    }
  }
  return { model: nm.hex, kv: nk.hex, track: null };
}

// ---------- Engine Live layer strip: tones for devices 3 to 6 ----------
//
// The strip draws one cell per layer, toned by the device that holds it. Devices 1 and 2 use the two tones above (the only pair that can be 3:1 apart
// whatever the card: two tones fill the room between a dark card and white, or a light card and black). No third tone can be 3:1 from both, so devices 3
// to 6 are told apart by hue (blue, green, amber, violet) AND by the mark cut into their cells (LayerStrip.tsx), never by colour alone. What is guaranteed
// here is what WCAG 1.4.11 asks of a graphic: each of these tones is 3:1 from the bar track and from the card, in every palette (a single tone always has
// room on one side of a surface, unlike a pair). The hues are fixed on purpose: an accent that is itself green or amber must not give two devices the same
// hue. tokens.css holds the same four tones for the curated presets (checked in tests/client/v2-engine-layer-tones.test.cjs); a Theme Studio palette gets
// these (theme.ts sets them inline), so the guarantee does not depend on what the person picked.

/** Oklab hue angles of the four device hues: blue, green, amber, violet. */
const DEVICE_HUES = [250, 145, 85, 320].map((deg) => (deg * Math.PI) / 180);
/** The chroma asked for (oklab), cut down where the sRGB gamut has less room at that lightness. */
const DEVICE_CHROMA = 0.12;

/** The tones of the third to sixth device for one applied palette, in order (blue, green, amber, violet). Null for a colour that is not #rrggbb. */
export function segDeviceTones(p: SegPalette): string[] | null {
  const [base, cardHex] = [segTones(p), segCard(p)];
  if (!base || !cardHex) return null;
  const trackHex = base.track ?? (segTrack(cardHex, p.text, p.dark) as string);
  const [card, track] = [cand(parse(cardHex) as Rgb), cand(parse(trackHex) as Rgb)];
  const natural = p.dark ? 0.78 : 0.45;
  const ok = (c: Cand) => ratio(c.lum, track.lum) >= SEG_MIN_RATIO && ratio(c.lum, card.lum) >= SEG_MIN_RATIO;
  return DEVICE_HUES.map((hue) => {
    const lab: Lab = [natural, DEVICE_CHROMA * Math.cos(hue), DEVICE_CHROMA * Math.sin(hue)];
    const best = ladder(lab).filter(ok).sort((x, y) => Math.abs(x.lab[0] - natural) - Math.abs(y.lab[0] - natural))[0];
    return best ? best.hex : hexOf(p.dark ? [255, 255, 255] : [0, 0, 0]);
  });
}
