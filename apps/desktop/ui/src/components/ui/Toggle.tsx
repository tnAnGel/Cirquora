import { cn } from './cn';

export function Toggle({
  checked,
  onChange,
  label,
  disabled,
  id,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  label: string;
  disabled?: boolean;
  id?: string;
}) {
  return (
    <button
      id={id}
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        'relative h-[18px] w-8 shrink-0 rounded-full border transition-colors disabled:pointer-events-none disabled:opacity-45',
        checked ? 'border-accent bg-accent hover:bg-accent-hover active:brightness-90' : 'border-control bg-surface-2 hover:bg-hover active:bg-pressed',
      )}
    >
      <span
        className={cn(
          'absolute top-[2px] left-0 h-3 w-3 rounded-full transition-transform',
          checked ? 'translate-x-[15px] bg-accent-fg' : 'translate-x-[2px] bg-fg-muted',
        )}
      />
    </button>
  );
}
