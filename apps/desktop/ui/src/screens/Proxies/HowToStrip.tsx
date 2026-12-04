import { useState } from 'react';
import { Copy, FileText, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button, IconButton } from '@/components/ui';
import { copyText } from '@/lib/download';
import { poolLine, primaryEndpoint } from '@/lib/pool';
import { toast } from '@/store/toastStore';
import { useProxyStore } from '@/store/proxyStore';

const KEY = 'cirquora.howto.dismissed';
const read = () => {
  try {
    return localStorage.getItem(KEY) === '1';
  } catch {
    return false;
  }
};

/** One-line tip under the table for new users: the copy-ready address of the first endpoint and the export shortcut. */
export function HowToStrip({ onExport }: { onExport: () => void }) {
  const { t } = useTranslation();
  const [hidden, setHidden] = useState(read);
  const configs = useProxyStore((s) => s.configs);
  const first = primaryEndpoint(Object.values(configs));
  if (hidden || !first) return null;
  const addr = poolLine(first, 'url');
  const dismiss = () => {
    setHidden(true);
    try {
      localStorage.setItem(KEY, '1');
    } catch {
      /* not persisted */
    }
  };
  const copy = async () => ((await copyText(addr)) ? toast.success(t('common.copied')) : toast.error(t('common.copyFailed')));
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-t border-line bg-accent-soft px-3 py-1.5 text-sm">
      <span className="text-fg-muted">{t('proxies.howto.title')}:</span>
      <code className="mono selectable text-fg">{addr}</code>
      <Button size="sm" variant="ghost" className="!text-fg" aria-label={t('proxies.howto.copy')} onClick={() => void copy()}>
        <Copy size={12} aria-hidden /> {t('common.copy')}
      </Button>
      <Button size="sm" variant="ghost" className="!text-fg" onClick={onExport}>
        <FileText size={12} aria-hidden /> {t('proxies.howto.export')}
      </Button>
      <IconButton size="sm" className="ml-auto" label={t('proxies.howto.dismiss')} icon={<X size={13} />} onClick={dismiss} />
    </div>
  );
}
