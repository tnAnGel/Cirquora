import { describe, expect, it, vi, beforeEach } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import i18n from '@/i18n';
import { Button, IconButton, Progress, Toggle, TooltipProvider } from '@/components/ui';
import { DEFAULT_FILTERS, sanitizeFilters, sanitizeSort, useUiStore } from '@/store/uiStore';
import { useProxyStore } from '@/store/proxyStore';
import { buildSnippets, SNIPPET_IDS } from '@/lib/poolSnippets';
import { primaryEndpoint } from '@/lib/pool';
import { FirstRun, firstRunSteps } from '@/screens/Proxies/FirstRun';
import { PoolExportDialog } from '@/screens/Proxies/PoolExportDialog';
import { HowToStrip } from '@/screens/Proxies/HowToStrip';
import { ProxyRowView } from '@/screens/Proxies/ProxyRowView';
import type { GeoipStatus } from '@/api/types';
import { cfg, st } from './fixtures';

const engineMock = vi.hoisted(() => ({ state: { state: 'bootstrapping', percent: 40, note: 'Loading directory' } as unknown }));
const geoipMock = vi.hoisted(() => ({ data: undefined as unknown }));
vi.mock('@/api/hooks', async (orig) => ({
  ...(await orig<Record<string, unknown>>()),
  useEngine: () => ({ data: engineMock.state }),
  useGeoip: () => ({ data: geoipMock.data }),
}));

const t = (k: string, o?: Record<string, unknown>) => String((i18n.t as unknown as (k: string, o?: unknown) => string)(k, o));
const geo = (over: Partial<GeoipStatus>): GeoipStatus => ({ state: 'missing', version: null, build_epoch: null, source: null, last_checked: null, last_updated: null, error: null, waiting_for_tor: false, editions: [], ...over });

function wrap(ui: ReactNode) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <TooltipProvider>{ui}</TooltipProvider>
    </QueryClientProvider>,
  );
}

beforeEach(async () => {
  await i18n.changeLanguage('en');
  localStorage.clear();
});

describe('pool snippets', () => {
  it('builds a socks5h curl line and keeps credentials out', () => {
    const s = buildSnippets(cfg('1', { listen_port: 9050 }));
    expect(s.curl.text).toContain('--proxy socks5h://127.0.0.1:9050');
    expect(s.proxychains.text).toContain('socks5 127.0.0.1 9050');
    expect(Object.keys(s).sort()).toEqual([...SNIPPET_IDS].sort());
    expect(s.curl.text).not.toContain('USER');
  });
  it('uses USER:PASS placeholders for authenticated endpoints, HTTP scheme for http_connect, loopback for wildcard bind', () => {
    const s = buildSnippets(cfg('1', { listen_ip: '0.0.0.0', listen_port: 8080, protocol: 'http_connect', auth: { username: 'bob', secret_ref: 'x' } }));
    expect(s.curl.text).toContain('http://USER:PASS@127.0.0.1:8080');
    expect(s.curl.text).not.toContain('bob');
    expect(s.node.text).toContain('HttpsProxyAgent');
    expect(s.firefox.text).toContain('HTTP Proxy: 127.0.0.1');
    expect(s.proxychains.text).toContain('http 127.0.0.1 8080 USER PASS');
  });
  it('brackets are stripped for IPv6 in browser settings but kept in URLs', () => {
    const s = buildSnippets(cfg('1', { listen_ip: '::', listen_port: 9050 }));
    expect(s.curl.text).toContain('[::1]:9050');
    expect(s.firefox.text).toContain('Host: ::1');
  });
  it('primaryEndpoint picks the lowest port', () => {
    expect(primaryEndpoint([cfg('3'), cfg('1'), cfg('2')])?.id).toBe('1');
    expect(primaryEndpoint([])).toBeNull();
  });
});

