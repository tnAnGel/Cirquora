import { useState } from 'react';
import type { ReactNode } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import {
  Badge, Button, ContextMenu, Dialog, DropdownMenu, IconButton, Input, LatencyPill, Popover, Progress, SearchInput, Segmented,
  Select, StatusDot, Toggle, Tooltip, TooltipProvider, cn,
} from './index';
import { FirstRun } from '@/screens/Proxies/FirstRun';
import type { ButtonVariant, MenuEntry } from './index';

/**
 * Dev-only visual test page (`?kit=1`): every primitive in every state so a human can eyeball hover / pressed /
 * focus-visible / disabled in both themes. Hover and press are real (interact with the elements); Tab shows focus.
 */
const VARIANTS: ButtonVariant[] = ['primary', 'secondary', 'ghost', 'danger'];

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="rounded-lg border border-line p-4">
      <h2 className="mb-3 text-sm font-semibold text-fg-muted">{title}</h2>
      <div className="flex flex-wrap items-center gap-3">{children}</div>
    </section>
  );
}

const entries: MenuEntry[] = [
  { label: 'Normal item', icon: <Plus size={13} /> },
  { label: 'Disabled item', disabled: true },
  { kind: 'checkbox', label: 'Checked', checked: true },
  { kind: 'separator' },
  { label: 'Danger item', danger: true, icon: <Trash2 size={13} /> },
];

export default function KitPage() {
  const [theme, setTheme] = useState(() => document.documentElement.dataset.theme ?? 'dark');
  const [on, setOn] = useState(true);
  const [seg, setSeg] = useState('a');
  const [sel, setSel] = useState('one');
  const [dlg, setDlg] = useState(false);
  const [q, setQ] = useState('');
  const flip = () => {
    const next = theme === 'dark' ? 'light' : 'dark';
    document.documentElement.dataset.theme = next;
    setTheme(next);
  };
  return (
    <TooltipProvider>
      <div className="h-full overflow-y-auto bg-app p-6 text-fg" data-testid="kit-page">
        <div className="mx-auto flex max-w-4xl flex-col gap-4">
          <header className="flex items-center justify-between">
            <h1 className="text-xl font-semibold">UI kit (dev only)</h1>
            <Button onClick={flip}>Theme: {theme}</Button>
          </header>

          <Section title="Button: variant x state (default / disabled / loading / small)">
            {VARIANTS.map((v) => (
              <div key={v} className="flex flex-col items-start gap-2">
                <Button variant={v}>{v}</Button>
                <Button variant={v} disabled>{v} disabled</Button>
                <Button variant={v} loading>{v} loading</Button>
                <Button variant={v} size="sm">{v} sm</Button>
              </div>
            ))}
          </Section>

          <Section title="IconButton: default / accent / danger / pressed / disabled">
            <IconButton label="Default" icon={<Plus size={14} />} />
            <IconButton label="Accent" tone="accent" icon={<Plus size={14} />} />
            <IconButton label="Danger" tone="danger" icon={<Trash2 size={14} />} />
            <IconButton label="Pressed" pressed icon={<Plus size={14} />} />
            <IconButton label="Disabled" disabled icon={<Plus size={14} />} />
            <IconButton label="Small" size="sm" icon={<Plus size={13} />} />
          </Section>

          <Section title="Toggle">
            <Toggle label="On/off" checked={on} onChange={setOn} />
            <Toggle label="Off" checked={false} onChange={() => undefined} />
            <Toggle label="Disabled on" checked disabled onChange={() => undefined} />
            <Toggle label="Disabled off" checked={false} disabled onChange={() => undefined} />
          </Section>

          <Section title="Segmented / Select / Search">
            <Segmented label="Demo" value={seg} onChange={setSeg} options={[{ value: 'a', label: 'One' }, { value: 'b', label: 'Two' }, { value: 'c', label: 'Three' }]} />
            <Select label="Demo select" value={sel} onChange={setSel} className="w-40" options={[{ value: 'one', label: 'One' }, { value: 'two', label: 'Two' }, { value: 'off', label: 'Disabled', disabled: true }]} />
            <Select label="Active compact" value={sel} onChange={setSel} compact active icon={<Plus size={13} />} options={[{ value: 'one', label: 'One' }]} />
            <SearchInput value={q} onChange={setQ} placeholder="Search…" clearLabel="Clear" className="w-48" />
          </Section>

          <Section title="Input: default / invalid / disabled / mono">
            <Input aria-label="Default" placeholder="Default" className="max-w-40" />
            <Input aria-label="Invalid" invalid defaultValue="Invalid" className="max-w-40" />
            <Input aria-label="Disabled" disabled defaultValue="Disabled" className="max-w-40" />
            <Input aria-label="Mono" mono defaultValue="127.0.0.1:9050" className="max-w-40" />
          </Section>

          <Section title="Overlays (click / right-click / hover)">
            <DropdownMenu entries={entries} trigger={<Button>Dropdown menu</Button>} />
            <ContextMenu entries={entries}>
              <div className="rounded-md border border-dashed border-line-strong px-4 py-2 text-sm text-fg-muted">Right-click me</div>
            </ContextMenu>
            <Popover trigger={<Button>Popover</Button>}>Popover content</Popover>
            <Tooltip label="Tooltip text" shortcut="K"><Button>Hover for tooltip</Button></Tooltip>
            <Button onClick={() => setDlg(true)}>Open dialog</Button>
            <Dialog open={dlg} onOpenChange={setDlg} title="Dialog" description="Dialog description" footer={<Button onClick={() => setDlg(false)}>Close</Button>}>
              <p className="text-sm text-fg-muted">Body text. Esc closes; focus returns to the trigger.</p>
            </Dialog>
          </Section>

          <Section title="Status, badges, progress">
            <StatusDot tone="ok" /><StatusDot tone="warn" /><StatusDot tone="danger" /><StatusDot tone="idle" /><StatusDot tone="ok" pulse />
            <Badge tone="ok">ok</Badge><Badge tone="warn">warn</Badge><Badge tone="danger">danger</Badge><Badge tone="info">info</Badge><Badge>idle</Badge>
            <LatencyPill ms={120} /><LatencyPill ms={900} /><LatencyPill ms={3000} /><LatencyPill ms={null} />
            <div className={cn('w-48')}><Progress value={60} label="Determinate" /></div>
            <div className="w-48"><Progress label="Indeterminate" /></div>
          </Section>
          <Section title="First-run empty state (Proxies, live engine / GeoIP status)">
            <FirstRun onCreatePool={() => undefined} onCreateOne={() => undefined} />
          </Section>
        </div>
      </div>
    </TooltipProvider>
  );
}
