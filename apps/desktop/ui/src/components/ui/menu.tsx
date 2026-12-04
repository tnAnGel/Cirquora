import * as DM from '@radix-ui/react-dropdown-menu';
import * as CM from '@radix-ui/react-context-menu';
import { Check } from 'lucide-react';
import type { ReactNode } from 'react';
import { cn } from './cn';

/** Shared item styling for dropdown + context menus. */
export const menuContent =
  'cq-pop z-50 min-w-[190px] rounded-lg bg-surface-2 p-1 text-base text-fg shadow-pop outline-none';
export const menuItem =
  'relative flex h-7 cursor-default items-center gap-2 rounded-md px-2 outline-none select-none data-[disabled]:opacity-40 data-[highlighted]:bg-hover data-[highlighted]:font-medium data-[highlighted]:shadow-[inset_2px_0_0_var(--c-accent)] [&_svg]:shrink-0 [&_svg]:text-fg-subtle';
export const menuSep = 'my-1 h-px bg-line';
export const menuLabel = 'px-2 py-1 text-xs font-medium text-fg-subtle';

export interface MenuEntry {
  kind?: 'item' | 'separator' | 'label' | 'checkbox';
  label?: string;
  icon?: ReactNode;
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  checked?: boolean;
  onSelect?: () => void;
}

function Items({ entries, mode }: { entries: MenuEntry[]; mode: 'dropdown' | 'context' }) {
  const M = mode === 'dropdown' ? DM : CM;
  return (
    <>
      {entries.map((e, i) => {
        if (e.kind === 'separator') return <M.Separator key={i} className={menuSep} />;
        if (e.kind === 'label') return <M.Label key={i} className={menuLabel}>{e.label}</M.Label>;
        if (e.kind === 'checkbox')
          return (
            <M.CheckboxItem
              key={i}
              checked={!!e.checked}
              onCheckedChange={() => e.onSelect?.()}
              onSelect={(ev) => ev.preventDefault()}
              className={cn(menuItem, 'pl-7')}
            >
              <M.ItemIndicator className="absolute left-2">
                <Check size={13} className="!text-accent-text" />
              </M.ItemIndicator>
              {e.label}
            </M.CheckboxItem>
          );
        return (
          <M.Item
            key={i}
            disabled={e.disabled}
            onSelect={() => e.onSelect?.()}
            className={cn(menuItem, e.danger && 'text-danger data-[highlighted]:bg-danger-soft active:!bg-danger-soft [&_svg]:!text-danger')}
          >
            {e.icon}
            <span className="flex-1">{e.label}</span>
            {e.shortcut && <span className="mono text-xs text-fg-subtle">{e.shortcut}</span>}
          </M.Item>
        );
      })}
    </>
  );
}

export function DropdownMenu({
  trigger,
  entries,
  align = 'end',
}: {
  trigger: ReactNode;
  entries: MenuEntry[];
  align?: 'start' | 'end';
}) {
  return (
    <DM.Root>
      <DM.Trigger asChild>{trigger}</DM.Trigger>
      <DM.Portal>
        <DM.Content align={align} sideOffset={4} className={menuContent}>
          <Items entries={entries} mode="dropdown" />
        </DM.Content>
      </DM.Portal>
    </DM.Root>
  );
}

export function ContextMenu({ children, entries }: { children: ReactNode; entries: MenuEntry[] | (() => MenuEntry[]) }) {
  return (
    <CM.Root>
      <CM.Trigger asChild>{children}</CM.Trigger>
      <CM.Portal>
        <CM.Content className={menuContent}>
          <Items entries={typeof entries === 'function' ? entries() : entries} mode="context" />
        </CM.Content>
      </CM.Portal>
    </CM.Root>
  );
}