describe('persisted ui state', () => {
  it('sanitizes garbage filters and sort from storage', () => {
    expect(sanitizeFilters({ search: 5, status: 'nope', country: 'toolong', group: 7 })).toEqual(DEFAULT_FILTERS);
    expect(sanitizeFilters({ search: 'nl', status: 'running', country: 'NL', group: 'g1' })).toEqual({ search: 'nl', status: 'running', country: 'NL', group: 'g1' });
    expect(sanitizeFilters(null)).toEqual(DEFAULT_FILTERS);
    const fb = { key: 'name', dir: 'asc' } as const;
    expect(sanitizeSort({ key: 'bogus', dir: 'asc' }, fb)).toEqual(fb);
    expect(sanitizeSort({ key: 'latency', dir: 'desc' }, fb)).toEqual({ key: 'latency', dir: 'desc' });
  });
  it('persists sort and filters to localStorage and keeps selection session-only', () => {
    useUiStore.getState().setSort('latency');
    useUiStore.getState().setFilters({ status: 'problem', search: 'abc' });
    useUiStore.getState().toggleSelected('x');
    const saved = JSON.parse(localStorage.getItem('cirquora.ui')!).state;
    expect(saved.sort.key).toBe('latency');
    expect(saved.filters).toMatchObject({ status: 'problem', search: 'abc' });
    expect(saved.selected).toBeUndefined();
    useUiStore.getState().clearFilters();
    useUiStore.getState().clearSelection();
  });
});

