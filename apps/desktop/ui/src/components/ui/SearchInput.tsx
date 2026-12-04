import { forwardRef } from 'react';
import { Search, X } from 'lucide-react';
import { cn } from './cn';

export const SearchInput = forwardRef<HTMLInputElement, { value: string; onChange: (v: string) => void; placeholder: string; clearLabel: string; className?: string }>(
  function SearchInput({ value, onChange, placeholder, clearLabel, className }, ref) {
    return (
      <div className={cn('relative min-w-[110px] max-w-[280px] flex-[1_1_220px]', className)}>
        <Search size={14} aria-hidden className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-subtle" />
        <input
          ref={ref}
          type="search"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
          aria-label={placeholder}
          className="h-8 w-full rounded-md border border-control bg-surface-2 pr-7 pl-8 text-base placeholder:text-fg-subtle hover:bg-hover focus:bg-surface [&::-webkit-search-cancel-button]:hidden"
        />
        {value && (
          <button type="button" aria-label={clearLabel} onClick={() => onChange('')} className="absolute top-1/2 right-2 -translate-y-1/2 text-fg-subtle hover:text-fg">
            <X size={13} />
          </button>
        )}
      </div>
    );
  },
);

