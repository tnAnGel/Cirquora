import { Copy, Download } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button, Dialog } from '@/components/ui';
import { copyText, saveTextFile } from '@/lib/download';
import { toast } from '@/store/toastStore';

/** Shows generated text (diagnostics / profile) for review before it is saved or copied. */
export function TextExportDialog({
  title,
  description,
  text,
  fileName,
  mime,
  toolbar,
  onClose,
}: {
  title: string;
  description?: string;
  text: string;
  fileName: string;
  mime?: string;
  /** Optional controls shown above the text (e.g. a format switch). */
  toolbar?: ReactNode;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const copy = async () => (await copyText(text)) ? toast.success(t('common.copied')) : toast.error(t('common.copyFailed'));
  const save = () => {
    if (saveTextFile(fileName, text, mime)) toast.success(t('export.saved', { name: fileName }));
    else toast.error(t('export.saveFailed'));
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={title}
      description={description}
      width="lg"
      footer={
        <>
          <Button onClick={onClose}>{t('common.close')}</Button>
          <Button onClick={() => void copy()}>
            <Copy size={13} aria-hidden /> {t('common.copy')}
          </Button>
          <Button variant="primary" onClick={save}>
            <Download size={13} aria-hidden /> {t('export.saveFile')}
          </Button>
        </>
      }
    >
      {toolbar && <div className="mb-2">{toolbar}</div>}
      <textarea
        readOnly
        aria-label={title}
        value={text}
        spellCheck={false}
        className="mono selectable h-72 w-full resize-none rounded-md border border-control bg-surface-2 p-2.5 text-xs leading-5 whitespace-pre"
      />
      <p className="mt-1.5 text-xs text-fg-subtle">{t('export.fileName', { name: fileName })}</p>
    </Dialog>
  );
}
