import * as TG from '@radix-ui/react-toggle-group';
import type { ReactNode } from 'react';
import { cn } from './cn';

export interface SegmentedOption<T extends string> {
  value: T;
  label: ReactNode;
  ariaLabel?: string;
}

export function Segmented<T extends string>({
  value,
  onChange,
  options,
  label,
  size = 'md',
  fullWidth,
}: {
  value: T;
  onChange: (v: T) => void;
  options: SegmentedOption<T>[];
  label: string;
  size?: 'sm' | 'md';
  fullWidth?: boolean;
}) {
  return (
    <TG.Root
      type="single"
      value={value}
      onValueChange={(v) => v && onChange(v as T)}
      aria-label={label}
      className={cn('inline-flex max-w-full rounded-md border border-control bg-surface p-0.5', fullWidth && 'flex w-full')}
    >
      {options.map((o) => (
        <TG.Item
          key={o.value}
          value={o.value}
          aria-label={o.ariaLabel}
          className={cn(
            'inline-flex shrink-0 items-center justify-center gap-1 rounded-[4px] px-2.5 whitespace-nowrap text-fg-muted transition-colors hover:text-fg',
            fullWidth && 'flex-1',
            'data-[state=on]:bg-accent-soft data-[state=on]:text-accent-text data-[state=on]:shadow-[inset_0_0_0_1px_var(--c-accent-line)]',
            size === 'sm' ? 'h-6 text-sm' : 'h-7 text-base',
          )}
        >
          {o.label}
        </TG.Item>
      ))}
    </TG.Root>
  );
}
