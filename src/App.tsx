import { useCallback, useEffect, useMemo, useState } from "react";
import { ArrowLeftRight, BarChart3, Bug, Cloud, Download, Loader2, Settings, ShieldCheck, X } from "lucide-react";
import { api } from "./api";
import { PermissionsModal } from "./components/PermissionsModal";
import { ReportIssueModal } from "./components/ReportIssueModal";
import { I18nProvider, useI18n } from "./i18n";
import type { Locale } from "./i18n/locales";
import type {
  AnalyticsSummary,
  AppSettings,
  CatalogPlugin,
  DaemonStatus,
  LiveStats,
  PluginManifest,
  ServiceRemote,
  TaskProgress,
  TransferJob,
  TransferRun,
  UpdateInfo,
  UpdateProgress,
} from "./types";
import { formatBytes, formatSpeed } from "./utils/format";
import { TransfersView } from "./views/TransfersView";
import { ServicesView } from "./views/ServicesView";
import { AnalyticsView } from "./views/AnalyticsView";
import { SettingsView } from "./views/SettingsView";

type TabId = "transfers" | "services" | "analytics" | "settings";

const DEFAULT_SETTINGS: AppSettings = {
  theme: "system",
  language: "en",
  runInBackground: true,
  autostart: false,
  maxConcurrentJobs: 3,
  defaultTransfers: 8,
  defaultCheckers: 16,
  globalBwLimit: "",
  sessionKeepaliveMins: 30,
  notificationsEnabled: true,
  oauthBrokerUrl: "",
  pauseOnMetered: false,
  autoUpdate: true,
  maxRetries: 2,
  retryDelaySecs: 30,
};

const DEFAULT_LIVE_STATS: LiveStats = {
  daemonOnline: false,
  speedBps: 0,
  bytesTransferred: 0,
  totalBytes: 0,
  transfersDone: 0,
  errors: 0,
  etaSeconds: null,
  activeJobIds: [],
  activeTransfers: [],
};

function applyTheme(theme: AppSettings["theme"]) {
  const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches;
  const resolved = theme === "system" ? (prefersDark ? "dark" : "light") : theme;
  document.documentElement.setAttribute("data-theme", resolved);
}

