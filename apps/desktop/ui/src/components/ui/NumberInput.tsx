import { useEffect, useState } from 'react';
import { cn } from './cn';

/** Integer input: keeps what the user typed (even empty) and only reports a number when it parses. */
export function NumberInput({
  value,
  onChange,
  unit,
  invalid,
  className,
  ...rest
}: {
  value: number;
  onChange: (n: number) => void;
  unit?: string;
  invalid?: boolean;
  className?: string;
  id?: string;
  'aria-describedby'?: string;
  'aria-label'?: string;
  disabled?: boolean;
}) {
  const [text, setText] = useState(Number.isNaN(value) ? '' : String(value));
  useEffect(() => {
    setText((cur) => (cur.trim() === '' ? (Number.isNaN(value) ? '' : String(value)) : Number(cur) === value ? cur : String(value)));
  }, [value]);
  return (
    <div className={cn('relative w-[120px]', className)}>
      <input
        {...rest}
        inputMode="numeric"
        value={text}
        aria-invalid={invalid || undefined}
        onChange={(e) => {
          const v = e.target.value.replace(/\D/g, '').slice(0, 9);
          setText(v);
          onChange(v === '' ? NaN : Number(v));
        }}
        className={cn(
          'mono h-8 w-full rounded-md border bg-surface-2 px-2.5 text-right text-base text-fg hover:bg-hover focus:bg-surface',
          unit && 'pr-7',
          invalid ? 'border-danger' : 'border-control',
        )}
      />
      {unit && <span aria-hidden className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-sm text-fg-subtle">{unit}</span>}
    </div>
  );
}
