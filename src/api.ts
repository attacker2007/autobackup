import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AnalyticsSummary,
  AppSettings,
  CreateJobInput,
  CreateRemoteInput,
  DaemonStatus,
  LiveStats,
  PluginManifest,
  ServiceRemote,
  SessionHealth,
  TransferJob,
  TransferRun,
} from "./types";

export const api = {
  // Daemon & Live Stats
  getDaemonStatus: () => invoke<DaemonStatus>("get_daemon_status"),
  restartDaemon: () => invoke<DaemonStatus>("restart_daemon"),
  getLiveStats: () => invoke<LiveStats>("get_live_stats"),
  onLiveStats: (cb: (stats: LiveStats) => void): Promise<UnlistenFn> =>
    listen<LiveStats>("stats:live", (event) => cb(event.payload)),

  // Jobs
  listJobs: () => invoke<TransferJob[]>("list_jobs"),
  createJob: (input: CreateJobInput) => invoke<TransferJob>("create_job", { input }),
  updateJob: (id: string, input: CreateJobInput) =>
    invoke<TransferJob>("update_job", { id, input }),
  toggleJob: (id: string, enabled: boolean) => invoke<void>("toggle_job", { id, enabled }),
  deleteJob: (id: string) => invoke<void>("delete_job", { id }),
  runJobNow: (id: string) => invoke<string>("run_job_now", { id }),
  stopJobNow: (id: string) => invoke<void>("stop_job_now", { id }),

  // Services & Sessions
  listServices: () => invoke<ServiceRemote[]>("list_services"),
  createService: (input: CreateRemoteInput) => invoke<void>("create_service", { input }),
  deleteService: (name: string) => invoke<void>("delete_service", { name }),
  checkServiceSession: (name: string) =>
    invoke<SessionHealth>("check_service_session", { name }),
  refreshAllSessions: () => invoke<ServiceRemote[]>("refresh_all_sessions"),
  authorizeServiceOAuth: (providerType: string) =>
    invoke<string>("authorize_service_oauth", { providerType }),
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
  getPluginsDir: () => invoke<string>("get_plugins_dir"),

  // Native File/Folder Picker
  pickFolder: async (): Promise<string | null> => {
    const res = await open({ directory: true, multiple: false });
    return typeof res === "string" ? res : null;
  },
  pickConfFile: async (): Promise<string | null> => {
    const res = await open({
      multiple: false,
      filters: [{ name: "Rclone Config", extensions: ["conf", "ini", "txt"] }],
    });
    return typeof res === "string" ? res : null;
  },
};
