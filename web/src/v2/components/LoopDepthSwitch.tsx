import { useId, type KeyboardEvent } from "react";
import { Repeat } from "lucide-react";
import { cn } from "../lib/utils";
import type { LoopAdapter } from "../../shared/loop-adapter";
import '../i18n/chat';
import { useT } from '../i18n';

/** The Deep Loop switch: Off, then 2x up to the model's most loops. One radio group (arrow keys move and choose, Home and End jump), each segment a 44 px target on a phone. */
export function LoopDepthSwitch({ adapter, depth, onChange, className }: { adapter: LoopAdapter; depth: number; onChange: (depth: number) => void; className?: string }) {
  const t = useT();
  const hintId = useId();
  const depths = Array.from({ length: adapter.maxDepth }, (_, i) => i + 1);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const keys = ["ArrowRight", "ArrowDown", "ArrowLeft", "ArrowUp", "Home", "End"];
    if (!keys.includes(e.key)) return;
    e.preventDefault();
    const at = depths.indexOf(depth);
    const next = e.key === "Home" ? 0 : e.key === "End" ? depths.length - 1 : e.key === "ArrowRight" || e.key === "ArrowDown" ? Math.min(at + 1, depths.length - 1) : Math.max(at - 1, 0);
    onChange(depths[next]);
    const buttons = e.currentTarget.querySelectorAll<HTMLElement>("[role=\"radio\"]");
    buttons[next]?.focus();
  };
  return (
    <div className={cn("flex items-center gap-2", className)} data-loop-switch>
      <span className="inline-flex items-center gap-1 text-xs text-fg-muted" aria-hidden>
        <Repeat className="size-3.5" strokeWidth={1.75} />
        {t("chat.loop.label")}
      </span>
      <span id={hintId} className="sr-only">{t("chat.loop.hint")}</span>
      <div role="radiogroup" aria-label={t("chat.loop.label")} aria-describedby={hintId} title={t("chat.loop.hint")} onKeyDown={onKeyDown} className="inline-flex rounded-md bg-hover p-0.5">
        {depths.map((d) => {
          const on = d === depth;
          const word = d === 1 ? t("chat.loop.off") : t("chat.loop.times", { n: d });
          return (
            <button
              key={d}
              type="button"
              role="radio"
              aria-checked={on}
              aria-label={d === 1 ? t("chat.loop.segOff") : t("chat.loop.segTimes", { n: d })}
              tabIndex={on ? 0 : -1}
              onClick={() => onChange(d)}
              className={cn("inline-flex h-line-7 min-w-9 items-center justify-center rounded-sm px-2 text-xs transition-colors duration-instant phone:min-h-touch phone:min-w-touch", on ? "bg-elevated text-fg shadow-raised" : "text-fg-muted hover:text-fg")}
            >
              {word}
            </button>
          );
        })}
      </div>
    </div>
  );
}
