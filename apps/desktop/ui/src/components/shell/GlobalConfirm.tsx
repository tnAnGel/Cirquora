import { useState } from 'react';
import { ConfirmDialog } from '@/components/ui';
import { useConfirmStore } from '@/store/confirmStore';

export function GlobalConfirm() {
  const req = useConfirmStore((s) => s.req);
  const close = useConfirmStore((s) => s.close);
  const [busy, setBusy] = useState(false);
  return (
    <ConfirmDialog
      open={!!req}
      onOpenChange={(o) => !o && !busy && close()}
      title={req?.title ?? ''}
      body={req?.body}
      confirmLabel={req?.confirmLabel ?? ''}
      destructive={req?.destructive}
      busy={busy}
      onConfirm={async () => {
        setBusy(true);
        try {
          await req?.run();
        } finally {
          setBusy(false);
          close();
        }
      }}
    />
  );
}
