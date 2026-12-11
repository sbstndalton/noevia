import { sparkReady, sparkRuns, SPARK_MIN_POINTS, type SparkPoint } from '../data/engine-live-parse';
import { cn } from '../lib/utils';

/** A small hand-drawn line chart (no chart library): an svg polyline per unbroken run of readings, so a missing reading, a failed read or a stretch
 *  with the tab hidden leaves a gap instead of a made-up point. `points` carry the time each was taken (newest last); the newest sits at the right edge
 *  and `windowMs` fills the width. Until `minPoints` measured readings spanning `minSpanMs` exist nothing is drawn (a lone blip says nothing): the caller's `collecting`
 *  words show instead. The caller words `label` (latest, lowest and highest as text); the drawing carries no meaning of its own beyond it. */
export function Sparkline({ points, windowMs, gapMs, label, collecting, minPoints = SPARK_MIN_POINTS, minSpanMs = 0, className, width = 120, height = 32 }: { points: readonly SparkPoint[]; windowMs: number; gapMs: number; label: string; collecting: string; minPoints?: number; /** The readings must also span this long (ms) before a line is drawn. */ minSpanMs?: number; className?: string; width?: number; height?: number }) {
  if (!sparkReady(points, minPoints, minSpanMs)) return <span data-spark-collecting="" className="text-xs font-normal text-fg-muted">{collecting}</span>;
  const runs = sparkRuns(points, windowMs, gapMs, width, height, 2, minPoints, minSpanMs);
  return (
    <svg role="img" aria-label={label} viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" className={cn('h-8 w-full text-brand', className)}>
      {runs.map((run, i) => (
        run.includes(' ')
          ? <polyline key={i} points={run} fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
          : <circle key={i} cx={run.split(',')[0]} cy={run.split(',')[1]} r={1.5} fill="currentColor" />
      ))}
    </svg>
  );
}
