import { createPlatformAdapter, type ActionSpec } from '@ait/ait-sdk';
import { invoke } from '@tauri-apps/api/core';

export const productIds = ['ait-pulse-control', 'ait-pulse-server', 'ait-pulse-board'] as const;
export type ProductId = typeof productIds[number];
export type AppStatus = 'planned' | 'registered' | 'missing' | 'changed' | 'unavailable';
export type AppRow = {
  id: ProductId; name: string; category: string; status: AppStatus;
  executable: string | null; version: string | null; favorite: boolean;
};
type Catalog = { rows: AppRow[]; recovered: boolean };
type Selection = { id: ProductId };
const handoffStatuses = ['opened','com_unavailable','item_unavailable','shell_rejected'] as const;
export type VerifiedLocation = {
  executable: string; folder: string; status: typeof handoffStatuses[number]; hresult: number | null;
};
type Enroll = Selection & { version: string | null };
type Favorite = Selection & { favorite: boolean };
export type LaunchObservation = {
  id: ProductId;
  observationId: number;
  pid: number;
  status: 'running' | 'exited' | 'observation_unavailable';
  exitCode: number | null;
};
type RuntimeFile = {
  name: string; status: 'available' | 'missing' | 'incompatible_architecture' | 'indeterminate';
  architecture: string | null; version: string | null;
};
export type Diagnostics = {
  webview2: { status: string; version?: string; binaryArchitecture?: string | null };
  processArchitecture: string;
  nativeWindowsArchitecture: string;
  vcSystemFiles: RuntimeFile[];
};
const windowActions = ["state", "drag", "minimize", "toggle_maximize", "close"] as const;
export type WindowAction = typeof windowActions[number];
type WindowRequest = {action: WindowAction};
type Actions = {
  control_window: ActionSpec<WindowRequest, boolean>;
  runtime_diagnostics: ActionSpec<undefined, Diagnostics>;
  catalog_snapshot: ActionSpec<undefined, Catalog>;
  take_tray_selection: ActionSpec<undefined, ProductId | null>;
  select_application: ActionSpec<Enroll, AppRow | null>;
  favorite_application: ActionSpec<Favorite, AppRow>;
  forget_application: ActionSpec<Selection, AppRow | null>;
  launch_application: ActionSpec<Selection, LaunchObservation | null>;
  launch_observations: ActionSpec<undefined, LaunchObservation[]>;
  reveal_location: ActionSpec<Selection, VerifiedLocation>;
};
const object = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const product = (value: unknown): value is ProductId =>
  typeof value === 'string' && productIds.some(id => id === value);
const nullableString = (value: unknown): value is string | null => value === null || typeof value === 'string';
const selection = (value: unknown): value is Selection => object(value) && product(value.id);
const row = (value: unknown): value is AppRow => object(value) && product(value.id)
  && typeof value.name === 'string' && typeof value.category === 'string' && typeof value.favorite === 'boolean'
  && ['planned', 'registered', 'missing', 'changed', 'unavailable'].some(status => status === value.status)
  && nullableString(value.version) && nullableString(value.executable);
const rowOrCancelled = (value: unknown): value is AppRow | null => value === null || row(value);
const u32 = (value: unknown): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value > 0 && value <= 0xffff_ffff;
const launchObservation = (value: unknown): value is LaunchObservation =>
  object(value) && product(value.id) && u32(value.pid) && u32(value.observationId)
  && (value.status === 'exited'
    ? value.exitCode === null || (typeof value.exitCode === 'number' && Number.isInteger(value.exitCode))
    : (value.status === 'running' || value.status === 'observation_unavailable') && value.exitCode === null);
export const native = '__TAURI_INTERNALS__' in window;
export const platform = createPlatformAdapter<Actions, 'local-catalog'>({
  runtime: native ? 'native' : 'web',
  capabilities: native ? ['local-catalog'] : [],
  rules: {
    control_window: {
      capability: 'local-catalog',
      validateInput: (value): value is WindowRequest => object(value)
        && windowActions.some(action => action === value.action),
      validateOutput: (value): value is boolean => typeof value === 'boolean',
    },
    runtime_diagnostics: {
      capability: 'local-catalog',
      validateInput: (value): value is undefined => value === undefined,
      validateOutput: (value): value is Diagnostics => object(value) && object(value.webview2)
        && typeof value.webview2.status === 'string'
        && (!('version' in value.webview2) || typeof value.webview2.version === 'string')
        && (!('binaryArchitecture' in value.webview2) || nullableString(value.webview2.binaryArchitecture))
        && typeof value.processArchitecture === 'string' && typeof value.nativeWindowsArchitecture === 'string'
        && Array.isArray(value.vcSystemFiles) && value.vcSystemFiles.length === 3
        && value.vcSystemFiles.every(file => object(file) && typeof file.name === 'string'
          && ['available','missing','incompatible_architecture','indeterminate'].some(s => s === file.status)
          && nullableString(file.architecture) && nullableString(file.version)),
    },
    catalog_snapshot: {
      capability: 'local-catalog',
      validateInput: (value): value is undefined => value === undefined,
      validateOutput: (value): value is Catalog => object(value) && typeof value.recovered === 'boolean'
        && Array.isArray(value.rows) && value.rows.every(row),
    },
    take_tray_selection: {
      capability: 'local-catalog',
      validateInput: (value): value is undefined => value === undefined,
      validateOutput: (value): value is ProductId | null => value === null || product(value),
    },
    select_application: {
      capability: 'local-catalog',
      validateInput: (value): value is Enroll => object(value) && product(value.id) && nullableString(value.version)
        && (value.version === null || value.version.length <= 64),
      validateOutput: rowOrCancelled,
    },
    favorite_application: {
      capability: 'local-catalog',
      validateInput: (value): value is Favorite => object(value) && product(value.id) && typeof value.favorite === 'boolean',
      validateOutput: row,
    },
    forget_application: { capability: 'local-catalog', validateInput: selection, validateOutput: rowOrCancelled },
    launch_application: {
      capability: 'local-catalog',
      validateInput: (value): value is Selection => selection(value) && Object.keys(value).length === 1,
      validateOutput: (value): value is LaunchObservation | null => value === null || launchObservation(value),
    },
    launch_observations: {
      capability: 'local-catalog',
      validateInput: (value): value is undefined => value === undefined,
      validateOutput: (value): value is LaunchObservation[] => Array.isArray(value) && value.every(launchObservation),
    },
    reveal_location: {
      capability: 'local-catalog',
      validateInput: selection,
      validateOutput: (value): value is VerifiedLocation => object(value)
        && typeof value.executable === 'string' && typeof value.folder === 'string'
        && handoffStatuses.some(status => status === value.status)
        && (value.hresult === null || (typeof value.hresult === 'number' && Number.isInteger(value.hresult)
          && value.hresult >= 0 && value.hresult <= 0xffff_ffff)),
    },
  },
  async transport(action, payload) {
    try {
      return {ok:true, value:await invoke(action, payload)};
    } catch (error) {
      if (error === 'invalid' || error === 'forbidden' || error === 'cancelled') return {ok:false, code:error};
      return {ok:false, code:'unavailable'};
    }
  },
});
