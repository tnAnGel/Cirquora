import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { GroupConfig, ProxyConfig } from '@/api/types';
import { useUpdateProxies, useUpsertGroup } from '@/api/hooks';
import { Button, Dialog, Field, Input, SearchInput } from '@/components/ui';
import { toast } from '@/store/toastStore';
import { assignToGroup, groupNameTaken } from '@/lib/groups';
import { validateName } from '@/lib/validation';
import { formatEndpoint } from '@/lib/format';

/** Create (editing = null) or rename a group. */
export function GroupNameDialog({
  editing,
  groups,
  onClose,
  onDone,
}: {
  editing: GroupConfig | null;
  groups: GroupConfig[];
  onClose: () => void;
  onDone: (g: GroupConfig) => void;
}) {
  const { t } = useTranslation();
  const upsert = useUpsertGroup();
  const [name, setName] = useState(editing?.name ?? '');
  const [touched, setTouched] = useState(false);
  const [serverError, setServerError] = useState<string | null>(null);

  const err = validateName(name) ?? (groupNameTaken(name, groups, editing?.id) ? 'groupNameTaken' : null);
  const shown = touched && err ? t(`validation.${err}`) : null;

  const submit = async () => {
    setTouched(true);
    if (err) return;
    const group: GroupConfig = editing ? { ...editing, name: name.trim() } : { id: crypto.randomUUID(), name: name.trim(), defaults: {} };
    try {
      const saved = await upsert.mutateAsync(group);
      toast.success(editing ? t('groups.renamed') : t('groups.created'));
      onDone(saved ?? group);
    } catch (e) {
      setServerError((e as { message?: string }).message ?? t('states.errorTitle'));
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={editing ? t('groups.renameTitle') : t('groups.newTitle')}
      width="sm"
      footer={
        <>
          <Button onClick={onClose}>{t('common.cancel')}</Button>
          <Button variant="primary" loading={upsert.isPending} onClick={() => void submit()}>
            {editing ? t('common.save') : t('common.create')}
          </Button>
        </>
      }
    >
      <form
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
        className="flex flex-col gap-3"
      >
        {serverError && (
          <div role="alert" className="selectable rounded-md bg-danger-soft px-3 py-2 text-sm text-danger">{serverError}</div>
        )}
        <Field label={t('groups.nameLabel')} error={shown}>
          {(p) => (
            <Input {...p} autoFocus value={name} maxLength={80} placeholder={t('groups.namePlaceholder')} onChange={(e) => setName(e.target.value)} onBlur={() => setTouched(true)} />
          )}
        </Field>
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}

/** Pick endpoints (from other groups or ungrouped) to move into `group`. */
export function AddEndpointsDialog({
  group,
  groups,
  configs,
  onClose,
}: {
  group: GroupConfig;
  groups: GroupConfig[];
  configs: ProxyConfig[];
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const update = useUpdateProxies();
  const [q, setQ] = useState('');
  const [picked, setPicked] = useState<Record<string, true>>({});
  const names = useMemo(() => new Map(groups.map((g) => [g.id, g.name])), [groups]);
  const candidates = useMemo(() => {
    const s = q.trim().toLowerCase();
    return configs
      .filter((c) => c.group !== group.id)
      .filter((c) => !s || c.name.toLowerCase().includes(s) || String(c.listen_port).includes(s))
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
  }, [configs, group.id, q]);
  const ids = Object.keys(picked);

  const submit = async () => {
    const changed = assignToGroup(configs, ids, group.id);
    const res = await update.mutateAsync(changed);
    if (res.failed.length) toast.error(t('groups.assignFailed', { count: res.failed.length }), res.failed[0]!.error.message);
    else toast.success(t('groups.assigned', { count: res.ok, name: group.name }));
    onClose();
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={t('groups.addTitle', { name: group.name })}
      width="md"
      footer={
        <>
          <Button onClick={onClose}>{t('common.cancel')}</Button>
          <Button variant="primary" disabled={ids.length === 0} loading={update.isPending} onClick={() => void submit()}>
            {t('groups.addConfirm', { count: ids.length })}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-2">
        <SearchInput className="max-w-none" value={q} onChange={setQ} placeholder={t('groups.addSearch')} clearLabel={t('common.clear')} />
        {candidates.length === 0 ? (
          <p className="py-6 text-center text-sm text-fg-subtle">{q ? t('proxies.noMatch.title') : t('groups.addNone')}</p>
        ) : (
          <ul aria-label={t('groups.endpoints')} className="max-h-72 divide-y divide-line overflow-y-auto rounded-md border border-line">
            {candidates.map((c) => (
              <li key={c.id}>
                <label className="flex cursor-default items-center gap-2.5 px-2.5 py-1.5 hover:bg-hover">
                  <input
                    type="checkbox"
                    className="cq-check"
                    checked={!!picked[c.id]}
                    onChange={() =>
                      setPicked((p) => {
                        const n = { ...p };
                        if (n[c.id]) delete n[c.id];
                        else n[c.id] = true;
                        return n;
                      })
                    }
                  />
                  <span className="min-w-0 flex-1 truncate">{c.name}</span>
                  <span className="mono text-xs text-fg-subtle">{formatEndpoint(c.listen_ip, c.listen_port)}</span>
                  <span className="w-24 truncate text-right text-xs text-fg-subtle">
                    {c.group ? t('groups.currentlyIn', { group: names.get(c.group) ?? '' }) : t('groups.ungrouped')}
                  </span>
                </label>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Dialog>
  );
}
