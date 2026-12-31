import { clsx, type ClassValue } from 'clsx';
import { extendTailwindMerge } from 'tailwind-merge';

// The heights for one line of letters (tokens.css): the last height given wins, as with h-8.
const twMerge = extendTailwindMerge({ extend: { theme: { spacing: ['line-6', 'line-7', 'line-8', 'line-9'] } } });

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}
