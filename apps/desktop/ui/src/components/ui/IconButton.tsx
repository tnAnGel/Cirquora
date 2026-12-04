import { forwardRef } from 'react';
import type { ButtonHTMLAttributes, ReactNode } from 'react';
import { cn } from './cn';
import { Tooltip } from './Tooltip';

export interface IconButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'children'> {
  /** Required: used as aria-label and tooltip. */
  label: string;
  shortcut?: string;
  icon: ReactNode;
  size?: 'sm' | 'md';
  tone?: 'default' | 'accent' | 'danger';
  pressed?: boolean;
}

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(function IconButton(
  { label, shortcut, icon, size = 'md', tone = 'default', pressed, className, type = 'button', ...rest },
  ref,
) {
  return (
    <Tooltip label={label} shortcut={shortcut}>
      <button
        ref={ref}
        type={type}
        aria-label={label}
        aria-pressed={pressed}
        className={cn(
          'inline-flex shrink-0 items-center justify-center rounded-md transition-colors disabled:pointer-events-none disabled:opacity-40',
          size === 'sm' ? 'h-6 w-6' : 'h-7 w-7',
          tone === 'accent' && 'text-accent-text hover:bg-accent-soft active:bg-pressed',
          tone === 'danger' && 'text-fg-muted hover:bg-danger-soft hover:text-danger active:bg-danger-soft',
          tone === 'default' && 'text-fg-muted hover:bg-hover hover:text-fg active:bg-pressed',
          pressed && 'bg-hover text-fg',
          className,
        )}
        {...rest}
      >
        {icon}
      </button>
    </Tooltip>
  );
});
