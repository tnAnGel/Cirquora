import { forwardRef, useId } from 'react';
import type { InputHTMLAttributes, ReactNode } from 'react';
import { cn } from './cn';

export const Input = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement> & { invalid?: boolean; mono?: boolean }>(
  function Input({ className, invalid, mono, ...rest }, ref) {
    return (
      <input
        ref={ref}
        aria-invalid={invalid || undefined}
        className={cn(
          'h-8 w-full rounded-md border bg-surface-2 px-2.5 text-base text-fg placeholder:text-fg-subtle',
          'hover:bg-hover focus:bg-surface disabled:pointer-events-none disabled:opacity-45',
          invalid ? 'border-danger' : 'border-control',
          mono && 'mono',
          className,
        )}
        {...rest}
      />
    );
  },
);

/** Visible label + control + help/error wiring (aria-describedby). */
export function Field({
  label,
  error,
  hint,
  children,
  action,
}: {
  label: string;
  error?: string | null;
  hint?: string;
  action?: ReactNode;
  children: (p: { id: string; 'aria-describedby'?: string; invalid: boolean }) => ReactNode;
}) {
  const id = useId();
  const descId = `${id}-d`;
  const msg = error ?? hint;
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between">
        <label htmlFor={id} className="text-sm font-medium text-fg-muted">
          {label}
        </label>
        {action}
      </div>
      {children({ id, 'aria-describedby': msg ? descId : undefined, invalid: !!error })}
      {msg && (
        <p id={descId} role={error ? 'alert' : undefined} className={cn('text-xs', error ? 'text-danger' : 'text-fg-subtle')}>
          {msg}
        </p>
      )}
    </div>
  );
}
