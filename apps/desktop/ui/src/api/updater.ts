import { call, subscribe } from './transport';

/**
 * Signed auto-update (see docs/updater.md). The webview has no updater-plugin permission: it only
 * calls these four app commands. Installing is always an explicit user action: show `UpdateInfo`
 * (version + notes), then call `installUpdate(info.version)`; the shell downloads, verifies, backs
 * up the database, installs and restarts the app.
 *
 * Wired in Settings -> About -> Updates (`screens/Settings/UpdatesBlock.tsx`): "Check now", the auto-check
 * toggle, the channel select and live `onUpdateEvent` states. Errors with code `update_unavailable` mean this
 * build has no signing key (dev builds / placeholder pubkey): the block shows a note and disables the controls.
 */

export type UpdateChannel = 'stable' | 'beta';

export interface UpdatePrefs {
  /** Check on start and every 24 h (default true). Never installs by itself. */
  auto_check: boolean;
  channel: UpdateChannel;
}

export interface UpdateInfo {
  version: string;
  current_version: string;
  notes: string | null;
  /** RFC 3339 or null. */
  date: string | null;
}

/** Payload of the `cirquora://update` event. */
export type UpdateEvent =
  | { state: 'checking' }
  | { state: 'none' }
  | { state: 'available'; info: UpdateInfo }
  | { state: 'downloading'; received: number; total: number | null }
  | { state: 'installing' }
  | { state: 'error'; message: string };

export const UPDATE_EVENT = 'cirquora://update';

export const updater = {
  /** `null` = up to date. */
  checkForUpdate: () => call<UpdateInfo | null>('check_for_update'),
  /** `version` must be the `UpdateInfo.version` the user confirmed. The app restarts on success. */
  installUpdate: (version: string) => call<void>('install_update', { version }),
  getUpdatePrefs: () => call<UpdatePrefs>('get_update_prefs'),
  setUpdatePrefs: (prefs: UpdatePrefs) => call<UpdatePrefs>('set_update_prefs', { prefs }),
};

export const onUpdateEvent = (handler: (e: UpdateEvent) => void) => subscribe<UpdateEvent>(UPDATE_EVENT, handler);
