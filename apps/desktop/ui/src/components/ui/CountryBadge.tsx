import { Globe } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { cn } from './cn';
import { countryName } from '@/lib/format';

// Offline flag set (flag-icons, MIT; see THIRD_PARTY_NOTICES.md). Resolved to hashed URLs at build time,
// each SVG is its own asset so only flags actually shown are ever fetched.
const FLAGS = import.meta.glob('../../assets/flags/*.svg', { query: '?url', import: 'default', eager: true }) as Record<string, string>;

export function flagUrl(code: string | null | undefined): string | null {
  if (!code || !/^[A-Za-z]{2}$/.test(code)) return null;
  return FLAGS[`../../assets/flags/${code.toLowerCase()}.svg`] ?? null;
}

const SIZE = { sm: 'h-3 w-4', md: 'h-[15px] w-5' } as const;

/**
 * Rounded 4:3 flag with a hairline ring (visible on light and dark). Unknown codes get a neutral globe.
 * Accessible name is the country name; the 2-letter code is the tooltip.
 */
export function CountryBadge({ code, size = 'md', className }: { code: string; size?: 'sm' | 'md'; className?: string }) {
  const { i18n } = useTranslation();
  const url = flagUrl(code);
  const upper = code.toUpperCase();
  const name = url ? countryName(code, i18n.language) : code;
  return (
    <span
      role="img"
      aria-label={name}
      title={`${upper} · ${name}`}
      className={cn('relative inline-flex shrink-0 overflow-hidden rounded-[3px] bg-surface-2 align-middle', SIZE[size], className)}
    >
      {url ? (
        <img src={url} alt="" aria-hidden draggable={false} className="h-full w-full object-cover" />
      ) : (
        <Globe aria-hidden className="m-auto h-2.5 w-2.5 text-fg-subtle" />
      )}
      <span aria-hidden className="pointer-events-none absolute inset-0 rounded-[3px] ring-1 ring-inset ring-black/15 dark:ring-white/20" />
    </span>
  );
}
