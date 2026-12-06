export type TransferMode = "copy" | "sync" | "move";

export interface TransferJob {
  id: string;
  name: string;
  sourceRemote: string;
  sourcePath: string;
  destRemote: string;
  destPath: string;
  mode: TransferMode;
  scheduleCron: string;
  enabled: boolean;
  transfers: number;
  checkers: number;
  bwLimit: string;
  backupDir: string;
  zipBeforeUpload: boolean;
  lastRunAt: string | null;
  nextRunAt: string | null;
  lastStatus: string;
  lastError: string | null;
  consecutiveFailures: number;
  createdAt: string;
}

export interface CreateJobInput {
  name: string;
  sourceRemote: string;
  sourcePath: string;
  destRemote: string;
  destPath: string;
  mode: TransferMode;
  scheduleCron: string;
  enabled: boolean;
  transfers?: number;
  checkers?: number;
  bwLimit?: string;
  backupDir?: string;
  zipBeforeUpload?: boolean;
}

export interface SessionHealth {
  status: "healthy" | "refreshing" | "auth_required" | "offline" | "unknown";
  lastChecked: string | null;
  message: string | null;
  usedBytes: number | null;
  totalBytes: number | null;
}

export interface ServiceRemote {
  name: string;
  providerType: string;
  health: SessionHealth;
}

export interface CreateRemoteInput {
  name: string;
  providerType: string;
  parameters: Record<string, string>;
}

export interface TransferRun {
  id: string;
  jobId: string;
  jobName: string;
  mode: string;
  sourceLabel: string;
  destLabel: string;
  status: string;
  bytesTransferred: number;
  filesTransferred: number;
  avgSpeedBps: number;
  peakSpeedBps: number;
  durationMs: number;
  errorMessage: string | null;
  startedAt: string;
  finishedAt: string | null;
}

export interface ActiveTransferItem {
  name: string;
  size: number;
  bytes: number;
  percentage: number;
  speed: number;
  eta: number | null;
  group: string | null;
}

export interface LiveStats {
  daemonOnline: boolean;
  speedBps: number;
  bytesTransferred: number;
  totalBytes: number;
  transfersDone: number;
  errors: number;
  etaSeconds: number | null;
  activeJobIds: string[];
  activeTransfers: ActiveTransferItem[];
}

export interface DailyStat {
  date: string;
  bytesTransferred: number;
  filesTransferred: number;
  runsCount: number;
  successCount: number;
}

export interface ServiceStat {
  service: string;
  bytesTransferred: number;
  runsCount: number;
}

export interface AnalyticsSummary {
  totalBytesAllTime: number;
  totalBytes30d: number;
  totalBytesToday: number;
  totalFilesAllTime: number;
  totalRuns: number;
  successRate: number;
  avgSpeedBps: number;
  peakSpeedBps: number;
  daily: DailyStat[];
  byService: ServiceStat[];
}

export interface AppSettings {
  theme: "system" | "light" | "dark";
  language: "en" | "ar" | "es";
  runInBackground: boolean;
  autostart: boolean;
  maxConcurrentJobs: number;
  defaultTransfers: number;
  defaultCheckers: number;
  globalBwLimit: string;
  sessionKeepaliveMins: number;
  notificationsEnabled: boolean;
  oauthBrokerUrl: string;
  pauseOnMetered: boolean;
  autoUpdate: boolean;
  maxRetries: number;
  retryDelaySecs: number;
}

export interface PluginManifest {
  id: string;
  name: string;
  version: string;
  description: string;
  author: string | null;
  hooks: string[];
  enabled: boolean;
  entry: string | null;
  webhookUrl?: string | null;
  settings?: Record<string, string>;
}

export interface DryRunResult {
  filesToTransfer: number;
  bytesToTransfer: number;
  notices: string[];
}

export interface IntegrityResult {
  ok: boolean;
  differences: number;
  checkedFiles: number;
  summary: string;
}

export interface PairingExport {
  payload: string;
  qrSvg: string;
  remoteCount: number;
}

export interface CreateCryptInput {
  name: string;
  baseRemote: string;
  basePath: string;
  password: string;
  salt?: string;
  filenameEncryption: "standard" | "obfuscate" | "off";
}

export interface PkceOAuthInput {
  providerType: string;
  clientId?: string;
  clientSecret?: string;
  brokerUrl?: string;
  hostname?: string;
}

export interface CatalogPlugin {
  id: string;
  name: string;
  version: string;
  description: string;
  category: string;
  hooks: string[];
  installed: boolean;
  enabled: boolean;
  settings?: Record<string, string>;
}

export interface UpdateInfo {
  hasUpdate: boolean;
  currentVersion: string;
  latestVersion: string;
  releaseUrl: string;
  downloadUrl: string | null;
  releaseNotes: string;
}

export interface UpdateProgress {
  stage:
    | "idle"
    | "checking"
    | "available"
    | "downloading"
    | "waiting_for_jobs"
    | "ready_to_install"
    | "installing"
    | "restarting"
    | "up_to_date"
    | "error";
  currentVersion: string;
  latestVersion: string | null;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  message: string | null;
  releaseUrl: string | null;
  downloadUrl: string | null;
  releaseNotes: string | null;
}

export interface DaemonStatus {
  online: boolean;
  appVersion: string;
  rcloneVersion: string | null;
  configPath: string;
  uptimeSeconds: number;
  restartCount: number;
  platform: string;
}

export interface LocalEntry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
}

export interface LocalDirListing {
  currentPath: string;
  parentPath: string | null;
  roots: LocalEntry[];
  entries: LocalEntry[];
}

export interface RemoteEntry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  modTime: string | null;
}

export interface NearbyDevice {
  ip: string;
  port: number;
  deviceName: string;
  platform: string;
  remoteCount: number;
}

export interface NearbyShareInfo {
  deviceName: string;
  platform: string;
  localIp: string;
  port: number;
  remoteCount: number;
}

export interface TaskProgress {
  taskId: string;
  jobId: string | null;
  title: string;
  detail: string;
  percent: number | null;
  active: boolean;
}

export interface PeerDeviceStats {
  ip: string;
  port: number;
  deviceName: string;
  platform: string;
  appVersion: string;
  daemonOnline: boolean;
  speedBps: number;
  activeJobs: number;
  totalBytesToday: number;
  totalBytes30d: number;
  totalRuns: number;
  successRate: number;
}

export interface FullSyncResult {
  servicesImported: number;
  pluginsImported: number;
  settingsSynced: boolean;
}

export interface JobPreflightEvent {
  jobId: string;
  jobName: string;
  status: "starting" | "up_to_date" | "insufficient_space";
  filesToTransfer: number;
  bytesToTransfer: number;
  deletes: number;
  freeBytes: number | null;
}
