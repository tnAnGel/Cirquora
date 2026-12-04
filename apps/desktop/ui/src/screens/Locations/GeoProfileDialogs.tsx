import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { Country, GeoPolicy, GeoProfile, GroupConfig, ProxyConfig } from '@/api/types';
import { useUpdateProxies, useUpsertGeoProfile, useUpsertGroup } from '@/api/hooks';
import { Button, Dialog, Field, Input, Segmented, Select } from '@/components/ui';
import { GeoPolicyEditor } from '@/components/geo/GeoPolicyEditor';
import { toast } from '@/store/toastStore';
import { applyPolicyToConfigs, emptyPolicy, isPolicyEmpty, normalizePolicy, policyEquals, policyOverlap, strictUnsatisfiable, unreachableAllowed, withGroupGeo } from '@/lib/geo';
import { validateName } from '@/lib/validation';
import type { ValidationKey } from '@/lib/validation';


export function validateProfile(name: string, policy: GeoPolicy, profiles: GeoProfile[], exceptId?: string): { name: ValidationKey | null; policy: 'policyEmpty' | 'geoOverlap' | null } {
  const n = validateName(name);
  const taken = profiles.some((p) => p.id !== exceptId && p.name.trim().toLowerCase() === name.trim().toLowerCase());
  return {
    name: n ?? (taken ? 'profileNameTaken' : null),
    policy: policyOverlap(policy).length ? 'geoOverlap' : policy.allow.length === 0 && policy.exclude.length === 0 ? 'policyEmpty' : null,
  };
}

