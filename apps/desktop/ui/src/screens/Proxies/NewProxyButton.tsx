import { ChevronDown, Layers, Plus } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button, DropdownMenu, Tooltip, cn } from '@/components/ui';
import type { MenuEntry } from '@/components/ui';

/** Primary split button: main part creates one proxy, the chevron opens "New proxy…" / "New group of proxies…". */
export function NewProxyButton({
  onNew,
  onNewGroup,
  iconOnly,
  label,
}: {
  onNew: () => void;
  onNewGroup: () => void;
  iconOnly?: boolean;
  label?: string;
}) {
  const { t } = useTranslation();
  const entries: MenuEntry[] = [
    { label: t('proxies.newOne'), icon: <Plus size={13} />, onSelect: onNew },
    { label: t('proxies.newGroup'), icon: <Layers size={13} />, onSelect: onNewGroup },
  ];
  const main = (
    <Button
      variant="primary"
      onClick={onNew}
      aria-label={iconOnly ? (label ?? t('proxies.new')) : undefined}
      className={cn('rounded-r-none', iconOnly && '!w-8 !px-0')}
    >
      <Plus size={14} aria-hidden />
      {!iconOnly && (label ?? t('proxies.new'))}
    </Button>
  );
  return (
    <div className="inline-flex shrink-0">
      {iconOnly ? <Tooltip label={t('proxies.new')}>{main}</Tooltip> : main}
      <DropdownMenu
        entries={entries}
        trigger={
          <Button variant="primary" aria-label={t('proxies.newMenu')} className="!w-6 rounded-l-none border-l border-accent-fg/25 !px-0">
            <ChevronDown size={13} aria-hidden />
          </Button>
        }
      />
    </div>
  );
}
