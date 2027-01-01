// Honest drawn-dot empty & "can't be reached" state for /next menu surfaces (Round 1 L37).
// Shows a subtle dotted Saturn mark (-20° tilt, 0.27 height ratio) and ONE true plain sentence.
// Zero fake data, zero invented optimism, zero glow, >= 7:1 contrast in Dark (trueBlack) and Paper Light.
import type { HTMLAttributes, ReactNode } from 'react';
import { cn } from '../../lib/utils';
import './empty-honest.css';

export type EmptyHonestKind = 'empty' | 'unreachable';
export type EmptyHonestSurface = 'tasks' | 'made' | 'made-old-agents' | 'place' | 'channels' | 'earlier';

const SATURN_ANGLE_DEG = -20;
const SATURN_RING_RATIO = 0.27;
const SATURN_RAD = (SATURN_ANGLE_DEG * Math.PI) / 180;
const COS_T = Math.cos(SATURN_RAD);
const SIN_T = Math.sin(SATURN_RAD);
const CX = 24;
const CY = 24;
const RING_RX = 19.5;
const RING_RY = Number((RING_RX * SATURN_RING_RATIO).toFixed(2));

interface DotPoint {
  cx: number;
  cy: number;
  r: number;
  o: number;
}

const r2 = (n: number): number => Number(n.toFixed(2));

function buildPlanetDots(): readonly DotPoint[] {
  const dots: DotPoint[] = [];
  const rings: readonly { radius: number; count: number; dotR: number; o: number }[] = [
    { radius: 0, count: 1, dotR: 1.05, o: 0.78 },
    { radius: 3.1, count: 6, dotR: 0.92, o: 0.74 },
    { radius: 6.1, count: 12, dotR: 0.85, o: 0.62 },
    { radius: 8.9, count: 16, dotR: 0.72, o: 0.48 },
  ];
  for (const ring of rings) {
    for (let i = 0; i < ring.count; i += 1) {
      const a = (i / ring.count) * Math.PI * 2 + SATURN_RAD * 0.5;
      const x = CX + Math.cos(a) * ring.radius;
      const y = CY + Math.sin(a) * ring.radius;
      // Subtle top-left highlight matching the brand mark without adding glow.
      const lit = (CX - x) * 0.014 + (CY - y) * 0.014;
      dots.push({ cx: r2(x), cy: r2(y), r: ring.dotR, o: r2(Math.max(0.28, Math.min(0.88, ring.o + lit))) });
    }
  }
  return dots;
}

function ringPoint(u: number): { cx: number; cy: number } {
  const ex = RING_RX * Math.cos(u);
  const ey = RING_RX * SATURN_RING_RATIO * Math.sin(u);
  return {
    cx: r2(CX + ex * COS_T - ey * SIN_T),
    cy: r2(CY + ex * SIN_T + ey * COS_T),
  };
}

function buildRingDots(back: boolean, broken: boolean): readonly DotPoint[] {
  const dots: DotPoint[] = [];
  const start = back ? Math.PI + 0.14 : 0.08;
  const end = back ? Math.PI * 2 - 0.14 : Math.PI - 0.08;
  const count = back ? 11 : 15;
  for (let i = 0; i < count; i += 1) {
    const u = start + ((end - start) * i) / (count - 1);
    // Unreachable state leaves a calm visible break along the front-centre ring arc.
    if (broken && !back && u > Math.PI * 0.34 && u < Math.PI * 0.66) continue;
    const p = ringPoint(u);
    const fade = back ? 0.34 : 0.72 - 0.16 * Math.abs(Math.cos(u));
    dots.push({ cx: p.cx, cy: p.cy, r: back ? 0.78 : 0.92, o: r2(fade) });
  }
  return dots;
}

const PLANET_DOTS = buildPlanetDots();
const BACK_RING_DOTS = buildRingDots(true, false);
const FRONT_RING_SOLID = buildRingDots(false, false);
const FRONT_RING_BROKEN = buildRingDots(false, true);

const ARC_X = RING_RX * COS_T;
const ARC_Y = RING_RX * -SIN_T;
const FRONT_ARC_PATH = `M${r2(CX - ARC_X)} ${r2(CY + ARC_Y)}A${RING_RX} ${RING_RY} ${SATURN_ANGLE_DEG} 0 0 ${r2(CX + ARC_X)} ${r2(CY - ARC_Y)}`;

export function DottedSaturnGlyph({ broken = false }: { broken?: boolean }) {
  const frontDots = broken ? FRONT_RING_BROKEN : FRONT_RING_SOLID;
  return (
    <svg
      className="nx-eh-glyph"
      viewBox="0 0 48 48"
      width="48"
      height="48"
      aria-hidden="true"
      focusable="false"
      data-eh-glyph={broken ? 'saturn-broken' : 'saturn'}
      data-ring-angle={String(SATURN_ANGLE_DEG)}
      data-ring-ratio={String(SATURN_RING_RATIO)}
    >
      <g fill="currentColor">
        {BACK_RING_DOTS.map((d, i) => (
          <circle key={`b${i}`} cx={d.cx} cy={d.cy} r={d.r} fillOpacity={d.o} />
        ))}
        {PLANET_DOTS.map((d, i) => (
          <circle key={`p${i}`} cx={d.cx} cy={d.cy} r={d.r} fillOpacity={d.o} />
        ))}
      </g>
      <path
        d={FRONT_ARC_PATH}
        fill="none"
        stroke="currentColor"
        strokeWidth="0.6"
        strokeOpacity={broken ? 0.2 : 0.26}
        strokeDasharray={broken ? '2 3' : undefined}
      />
      <g fill="currentColor">
        {frontDots.map((d, i) => (
          <circle key={`f${i}`} cx={d.cx} cy={d.cy} r={d.r} fillOpacity={d.o} />
        ))}
      </g>
    </svg>
  );
}

export interface EmptyHonestProps {
  kind: EmptyHonestKind;
  surface: EmptyHonestSurface;
  message: string;
  action?: ReactNode;
  role?: 'status' | 'alert';
  className?: string;
  rootProps?: HTMLAttributes<HTMLDivElement> & Record<`data-${string}`, string | undefined>;
  messageProps?: HTMLAttributes<HTMLParagraphElement> & Record<`data-${string}`, string | undefined>;
}

export function EmptyHonest({
  kind,
  surface,
  message,
  action,
  role,
  className,
  rootProps,
  messageProps,
}: EmptyHonestProps) {
  return (
    <div
      {...rootProps}
      className={cn('nx-eh', kind === 'unreachable' && 'nx-eh-unreachable', className, rootProps?.className)}
      data-empty-honest={kind}
      data-empty-surface={surface}
      role={role ?? rootProps?.role}
    >
      <DottedSaturnGlyph broken={kind === 'unreachable'} />
      <p
        {...messageProps}
        className={cn('nx-eh-line', messageProps?.className)}
      >
        {message}
      </p>
      {action && <div className="nx-actions nx-eh-acts">{action}</div>}
    </div>
  );
}
