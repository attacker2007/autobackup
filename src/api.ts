import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AnalyticsSummary,
  AppSettings,
  CatalogPlugin,
  CreateCryptInput,
  CreateJobInput,
  CreateRemoteInput,
  DaemonStatus,
  DryRunResult,
  FullSyncResult,
  IntegrityResult,
  JobPreflightEvent,
  LiveStats,
  LocalDirListing,
  NearbyDevice,
  NearbyShareInfo,
  PairingExport,
  PeerDeviceStats,
  PkceOAuthInput,
  PluginManifest,
  RemoteEntry,
  ServiceRemote,
  SessionHealth,
  TaskProgress,
  TransferJob,
  TransferRun,
  UpdateInfo,
  UpdateProgress,
} from "./types";

export const api = {
  // Daemon & Live Stats
  getDaemonStatus: () => invoke<DaemonStatus>("get_daemon_status"),
  restartDaemon: () => invoke<DaemonStatus>("restart_daemon"),
  getLiveStats: () => invoke<LiveStats>("get_live_stats"),
  onLiveStats: (cb: (stats: LiveStats) => void): Promise<UnlistenFn> =>
    listen<LiveStats>("stats:live", (event) => cb(event.payload)),
  onJobsUpdated: (cb: () => void): Promise<UnlistenFn> =>
    listen("jobs:updated", () => cb()),
  onServicesUpdated: (cb: () => void): Promise<UnlistenFn> =>
    listen("services:updated", () => cb()),
  onJobPreflight: (cb: (info: JobPreflightEvent) => void): Promise<UnlistenFn> =>
    listen<JobPreflightEvent>("job:preflight", (event) => cb(event.payload)),
  onTaskProgress: (cb: (progress: TaskProgress) => void): Promise<UnlistenFn> =>
    listen<TaskProgress>("task:progress", (event) => cb(event.payload)),
  onUpdateStatus: (cb: (status: UpdateProgress) => void): Promise<UnlistenFn> =>
    listen<UpdateProgress>("update:status", (event) => cb(event.payload)),

  // Jobs
  listJobs: () => invoke<TransferJob[]>("list_jobs"),
  createJob: (input: CreateJobInput) => invoke<TransferJob>("create_job", { input }),
  updateJob: (id: string, input: CreateJobInput) =>
    invoke<TransferJob>("update_job", { id, input }),
  toggleJob: (id: string, enabled: boolean) => invoke<void>("toggle_job", { id, enabled }),
  deleteJob: (id: string) => invoke<void>("delete_job", { id }),
  runJobNow: (id: string) => invoke<string>("run_job_now", { id }),
  stopJobNow: (id: string) => invoke<void>("stop_job_now", { id }),
  previewJob: (id: string) => invoke<DryRunResult>("preview_job", { id }),
  verifyJobIntegrity: (id: string) => invoke<IntegrityResult>("verify_job_integrity", { id }),

  // Services & Sessions
  listServices: () => invoke<ServiceRemote[]>("list_services"),
  createService: (input: CreateRemoteInput) => invoke<void>("create_service", { input }),
  deleteService: (name: string) => invoke<void>("delete_service", { name }),
  renameService: (oldName: string, newName: string) =>
    invoke<void>("rename_service", { oldName, newName }),
  listRemoteEntries: (remote: string, path: string) =>
    invoke<RemoteEntry[]>("list_remote_entries", { remote, path }),
  downloadFromRemote: (
    remote: string,
    remotePath: string,
    isDir: boolean,
    localDest: string
  ) =>
    invoke<string>("download_from_remote", { remote, remotePath, isDir, localDest }),
  checkServiceSession: (name: string) =>
    invoke<SessionHealth>("check_service_session", { name }),
  refreshAllSessions: () => invoke<ServiceRemote[]>("refresh_all_sessions"),
  authorizeServiceOAuth: (providerType: string) =>
    invoke<string>("authorize_service_oauth", { providerType }),
  authorizeServicePkce: (input: PkceOAuthInput) =>
    invoke<string>("authorize_service_pkce", { input }),
  createCryptVault: (input: CreateCryptInput) =>
    invoke<void>("create_crypt_vault", { input }),
  exportPairing: (pin: string, remotes?: string[]) =>
    invoke<PairingExport>("export_pairing", { pin, remotes }),
  importPairing: (payload: string, pin: string) =>
    invoke<number>("import_pairing", { payload, pin }),
  startNearbyShare: (pin: string, remotes?: string[]) =>
    invoke<NearbyShareInfo>("start_nearby_share", { pin, remotes }),
  stopNearbyShare: () => invoke<void>("stop_nearby_share"),
  discoverNearbyDevices: (timeoutMs = 3000) =>
    invoke<NearbyDevice[]>("discover_nearby_devices", { timeoutMs }),
  importFromNearbyDevice: (ip: string, port: number, pin: string) =>
    invoke<number>("import_from_nearby_device", { ip, port, pin }),
  syncFullFromNearbyDevice: (ip: string, port: number, pin: string) =>
    invoke<FullSyncResult>("sync_full_from_nearby_device", { ip, port, pin }),
  sendFileToNearbyDevice: (ip: string, port: number, localPath: string) =>
    invoke<string>("send_file_to_nearby_device", { ip, port, localPath }),
  getNearbyPeerStats: (timeoutMs = 2000) =>
    invoke<PeerDeviceStats[]>("get_nearby_peer_stats", { timeoutMs }),
  updateDevicePowerState: (metered: boolean, batteryPct: number | null, charging: boolean) =>
    invoke<void>("update_device_power_state", { metered, batteryPct, charging }),
  syncServicesPush: (hubRemote: string, passphrase: string) =>
    invoke<number>("sync_services_push", { hubRemote, passphrase }),
  syncServicesPull: (hubRemote: string, passphrase: string) =>
    invoke<number>("sync_services_pull", { hubRemote, passphrase }),
  importRcloneConfig: (path: string) => invoke<number>("import_rclone_config", { path }),

  // Analytics & History
  getAnalytics: (days = 14) => invoke<AnalyticsSummary>("get_analytics", { days }),
  listRuns: (limit = 50) => invoke<TransferRun[]>("list_runs", { limit }),

  // Settings
  getSettings: () => invoke<AppSettings>("get_settings"),
  saveSettings: (settings: AppSettings) => invoke<AppSettings>("save_settings", { settings }),

  // Plugins
  listPlugins: () => invoke<PluginManifest[]>("list_plugins"),
  togglePlugin: (id: string, enabled: boolean) =>
    invoke<PluginManifest>("toggle_plugin", { id, enabled }),
  updatePluginSettings: (id: string, settings: Record<string, string>) =>
    invoke<PluginManifest>("update_plugin_settings", { id, settings }),
  getPluginsDir: () => invoke<string>("get_plugins_dir"),
  createWebhookPlugin: (name: string, webhookUrl: string, hooks: string[]) =>
    invoke<PluginManifest>("create_webhook_plugin", { name, webhookUrl, hooks }),
  testWebhookPlugin: (id: string) => invoke<void>("test_webhook_plugin", { id }),
  deletePlugin: (id: string) => invoke<void>("delete_plugin", { id }),
  listPluginCatalog: () => invoke<CatalogPlugin[]>("list_plugin_catalog"),
  installCatalogPlugin: (id: string) =>
    invoke<PluginManifest>("install_catalog_plugin", { id }),
  installPluginFromUrl: (url: string) =>
    invoke<PluginManifest>("install_plugin_from_url", { url }),
  installPluginFromFile: (path: string) =>
    invoke<PluginManifest>("install_plugin_from_file", { path }),
  checkForUpdates: () => invoke<UpdateInfo>("check_for_updates"),
  getUpdateStatus: () => invoke<UpdateProgress>("get_update_status"),
  installUpdateNow: (force = false) => invoke<void>("install_update_now", { force }),
  getDiagnosticsBundle: () => invoke<string>("get_diagnostics_bundle"),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),

  // Native File/Folder Picker & Cross-Platform Local Browser
  listLocalEntries: (path?: string) =>
    invoke<LocalDirListing>("list_local_entries", { path: path ?? null }),
  pickFolder: async (): Promise<string | null> => {
    const res = await open({ directory: true, multiple: false });
    return typeof res === "string" ? res : null;
  },
  pickFile: async (): Promise<string | null> => {
    const res = await open({ directory: false, multiple: false });
    return typeof res === "string" ? res : null;
  },
  pickConfFile: async (): Promise<string | null> => {
    const res = await open({
      multiple: false,
      filters: [{ name: "Rclone Config", extensions: ["conf", "ini", "txt"] }],
    });
    return typeof res === "string" ? res : null;
  },
  pickPluginJson: async (): Promise<string | null> => {
    const res = await open({
      multiple: false,
      filters: [{ name: "Plugin Manifest", extensions: ["json"] }],
    });
    return typeof res === "string" ? res : null;
  },
};