describe('first run', () => {
  it('maps engine bootstrap and geoip download to progress steps', () => {
    const steps = firstRunSteps({ state: 'bootstrapping', percent: 55, note: 'x' }, geo({ state: 'downloading' }), t);
    expect(steps.map((s) => [s.id, s.tone, s.progress])).toEqual([['engine', 'busy', true], ['geoip', 'busy', true]]);
    expect(steps[0]?.percent).toBe(55);
    expect(firstRunSteps({ state: 'ready' }, geo({ state: 'ready' }), t).map((s) => s.tone)).toEqual(['ok']);
    expect(firstRunSteps({ state: 'failed', reason: 'boom' }, undefined, t)[0]).toMatchObject({ tone: 'error' });
    expect(firstRunSteps({ state: 'ready' }, geo({ state: 'error' }), t)[1]).toMatchObject({ tone: 'error', progress: false });
  });
  it('renders progress, a prominent create-pool button, the copy-ready address and honest unique-exit text', async () => {
    geoipMock.data = geo({ state: 'downloading' });
    const onPool = vi.fn();
    wrap(<FirstRun onCreatePool={onPool} onCreateOne={() => undefined} />);
    expect(screen.getAllByRole('progressbar')).toHaveLength(2);
    expect(screen.getByText(/Bootstrapping 40%/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Create a pool of 10' }));
    expect(onPool).toHaveBeenCalled();
    expect(screen.getByText('socks5://127.0.0.1:9050')).toBeInTheDocument();
    expect(screen.getByText(/Tor does not promise distinct exits/)).toBeInTheDocument();
  });
  it('is fully translated to Russian', async () => {
    await i18n.changeLanguage('ru');
    geoipMock.data = undefined;
    engineMock.state = { state: 'ready' };
    wrap(<FirstRun onCreatePool={() => undefined} onCreateOne={() => undefined} />);
    expect(screen.getByRole('button', { name: 'Создать пул из 10' })).toBeInTheDocument();
    expect(screen.queryByRole('progressbar')).toBeNull();
    engineMock.state = { state: 'bootstrapping', percent: 40, note: '' };
  });
});

describe('export dialog and how-to strip', () => {
  beforeEach(() => {
    useProxyStore.setState({ configs: { a: cfg('1', { listen_port: 9060 }), b: cfg('2', { listen_port: 9050 }) }, order: ['a', 'b'], statuses: { a: st('a'), b: st('b') }, loaded: true } as never);
  });
  it('apps tab lists every snippet with its own copy button', async () => {
    wrap(<PoolExportDialog ids={['a', 'b']} onClose={() => undefined} />);
    await userEvent.click(screen.getByRole('radio', { name: 'For apps' }));
    for (const name of ['curl', 'Python requests', 'Node.js', 'Firefox', 'Chrome / Edge', 'proxychains']) {
      expect(screen.getByRole('button', { name: `Copy ${name}` })).toBeInTheDocument();
    }
    expect(screen.getByText(/127\.0\.0\.1:9050 \(Proxy 2\)/)).toBeInTheDocument();
  });
  it('how-to strip shows the lowest-port address and can be dismissed for good', async () => {
    const onExport = vi.fn();
    const { unmount } = wrap(<HowToStrip onExport={onExport} />);
    expect(screen.getByText('socks5://127.0.0.1:9050')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Export for apps…' }));
    expect(onExport).toHaveBeenCalled();
    await userEvent.click(screen.getByRole('button', { name: 'Hide this tip' }));
    expect(screen.queryByText('socks5://127.0.0.1:9050')).toBeNull();
    unmount();
    wrap(<HowToStrip onExport={onExport} />);
    expect(screen.queryByText('socks5://127.0.0.1:9050')).toBeNull();
  });
});

describe('row highlighting and tooltips', () => {
  it('marks a running row whose exit IP is shared and gives truncatable cells a title', () => {
    const c = cfg('1', { name: 'A very long proxy name' });
    useProxyStore.setState({ statuses: { '1': st('1', { exit_unique: false, exit: { ip: '203.0.113.9', country: 'DE' } }) } } as never);
    const handlers = new Proxy({}, { get: () => () => undefined }) as never;
    const { container } = wrap(
      <ProxyRowView row={{ id: '1', config: c }} index={0} top={0} height={36} selected={false} active={false} multi={false} columns={['name', 'country', 'endpoint', 'exit_ip', 'latency']} template="repeat(5,1fr)" minWidth={600} groupName="" lang="en" handlers={handlers} />,
    );
    expect(container.querySelector('[data-dup]')).not.toBeNull();
    const row = within(container.querySelector('[role="row"]') as HTMLElement);
    expect(row.getByTitle('A very long proxy name')).toBeInTheDocument();
    expect(row.getByTitle('203.0.113.9')).toBeInTheDocument();
    expect(row.getByTitle('127.0.0.1:9001')).toBeInTheDocument();
    expect(row.getByTitle('DE · Germany')).toBeInTheDocument();
    expect(row.getByTitle('100 ms')).toBeInTheDocument();
  });
  it('does not highlight unique rows', () => {
    useProxyStore.setState({ statuses: { '1': st('1', { exit_unique: true }) } } as never);
    const handlers = new Proxy({}, { get: () => () => undefined }) as never;
    const { container } = wrap(
      <ProxyRowView row={{ id: '1', config: cfg('1') }} index={0} top={0} height={36} selected={false} active={false} multi={false} columns={['name']} template="1fr" minWidth={200} groupName="" lang="en" handlers={handlers} />,
    );
    expect(container.querySelector('[data-dup]')).toBeNull();
  });
});

describe('primitive states', () => {
  it('Button disabled/loading are inert and busy; IconButton exposes pressed; Toggle disabled', async () => {
    const onClick = vi.fn();
    render(
      <TooltipProvider>
        <Button disabled onClick={onClick}>Off</Button>
        <Button loading onClick={onClick}>Busy</Button>
        <IconButton label="Pin" pressed icon={<span />} />
        <Toggle label="T" checked disabled onChange={onClick} />
      </TooltipProvider>,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Off' }));
    await userEvent.click(screen.getByRole('button', { name: 'Busy' }));
    await userEvent.click(screen.getByRole('switch'));
    expect(onClick).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Busy' })).toHaveAttribute('aria-busy', 'true');
    expect(screen.getByRole('button', { name: 'Pin' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByRole('button', { name: 'Off' }).className).toMatch(/active:bg-pressed/);
  });
  it('Progress clamps and goes indeterminate', () => {
    const { rerender } = render(<Progress value={140} label="p" />);
    expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '100');
    rerender(<Progress label="p" />);
    expect(screen.getByRole('progressbar')).not.toHaveAttribute('aria-valuenow');
  });
});