export function ProfileDialog({
  editing,
  initial,
  profiles,
  countries,
  onClose,
}: {
  editing: GeoProfile | null;
  initial?: GeoPolicy;
  profiles: GeoProfile[];
  countries: Country[] | undefined;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const upsert = useUpsertGeoProfile();
  const [name, setName] = useState(editing?.name ?? '');
  const [policy, setPolicy] = useState<GeoPolicy>(editing?.policy ?? initial ?? emptyPolicy());
  const [touched, setTouched] = useState(false);
  const [serverError, setServerError] = useState<string | null>(null);
  const errs = validateProfile(name, policy, profiles, editing?.id);
  const bad = !!errs.name || !!errs.policy;

  const submit = async () => {
    setTouched(true);
    if (bad) return;
    const profile: GeoProfile = { id: editing?.id ?? crypto.randomUUID(), name: name.trim(), policy: normalizePolicy(policy) ?? emptyPolicy() };
    try {
      await upsert.mutateAsync(profile);
      toast.success(editing ? t('locations.profiles.saved') : t('locations.profiles.created'));
      onClose();
    } catch (e) {
      setServerError((e as { message?: string }).message ?? t('states.errorTitle'));
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={editing ? t('locations.profiles.editTitle') : t('locations.profiles.newTitle')}
      width="md"
      footer={
        <>
          <Button onClick={onClose}>{t('common.cancel')}</Button>
          <Button variant="primary" loading={upsert.isPending} onClick={() => void submit()}>{editing ? t('common.save') : t('common.create')}</Button>
        </>
      }
    >
      <form noValidate className="flex flex-col gap-3.5" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
        {serverError && <div role="alert" className="selectable rounded-md bg-danger-soft px-3 py-2 text-sm text-danger">{serverError}</div>}
        <Field label={t('locations.profiles.name')} error={touched && errs.name ? t(`validation.${errs.name}`) : null}>
          {(p) => <Input {...p} autoFocus value={name} maxLength={80} placeholder={t('locations.profiles.namePlaceholder')} onChange={(e) => setName(e.target.value)} />}
        </Field>
        <GeoPolicyEditor idPrefix="profile" value={policy} onChange={setPolicy} countries={countries} />
        {touched && errs.policy === 'policyEmpty' && <p role="alert" className="text-xs text-danger">{t('validation.policyEmpty')}</p>}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}

type Target = 'selected' | 'group';

export function ApplyDialog({
  profile,
  groups,
  configs,
  selectedIds,
  countries,
  onClose,
}: {
  profile: GeoProfile;
  groups: GroupConfig[];
  configs: ProxyConfig[];
  selectedIds: string[];
  countries: Country[] | undefined;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const updateProxies = useUpdateProxies();
  const upsertGroup = useUpsertGroup();
  const [target, setTarget] = useState<Target>(selectedIds.length > 0 || groups.length === 0 ? 'selected' : 'group');
  const [groupId, setGroupId] = useState(groups[0]?.id ?? '');

  const policy = profile.policy;
  const changed = useMemo(() => applyPolicyToConfigs(configs, selectedIds, policy), [configs, selectedIds, policy]);
  const group = groups.find((g) => g.id === groupId);
  const groupMembers = configs.filter((c) => c.group === groupId);
  const overridingMembers = groupMembers.filter((c) => c.overrides.geo).length;
  const unchanged = target === 'group' ? !!group && policyEquals(group.defaults.geo, policy) : changed.length === 0;
  const canApply = target === 'selected' ? selectedIds.length > 0 && !unchanged : !!group && !unchanged;
  const blocked = strictUnsatisfiable(policy, countries);
  const unreachable = unreachableAllowed(policy, countries);
  const busy = updateProxies.isPending || upsertGroup.isPending;

  const apply = async () => {
    try {
      if (target === 'selected') {
        const res = await updateProxies.mutateAsync(changed);
        if (res.failed.length) toast.error(t('locations.apply.partial', { ok: res.ok, failed: res.failed.length }), res.failed[0]!.error.message);
        else toast.success(t('locations.apply.doneProxies', { count: res.ok, name: profile.name }));
      } else if (group) {
        await upsertGroup.mutateAsync(withGroupGeo(group, policy));
        toast.success(t('locations.apply.doneGroup', { group: group.name, name: profile.name }));
      }
      onClose();
    } catch (e) {
      toast.error(t('locations.apply.failed'), (e as { message?: string }).message);
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={t('locations.apply.title', { name: profile.name })}
      width="sm"
      footer={
        <>
          <Button onClick={onClose}>{t('common.cancel')}</Button>
          <Button variant="primary" disabled={!canApply} loading={busy} onClick={() => void apply()}>{t('locations.apply.confirm')}</Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <Segmented
          label={t('locations.apply.target')}
          value={target}
          onChange={setTarget}
          options={[
            { value: 'selected', label: t('locations.apply.selected', { count: selectedIds.length }) },
            { value: 'group', label: t('locations.apply.group') },
          ]}
        />
        {target === 'selected' ? (
          selectedIds.length === 0 ? (
            <p className="text-sm text-fg-muted">{t('locations.apply.noSelection')}</p>
          ) : (
            <p className="text-sm text-fg-muted">{unchanged ? t('locations.apply.alreadyProxies') : t('locations.apply.willSetProxies', { count: changed.length, total: selectedIds.length })}</p>
          )
        ) : groups.length === 0 ? (
          <p className="text-sm text-fg-muted">{t('locations.apply.noGroups')}</p>
        ) : (
          <>
            <Field label={t('locations.apply.groupLabel')}>
              {(p) => <Select id={p.id} label={t('locations.apply.groupLabel')} className="w-full" value={groupId} onChange={setGroupId} options={groups.map((g) => ({ value: g.id, label: g.name, text: g.name }))} />}
            </Field>
            <p className="text-sm text-fg-muted">{unchanged ? t('locations.apply.alreadyGroup') : t('locations.apply.willSetGroup', { count: groupMembers.length })}</p>
            {overridingMembers > 0 && <p className="text-xs text-fg-subtle">{t('locations.apply.keepOverrides', { count: overridingMembers })}</p>}
          </>
        )}
        {blocked ? (
          <p role="alert" className="rounded-md bg-danger-soft px-2.5 py-2 text-sm text-danger">{t('geo.strictBlocked')}</p>
        ) : unreachable.length > 0 && !isPolicyEmpty(policy) ? (
          <p className="rounded-md bg-warn-soft px-2.5 py-2 text-sm">{t('geo.someUnreachable', { list: unreachable.join(', ') })}</p>
        ) : null}
      </div>
    </Dialog>
  );
}