function AppShell({
  settings,
  onSaveSettings,
}: {
  settings: AppSettings;
  onSaveSettings: (s: AppSettings) => Promise<void>;
}) {
  const { t } = useI18n();
  const [tab, setTab] = useState<TabId>("transfers");
  const [jobs, setJobs] = useState<TransferJob[]>([]);
  const [services, setServices] = useState<ServiceRemote[]>([]);
  const [analytics, setAnalytics] = useState<AnalyticsSummary | null>(null);
  const [runs, setRuns] = useState<TransferRun[]>([]);
  const [daemonStatus, setDaemonStatus] = useState<DaemonStatus | null>(null);
  const [plugins, setPlugins] = useState<PluginManifest[]>([]);
  const [catalog, setCatalog] = useState<CatalogPlugin[]>([]);
  const [pluginsDir, setPluginsDir] = useState("");
  const [liveStats, setLiveStats] = useState<LiveStats>(DEFAULT_LIVE_STATS);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgress | null>(null);
  const [activeTasks, setActiveTasks] = useState<Record<string, TaskProgress>>({});
  const [reportIssueOpen, setReportIssueOpen] = useState(false);
  const [reportIssueError, setReportIssueError] = useState<string | null>(null);
  const [dismissedUpdate, setDismissedUpdate] = useState(false);
  const [permissionsOpen, setPermissionsOpen] = useState<boolean>(() => {
    try {
      return !localStorage.getItem("ab3_perms_seen");
    } catch {
      return false;
    }
  });
  const [loading, setLoading] = useState(false);

  const closePermissions = () => {
    setPermissionsOpen(false);
    try {
      localStorage.setItem("ab3_perms_seen", "1");
    } catch {
      // Ignore storage errors
    }
  };
  const [toast, setToast] = useState<string | null>(null);

  const enabledPlugins = useMemo(
    () => new Set(plugins.filter((p) => p.enabled).map((p) => p.id)),
    [plugins]
  );

  const notify = useCallback((msg: string) => {
    setToast(msg);
    window.setTimeout(() => setToast(null), 3500);
  }, []);

  const refreshCore = useCallback(async () => {
    setLoading(true);
    try {
      const [j, s, d] = await Promise.all([
        api.listJobs(),
        api.listServices().catch(() => []),
        api.getDaemonStatus().catch(() => null),
      ]);
      setJobs(j);
      setServices(s);
      setDaemonStatus(d);
    } finally {
      setLoading(false);
    }
  }, []);

  const refreshAnalytics = useCallback(async () => {
    setLoading(true);
    try {
      const [a, r] = await Promise.all([api.getAnalytics(14), api.listRuns(40)]);
      setAnalytics(a);
      setRuns(r);
    } finally {
      setLoading(false);
    }
  }, []);

  const refreshPlugins = useCallback(async () => {
    try {
      const [p, c, dir] = await Promise.all([
        api.listPlugins(),
        api.listPluginCatalog(),
        api.getPluginsDir(),
      ]);
      setPlugins(p);
      setCatalog(c);
      setPluginsDir(dir);
    } catch {
      // Ignore
    }
  }, []);

  const checkUpdates = useCallback(
    async (silent = false) => {
      try {
        const info = await api.checkForUpdates();
        setUpdateInfo(info);
        if (info.hasUpdate) {
          setDismissedUpdate(false);
        } else if (!silent) {
          notify(`${t.settings.upToDate} (v${info.currentVersion})`);
        }
      } catch {
        // Offline or rate-limited
      }
    },
    [notify, t.settings.upToDate]
  );

  useEffect(() => {
    refreshCore();
    refreshAnalytics();
    refreshPlugins();
    checkUpdates(true);
    api.getLiveStats().then(setLiveStats).catch(() => {});
    api.getUpdateStatus().then(setUpdateProgress).catch(() => {});

    let unlistenStats: (() => void) | undefined;
    let unlistenJobs: (() => void) | undefined;
    let unlistenServices: (() => void) | undefined;
    let unlistenPreflight: (() => void) | undefined;
    let unlistenTaskProgress: (() => void) | undefined;
    let unlistenUpdate: (() => void) | undefined;

    const onReportIssue = (evt: Event) => {
      const detail = (evt as CustomEvent<{ error?: string }>).detail;
      setReportIssueError(detail?.error ?? null);
      setReportIssueOpen(true);
    };
    window.addEventListener("autobackup:report-issue", onReportIssue);

    api
      .onLiveStats((stats) => {
        setLiveStats(stats);
      })
      .then((fn) => {
        unlistenStats = fn;
      })
      .catch(() => {});

    api
      .onJobsUpdated(() => {
        refreshCore();
        refreshAnalytics();
      })
      .then((fn) => {
        unlistenJobs = fn;
      })
      .catch(() => {});

    api
      .onServicesUpdated(() => {
        refreshCore();
      })
      .then((fn) => {
        unlistenServices = fn;
      })
      .catch(() => {});

    api
      .onJobPreflight((info) => {
        if (info.status === "up_to_date") {
          notify(`${info.jobName}: ${t.transfers.preflightUpToDate}`);
        } else if (info.status === "insufficient_space") {
          notify(
            `${info.jobName}: ${t.transfers.preflightLowSpace} (${formatBytes(info.bytesToTransfer)}${
              info.freeBytes != null ? ` / ${formatBytes(info.freeBytes)}` : ""
            })`
          );
        } else if (info.status === "starting") {
          notify(
            `${t.transfers.preflightStarting} "${info.jobName}": ${info.filesToTransfer} file(s) (${formatBytes(info.bytesToTransfer)})`
          );
        }
      })
      .then((fn) => {
        unlistenPreflight = fn;
      })
      .catch(() => {});

    api
      .onTaskProgress((prog) => {
        setActiveTasks((prev) => {
          const next = { ...prev };
          if (!prog.active) {
            delete next[prog.taskId];
          } else {
            next[prog.taskId] = prog;
          }
          return next;
        });
      })
      .then((fn) => {
        unlistenTaskProgress = fn;
      })
      .catch(() => {});

    api
      .onUpdateStatus((status) => {
        setUpdateProgress(status);
        if (
          status.stage === "available" ||
          status.stage === "downloading" ||
          status.stage === "waiting_for_jobs" ||
          status.stage === "ready_to_install" ||
          status.stage === "restarting"
        ) {
          setDismissedUpdate(false);
        }
        if (status.stage === "ready_to_install" && status.downloadUrl) {
          const bridge = (
            window as unknown as { AndroidBridge?: { installApk?: (p: string) => boolean } }
          ).AndroidBridge;
          bridge?.installApk?.(status.downloadUrl);
        }
      })
      .then((fn) => {
        unlistenUpdate = fn;
      })
      .catch(() => {});

    const syncAndroidPowerState = () => {
      const bridge = (
        window as unknown as { AndroidBridge?: { getDevicePowerState?: () => string } }
      ).AndroidBridge;
      if (!bridge?.getDevicePowerState) return;
      try {
        const parsed = JSON.parse(bridge.getDevicePowerState()) as {
          metered?: boolean;
          batteryPct?: number;
          charging?: boolean;
        };
        api
          .updateDevicePowerState(
            Boolean(parsed.metered),
            typeof parsed.batteryPct === "number" ? parsed.batteryPct : null,
            Boolean(parsed.charging)
          )
          .catch(() => {});
      } catch {
        // Ignore bridge parse errors
      }
    };
    syncAndroidPowerState();
    const powerTimer = window.setInterval(syncAndroidPowerState, 60_000);
    window.addEventListener("online", syncAndroidPowerState);

    return () => {
      window.clearInterval(powerTimer);
      window.removeEventListener("online", syncAndroidPowerState);
      window.removeEventListener("autobackup:report-issue", onReportIssue);
      unlistenStats?.();
      unlistenJobs?.();
      unlistenServices?.();
      unlistenPreflight?.();
      unlistenTaskProgress?.();
      unlistenUpdate?.();
    };
  }, [
    refreshCore,
    refreshAnalytics,
    refreshPlugins,
    checkUpdates,
    notify,
    t.transfers.preflightLowSpace,
    t.transfers.preflightStarting,
    t.transfers.preflightUpToDate,
  ]);

  useEffect(() => {
    if (tab === "analytics") {
      refreshAnalytics();
    }
  }, [tab, refreshAnalytics]);

  const handleSaveSettings = async (next: AppSettings) => {
    await onSaveSettings(next);
    notify(t.settings.saved);
  };

  const handleRestartDaemon = async () => {
    const status = await api.restartDaemon();
    setDaemonStatus(status);
    await refreshCore();
  };

  const handleTogglePlugin = async (id: string, enabled: boolean) => {
    await api.togglePlugin(id, enabled);
    await refreshPlugins();
  };

  const handleUpdatePluginSettings = async (
    id: string,
    pluginSettings: Record<string, string>
  ) => {
    await api.updatePluginSettings(id, pluginSettings);
    await refreshPlugins();
    notify(t.settings.pluginSettingsSaved);
  };

  const handleInstallCatalogPlugin = async (id: string) => {
    await api.installCatalogPlugin(id);
    await refreshPlugins();
  };

  const handleInstallPluginFromUrl = async (url: string) => {
    await api.installPluginFromUrl(url);
    await refreshPlugins();
  };

  const handleInstallPluginFromFile = async () => {
    const file = await api.pickPluginJson();
    if (!file) return;
    await api.installPluginFromFile(file);
    await refreshPlugins();
  };

  const handleCreateWebhookPlugin = async (name: string, url: string) => {
    await api.createWebhookPlugin(name, url, [
      "on_job_complete",
      "on_job_error",
      "on_watchdog_alert",
    ]);
    await refreshPlugins();
  };

  const handleTestWebhookPlugin = async (id: string) => {
    await api.testWebhookPlugin(id);
    notify(t.settings.webhookTestSent);
  };

  const handleDeletePlugin = async (id: string) => {
    await api.deletePlugin(id);
    await refreshPlugins();
  };

  const navItems: Array<{ id: TabId; label: string; icon: typeof ArrowLeftRight }> = [
    { id: "transfers", label: t.nav.transfers, icon: ArrowLeftRight },
    { id: "services", label: t.nav.services, icon: Cloud },
    { id: "analytics", label: t.nav.analytics, icon: BarChart3 },
    { id: "settings", label: t.nav.settings, icon: Settings },
  ];

  const isBusy = liveStats.activeJobIds.length > 0;

  return (
    <div className="app-shell">
      {/* Desktop Sidebar */}
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-icon">
            <ShieldCheck size={19} />
          </div>
          <div>
            <div className="brand-title">{t.appName}</div>
            <div className="brand-sub">{t.appTagline}</div>
          </div>
        </div>

        <nav className="nav-list">
          {navItems.map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              className={`nav-btn ${tab === id ? "active" : ""}`}
              onClick={() => setTab(id)}
              title={label}
            >
              <Icon size={17} />
              <span>{label}</span>
            </button>
          ))}
        </nav>

        <div className="sidebar-footer">
          <div className="status-row">
            <span
              className={`status-dot ${
                !liveStats.daemonOnline ? "offline" : isBusy ? "busy" : "online"
              }`}
            />
            <span>
              {!liveStats.daemonOnline
                ? t.status.offline
                : isBusy
                  ? t.status.transferring
                  : t.status.online}
            </span>
          </div>
          <div style={{ color: "var(--text-muted)" }}>
            {isBusy ? formatSpeed(liveStats.speedBps) : daemonStatus?.rcloneVersion ?? "v3.0"}
          </div>
          <button
            type="button"
            className="btn btn-sm"
            style={{ width: "100%", marginTop: 4 }}
            onClick={() => {
              setReportIssueError(null);
              setReportIssueOpen(true);
            }}
          >
            <Bug size={13} />
            {t.common.reportProblem}
          </button>
        </div>
      </aside>

      {/* Main Content */}
      <main className="main-content">
        {/* Live Background Activity Progress (Zipping, Scanning, Storage Check, Downloads) */}
        {Object.values(activeTasks).length > 0 && (
          <div className="stack" style={{ marginBottom: 14 }}>
            {Object.values(activeTasks).map((task) => (
              <div
                key={task.taskId}
                className="card"
                style={{
                  padding: "12px 14px",
                  borderColor: "var(--accent)",
                  background: "var(--accent-soft)",
                }}
              >
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 10,
                    marginBottom: 4,
                  }}
                >
                  <span style={{ display: "inline-flex", alignItems: "center", gap: 8, fontWeight: 600, fontSize: 13 }}>
                    <Loader2 size={14} />
                    {task.title}
                  </span>
                  {task.percent != null && (
                    <span className="badge badge-accent">{Math.round(task.percent)}%</span>
                  )}
                </div>
                {task.detail && (
                  <div
                    style={{
                      fontSize: 12,
                      color: "var(--text-secondary)",
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                      whiteSpace: "nowrap",
                      marginBottom: 6,
                    }}
                  >
                    {task.detail}
                  </div>
                )}
                <div className="progress-track">
                  <div
                    className="progress-fill"
                    style={{
                      width:
                        task.percent != null
                          ? `${Math.min(100, Math.max(2, task.percent))}%`
                          : "45%",
                    }}
                  />
                </div>
              </div>
            ))}
          </div>
        )}
        {(() => {
          const stage = updateProgress?.stage ?? "idle";
          const showBanner =
            !dismissedUpdate &&
            (updateInfo?.hasUpdate ||
              stage === "available" ||
              stage === "downloading" ||
              stage === "waiting_for_jobs" ||
              stage === "ready_to_install" ||
              stage === "installing" ||
              stage === "restarting");
          if (!showBanner) return null;

          const ver = updateProgress?.latestVersion ?? updateInfo?.latestVersion ?? "";
          const releaseUrl = updateProgress?.releaseUrl ?? updateInfo?.releaseUrl;
          const downloadUrl = updateProgress?.downloadUrl ?? updateInfo?.downloadUrl;
          const isDownloading = stage === "downloading";
          const isWaiting = stage === "waiting_for_jobs";
          const isReadyToInstall = stage === "ready_to_install";
          const isRestarting = stage === "installing" || stage === "restarting";

          return (
            <div className="update-banner">
              <div style={{ flex: 1, minWidth: 220 }}>
                {isDownloading ? (
                  <>
                    <strong>
                      {t.settings.updateDownloading} v{ver} ({Math.round(updateProgress?.percent ?? 0)}%)
                    </strong>
                    <div className="progress-track" style={{ marginTop: 6, maxWidth: 320 }}>
                      <div
                        className="progress-fill"
                        style={{
                          width: `${Math.min(100, Math.max(2, updateProgress?.percent ?? 0))}%`,
                        }}
                      />
                    </div>
                  </>
                ) : isWaiting ? (
                  <strong>
                    v{ver} — {t.settings.updateWaitingJobs}
                  </strong>
                ) : isRestarting ? (
                  <strong>{t.settings.updateRestarting}</strong>
                ) : (
                  <>
                    <strong>
                      {t.settings.updateAvailable}: v{ver}
                    </strong>{" "}
                    <span style={{ color: "var(--text-secondary)", fontSize: 12 }}>
                      — {t.settings.updateSafeNote}
                    </span>
                  </>
                )}
              </div>
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                {isReadyToInstall && downloadUrl && (
                  <button
                    className="btn btn-primary btn-sm"
                    onClick={() => {
                      const bridge = (
                        window as unknown as {
                          AndroidBridge?: { installApk?: (p: string) => boolean };
                        }
                      ).AndroidBridge;
                      if (!bridge?.installApk?.(downloadUrl) && releaseUrl) {
                        window.open(releaseUrl, "_blank", "noopener,noreferrer");
                      }
                    }}
                  >
                    <Download size={14} />
                    {t.settings.updateInstallRestart}
                  </button>
                )}
                {isWaiting && (
                  <button
                    className="btn btn-primary btn-sm"
                    onClick={() => api.installUpdateNow(true)}
                  >
                    <Download size={14} />
                    {t.settings.updateRestartNow}
                  </button>
                )}
                {!isDownloading && !isWaiting && !isReadyToInstall && !isRestarting && (
                  <>
                    {downloadUrl ? (
                      <button
                        className="btn btn-primary btn-sm"
                        onClick={() => api.installUpdateNow(false)}
                      >
                        <Download size={14} />
                        {t.settings.updateInstallRestart}
                      </button>
                    ) : releaseUrl ? (
                      <a
                        className="btn btn-primary btn-sm"
                        href={releaseUrl}
                        target="_blank"
                        rel="noreferrer"
                        style={{ textDecoration: "none" }}
                      >
                        <Download size={14} />
                        {t.settings.updateDownload}
                      </a>
                    ) : null}
                  </>
                )}
                {!isRestarting && (
                  <button
                    className="icon-btn"
                    onClick={() => setDismissedUpdate(true)}
                    title={t.common.close}
                  >
                    <X size={14} />
                  </button>
                )}
              </div>
            </div>
          );
        })()}

        {tab === "transfers" && (
          <TransfersView
            jobs={jobs}
            services={services}
            liveStats={liveStats}
            loading={loading}
            enabledPlugins={enabledPlugins}
            platform={daemonStatus?.platform}
            onRefresh={refreshCore}
            onNotify={notify}
          />
        )}
        {tab === "services" && (
          <ServicesView
            services={services}
            loading={loading}
            enabledPlugins={enabledPlugins}
            platform={daemonStatus?.platform}
            onRefresh={refreshCore}
            onNotify={notify}
          />
        )}
        {tab === "analytics" && (
          <AnalyticsView
            analytics={analytics}
            runs={runs}
            loading={loading}
            enabledPlugins={enabledPlugins}
            onRefresh={refreshAnalytics}
          />
        )}
        {tab === "settings" && (
          <SettingsView
            settings={settings}
            daemonStatus={daemonStatus}
            plugins={plugins}
            catalog={catalog}
            pluginsDir={pluginsDir}
            enabledPlugins={enabledPlugins}
            onSaveSettings={handleSaveSettings}
            onRestartDaemon={handleRestartDaemon}
            onTogglePlugin={handleTogglePlugin}
            onUpdatePluginSettings={handleUpdatePluginSettings}
            onInstallCatalogPlugin={handleInstallCatalogPlugin}
            onInstallPluginFromUrl={handleInstallPluginFromUrl}
            onInstallPluginFromFile={handleInstallPluginFromFile}
            onCreateWebhookPlugin={handleCreateWebhookPlugin}
            onTestWebhookPlugin={handleTestWebhookPlugin}
            onDeletePlugin={handleDeletePlugin}
            onCheckUpdates={() => checkUpdates(false)}
            onOpenPermissions={() => setPermissionsOpen(true)}
          />
        )}
      </main>

      <PermissionsModal open={permissionsOpen} onClose={closePermissions} />
      <ReportIssueModal
        open={reportIssueOpen}
        initialError={reportIssueError}
        onClose={() => setReportIssueOpen(false)}
        onNotify={notify}
      />

      {/* Mobile Bottom Navigation (Android / Small Viewports) */}
      <nav className="mobile-nav">
        {navItems.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            className={`mobile-nav-btn ${tab === id ? "active" : ""}`}
            onClick={() => setTab(id)}
            title={label}
          >
            <Icon size={19} />
            <span>{label}</span>
          </button>
        ))}
      </nav>

      {toast && <div className="toast">{toast}</div>}
    </div>
  );
}

export function App() {
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);

  useEffect(() => {
    api
      .getSettings()
      .then((loaded) => {
        setSettings(loaded);
        applyTheme(loaded.theme);
      })
      .catch(() => {
        applyTheme(DEFAULT_SETTINGS.theme);
      });
  }, []);

  useEffect(() => {
    applyTheme(settings.theme);
    const mq = window.matchMedia?.("(prefers-color-scheme: dark)");
    const listener = () => {
      if (settings.theme === "system") applyTheme("system");
    };
    mq?.addEventListener?.("change", listener);
    return () => mq?.removeEventListener?.("change", listener);
  }, [settings.theme]);

  const handleSaveSettings = async (next: AppSettings) => {
    const saved = await api.saveSettings(next);
    setSettings(saved);
  };

  return (
    <I18nProvider
      locale={(settings.language as Locale) || "en"}
      onChangeLocale={(lang) => setSettings((prev) => ({ ...prev, language: lang }))}
    >
      <AppShell settings={settings} onSaveSettings={handleSaveSettings} />
    </I18nProvider>
  );
}
export default App;
