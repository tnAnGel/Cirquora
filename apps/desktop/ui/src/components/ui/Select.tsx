import * as S from '@radix-ui/react-select';
import { Check, ChevronDown } from 'lucide-react';
import type { ReactNode } from 'react';
import { cn } from './cn';
import { Tooltip } from './Tooltip';

export interface SelectOption {
  value: string;
  label: ReactNode;
  /** Plain text for typeahead / trigger when label is rich. */
  text?: string;
  disabled?: boolean;
}

export function Select({
  value,
  onChange,
  options,
  label,
  icon,
  className,
  size = 'md',
  placeholder,
  id,
  compact,
  active,
}: {
  value: string;
  onChange: (v: string) => void;
  options: SelectOption[];
  label: string;
  icon?: ReactNode;
  className?: string;
  size?: 'sm' | 'md';
  placeholder?: string;
  id?: string;
  /** Icon-only trigger (tooltip + aria-label carry the name and current value); `active` shows a dot. */
  compact?: boolean;
  active?: boolean;
}) {
  const trigger = (
    <S.Trigger
      id={id}
      aria-label={label}
      className={cn(
        'relative inline-flex shrink-0 items-center rounded-md border border-control bg-surface-2 text-fg hover:bg-hover active:bg-pressed data-[disabled]:pointer-events-none data-[disabled]:opacity-45',
        'data-[placeholder]:text-fg-subtle',
        compact ? 'h-8 w-8 justify-center' : cn('gap-1.5', size === 'sm' ? 'h-7 px-2 text-sm' : 'h-8 px-2.5 text-base'),
        compact && active && 'border-accent-line text-accent-text',
        className,
      )}
    >
      {icon && <span className={compact && active ? 'text-accent-text' : 'text-fg-subtle'}>{icon}</span>}
      <span className={compact ? 'sr-only' : 'min-w-0 flex-1 truncate text-left'}>
        <S.Value placeholder={placeholder} />
      </span>
      {compact ? (
        active && <span aria-hidden className="absolute top-1 right-1 h-1.5 w-1.5 rounded-full bg-accent" />
      ) : (
        <S.Icon className="text-fg-subtle">
          <ChevronDown size={13} />
        </S.Icon>
      )}
    </S.Trigger>
  );
  return (
    <S.Root
      value={value}
      onValueChange={onChange}
      onOpenChange={(o) => {
        // Radix only aria-hides the app behind an open Select; make it inert so nothing focusable stays hidden (axe aria-hidden-focus).
        const root = document.getElementById('root');
        if (root) root.inert = o;
      }}
    >
      {compact ? <Tooltip label={label}>{trigger}</Tooltip> : trigger}
      <S.Portal>
        <S.Content
          position="popper"
          sideOffset={4}
          className="cq-pop z-50 max-h-[var(--radix-select-content-available-height)] min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-lg bg-surface-2 p-1 shadow-pop"
        >
          <S.Viewport className="max-h-72">
            {options.map((o) => (
              <S.Item
                key={o.value}
                value={o.value}
                disabled={o.disabled}
                textValue={o.text}
                className="relative flex h-7 cursor-default items-center rounded-md pr-7 pl-2 text-base text-fg outline-none data-[disabled]:opacity-40 data-[highlighted]:bg-hover data-[highlighted]:font-medium data-[highlighted]:shadow-[inset_2px_0_0_var(--c-accent)]"
              >
                <S.ItemText>{o.label}</S.ItemText>
                <S.ItemIndicator className="absolute right-2 text-accent-text">
                  <Check size={13} />
                </S.ItemIndicator>
              </S.Item>
            ))}
          </S.Viewport>
        </S.Content>
      </S.Portal>
    </S.Root>
  );
}
