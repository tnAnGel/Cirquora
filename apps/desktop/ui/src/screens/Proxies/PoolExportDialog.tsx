import { useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import { Copy } from 'lucide-react';
import type { ProxyConfig } from '@/api/types';
import { useTranslation } from 'react-i18next';
import { Button, Dialog, Segmented } from '@/components/ui';
import { TextExportDialog } from '@/components/shared/TextExportDialog';
import { useProxyStore } from '@/store/proxyStore';
import { toast } from '@/store/toastStore';
import { copyText } from '@/lib/download';
import { connectHost, needsAuth, poolText } from '@/lib/pool';
import type { PoolFormat } from '@/lib/pool';
import { SNIPPET_IDS, buildSnippets, primaryEndpoint } from '@/lib/poolSnippets';

type Mode = PoolFormat | 'apps';

/**
 * "Export pool": the local endpoints as plain text for other software (URL list / `host:port`), or copy-ready
 * configuration snippets for common software (curl, Python, Node, browsers, proxychains).
 */
export function PoolExportDialog({ ids, onClose }: { ids: string[]; onClose: () => void }) {
  const { t } = useTranslation();
  const configs = useProxyStore((s) => s.configs);
  const [mode, setMode] = useState<Mode>('url');
  const list = useMemo(() => ids.map((id) => configs[id]).filter((c): c is NonNullable<typeof c> => !!c), [ids, configs]);
  const auth = needsAuth(list);
  const description = auth > 0 ? `${t('pool.desc')} ${t('pool.authNote', { count: auth })}` : t('pool.desc');
  const title = t('pool.title', { count: list.length });
  const toolbar = (
    <Segmented<Mode>
      label={t('pool.format')}
      value={mode}
      onChange={setMode}
      options={[
        { value: 'url', label: t('pool.formatUrl') },
        { value: 'hostport', label: t('pool.formatHostPort') },
        { value: 'apps', label: t('pool.formatApps') },
      ]}
    />
  );

  if (mode === 'apps') return <AppsView title={title} toolbar={toolbar} list={list} onClose={onClose} />;
  return (
    <TextExportDialog
      title={title}
      description={description}
      text={poolText(list, mode)}
      fileName={mode === 'url' ? 'cirquora-pool-urls.txt' : 'cirquora-pool-hostport.txt'}
      mime="text/plain"
      onClose={onClose}
      toolbar={toolbar}
    />
  );
}

function AppsView({ title, toolbar, list, onClose }: { title: string; toolbar: ReactNode; list: ProxyConfig[]; onClose: () => void }) {
  const { t } = useTranslation();
  const primary = primaryEndpoint(list);
  const snippets = primary ? buildSnippets(primary) : null;
  const copy = async (text: string) => ((await copyText(text)) ? toast.success(t('common.copied')) : toast.error(t('common.copyFailed')));
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={title} description={t('pool.desc')} width="lg" footer={<Button onClick={onClose}>{t('common.close')}</Button>}>
      <div className="mb-2">{toolbar}</div>
      {!primary || !snippets ? (
        <p className="text-sm text-fg-muted">{t('pool.appsEmpty')}</p>
      ) : (
        <>
          <p className="mb-2 text-xs text-fg-subtle">
            {t('pool.appsFor', { addr: `${connectHost(primary.listen_ip)}:${primary.listen_port}`, name: primary.name })}
            {primary.auth ? ` ${t('pool.appsAuth')}` : ''}
          </p>
          <ul className="flex max-h-80 flex-col gap-2 overflow-y-auto pr-1">
            {SNIPPET_IDS.map((id) => {
              const name = t(`pool.app.${id}`);
              return (
                <li key={id} className="rounded-md border border-line bg-surface-2">
                  <div className="flex items-center justify-between gap-2 border-b border-line px-2.5 py-1">
                    <span className="text-sm font-medium">{name}</span>
                    <Button size="sm" variant="ghost" aria-label={t('pool.copySnippet', { name })} onClick={() => void copy(snippets[id].text)}>
                      <Copy size={12} aria-hidden /> {t('common.copy')}
                    </Button>
                  </div>
                  <pre className="mono selectable overflow-x-auto px-2.5 py-2 text-xs leading-5 whitespace-pre">{snippets[id].text}</pre>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </Dialog>
  );
}
