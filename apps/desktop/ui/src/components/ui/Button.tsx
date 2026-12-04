import { forwardRef } from 'react';
import type { ButtonHTMLAttributes } from 'react';
import { Loader2 } from 'lucide-react';
import { cn } from './cn';

export type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger';
export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: 'sm' | 'md';
  loading?: boolean;
}

const variants: Record<ButtonVariant, string> = {
  primary: 'bg-accent text-accent-fg hover:bg-accent-hover active:brightness-90 font-medium',
  secondary: 'bg-surface-2 text-fg border border-line-strong hover:bg-hover active:bg-pressed',
  ghost: 'text-fg-muted hover:bg-hover hover:text-fg active:bg-pressed',
  danger: 'bg-danger text-white hover:brightness-110 active:brightness-90 font-medium',
};

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = 'secondary', size = 'md', loading, disabled, className, children, type = 'button', ...rest },
  ref,
) {
  return (
    <button
      ref={ref}
      type={type}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      className={cn(
        'inline-flex items-center justify-center gap-1.5 rounded-md whitespace-nowrap transition-colors',
        'disabled:opacity-45 disabled:pointer-events-none',
        size === 'sm' ? 'h-7 px-2.5 text-sm' : 'h-8 px-3 text-base',
        variants[variant],
        className,
      )}
      {...rest}
    >
      {loading && <Loader2 size={13} className="cq-spin" aria-hidden />}
      {children}
    </button>
  );
});
