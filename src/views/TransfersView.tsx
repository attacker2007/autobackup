import React, { useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  ArrowUp,
  CalendarClock,
  Check,
  Clock,
  Eye,
  FileText,
  Folder,
  FolderOpen,
  Pause,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from "lucide-react";
import { api } from "../api";
import { ActionMenu, type ActionMenuItem } from "../components/ActionMenu";
import { ErrorCard } from "../components/ErrorCard";
import { Hint } from "../components/Hint";
import { useI18n } from "../i18n";
import type {
  CreateJobInput,
  DryRunResult,
  LiveStats,
  LocalDirListing,
  ServiceRemote,
  TransferJob,
  TransferMode,
} from "../types";
import {
  formatBytes,
  formatCountdown,
  formatRelativeTime,
  formatSpeed,
  formatTimestamp,
} from "../utils/format";

interface TransfersViewProps {
  jobs: TransferJob[];
  services: ServiceRemote[];
  liveStats: LiveStats;
  loading: boolean;
  enabledPlugins: Set<string>;
  platform?: string;
  onRefresh: () => Promise<void>;
  onNotify: (msg: string) => void;
}

const SCHEDULE_PRESETS = [
  { value: "", key: "scheduleManual" as const },
  { value: "*/15 * * * *", key: "schedule15m" as const },
  { value: "0 * * * *", key: "scheduleHourly" as const },
  { value: "0 2 * * *", key: "scheduleDaily" as const },
  { value: "0 3 * * 0", key: "scheduleWeekly" as const },
];

const EMPTY_FORM: CreateJobInput = {
  name: "",
  sourceRemote: "local",
  sourcePath: "",
  destRemote: "",
  destPath: "/AutoBackup/",
  mode: "sync",
  scheduleCron: "0 * * * *",
  enabled: true,
  transfers: 8,
  checkers: 16,
  bwLimit: "",
  backupDir: "",
  zipBeforeUpload: false,
};

function defaultCloudDestPath(taskName: string): string {
  const clean = taskName.trim().replace(/[\\:*?"<>|]/g, "_");
  return clean ? `/AutoBackup/${clean}` : "/AutoBackup/";
}

export function TransfersView({
  jobs,
  services,
  liveStats,
  loading,
  enabledPlugins,
  platform,
  onRefresh,
  onNotify,
}: TransfersViewProps) {
  const { t, locale } = useI18n();
  const [modalOpen, setModalOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [form, setForm] = useState<CreateJobInput>(EMPTY_FORM);
  const [customCronMode, setCustomCronMode] = useState(false);
  const [destPathTouched, setDestPathTouched] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pageError, setPageError] = useState<string | null>(null);
  const [busyJobId, setBusyJobId] = useState<string | null>(null);
  const [previewResult, setPreviewResult] = useState<{
    jobName: string;
    data: DryRunResult;
  } | null>(null);
  const [browserState, setBrowserState] = useState<{
    field: "sourcePath" | "destPath";
    allowFiles: boolean;
    listing: LocalDirListing | null;
    loading: boolean;
    error: string | null;
  } | null>(null);

  const isAndroid = platform === "android" || /android/i.test(navigator.userAgent);

  const hasDryRun =
    enabledPlugins.has("transfer-safety-suite") || enabledPlugins.has("dry-run-preview");
  const hasIntegrity =
    enabledPlugins.has("transfer-safety-suite") || enabledPlugins.has("integrity-verifier");
  const hasMaxCompression =
    enabledPlugins.has("storage-saver") || enabledPlugins.has("max-compression");

  const openCreate = () => {
    const defaultDest = services[0]?.name ?? "local";
    setEditingId(null);
    setForm({
      ...EMPTY_FORM,
      destRemote: defaultDest,
      destPath: defaultDest === "local" ? "" : defaultCloudDestPath(""),
    });
    setDestPathTouched(false);
    setCustomCronMode(false);
    setError(null);
    setModalOpen(true);
  };

  const openEdit = (job: TransferJob) => {
    setEditingId(job.id);
    setForm({
      name: job.name,
      sourceRemote: job.sourceRemote,
      sourcePath: job.sourcePath,
      destRemote: job.destRemote,
      destPath: job.destPath,
      mode: job.mode,
      scheduleCron: job.scheduleCron,
      enabled: job.enabled,
      transfers: job.transfers,
      checkers: job.checkers,
      bwLimit: job.bwLimit,
      backupDir: job.backupDir,
      zipBeforeUpload: job.zipBeforeUpload,
    });
    setDestPathTouched(true);
    setCustomCronMode(
      Boolean(job.scheduleCron) && !SCHEDULE_PRESETS.some((p) => p.value === job.scheduleCron)
    );
    setError(null);
    setModalOpen(true);
  };

  const openLocalBrowser = async (
    field: "sourcePath" | "destPath",
    allowFiles: boolean,
    initialPath?: string
  ) => {
    setBrowserState({
      field,
      allowFiles,
      listing: null,
      loading: true,
      error: null,
    });
    try {
      const listing = await api.listLocalEntries(initialPath);
      setBrowserState({
        field,
        allowFiles,
        listing,
        loading: false,
        error: null,
      });
    } catch (err) {
      setBrowserState({
        field,
        allowFiles,
        listing: null,
        loading: false,
        error: String(err),
      });
    }
  };

  const navigateLocalBrowser = async (nextPath: string) => {
    if (!browserState) return;
    setBrowserState((prev) => (prev ? { ...prev, loading: true, error: null } : null));
    try {
      const listing = await api.listLocalEntries(nextPath);
      setBrowserState((prev) => (prev ? { ...prev, listing, loading: false, error: null } : null));
    } catch (err) {
      setBrowserState((prev) =>
        prev ? { ...prev, loading: false, error: String(err) } : null
      );
    }
  };

  const handleBrowseFolder = async (field: "sourcePath" | "destPath") => {
    // On Android, native directory dialogs are unreliable or return opaque content:// URIs;
    // open the built-in local browser directly so users can pick any folder or file cleanly.
    if (isAndroid) {
      await openLocalBrowser(field, field === "sourcePath");
      return;
    }
    try {
      const folder = await api.pickFolder();
      if (folder) {
        setForm((prev) => ({ ...prev, [field]: folder }));
      }
    } catch {
      await openLocalBrowser(field, field === "sourcePath");
    }
  };

  const handleBrowseFile = async (field: "sourcePath" | "destPath") => {
    if (isAndroid) {
      await openLocalBrowser(field, true);
      return;
    }
    try {
      const file = await api.pickFile();
      if (file) {
        setForm((prev) => ({ ...prev, [field]: file }));
      }
    } catch {
      await openLocalBrowser(field, true);
    }
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      if (editingId) {
        await api.updateJob(editingId, form);
      } else {
        await api.createJob(form);
      }
      setModalOpen(false);
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleRun = async (id: string) => {
    setBusyJobId(id);
    setPageError(null);
    try {
      await api.runJobNow(id);
      await onRefresh();
    } catch (err) {
      setPageError(String(err));
    } finally {
      setBusyJobId(null);
    }
  };

  const handleStop = async (id: string) => {
    setBusyJobId(id);
    setPageError(null);
    try {
      await api.stopJobNow(id);
      await onRefresh();
    } catch (err) {
      setPageError(String(err));
    } finally {
      setBusyJobId(null);
    }
  };

  const handleToggle = async (job: TransferJob) => {
    try {
      await api.toggleJob(job.id, !job.enabled);
      await onRefresh();
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    }
  };

  const handleDelete = async (id: string) => {
    if (!window.confirm(t.transfers.confirmDelete)) return;
    try {
      await api.deleteJob(id);
      await onRefresh();
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    }
  };

  const handlePreview = async (job: TransferJob) => {
    setBusyJobId(job.id);
    try {
      const data = await api.previewJob(job.id);
      setPreviewResult({ jobName: job.name, data });
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    } finally {
      setBusyJobId(null);
    }
  };

  const handleVerify = async (job: TransferJob) => {
    setBusyJobId(job.id);
    try {
      const res = await api.verifyJobIntegrity(job.id);
      onNotify(
        res.ok
          ? `${t.transfers.verifyOk} (${res.checkedFiles})`
          : `${t.transfers.verifyDiff}: ${res.differences}`
      );
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    } finally {
      setBusyJobId(null);
    }
  };

  const statusBadgeClass = (status: string) => {
    if (status === "running") return "badge badge-accent";
    if (status === "retrying") return "badge badge-warning";
    if (status === "success" || status === "up_to_date") return "badge badge-success";
    if (status === "failed" || status === "insufficient_space") return "badge badge-danger";
    if (status === "cancelled") return "badge badge-warning";
    return "badge";
  };

  const modeLabel = (mode: TransferMode) => {
    if (mode === "move") return t.transfers.modeMove;
    if (mode === "sync") return t.transfers.modeSync;
    return t.transfers.modeCopy;
  };

  return (
    <div>
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.transfers.title}</h1>
          <p className="page-subtitle">{t.transfers.subtitle}</p>
        </div>
        <div className="header-actions">
          <button
            className="btn"
            onClick={onRefresh}
            disabled={loading}
            title={t.tooltips.refresh}
          >
            <RefreshCw size={15} />
          </button>
          <button
            className="btn btn-primary"
            onClick={openCreate}
            title={t.tooltips.newJob}
          >
            <Plus size={15} />
            {t.transfers.newJob}
          </button>
        </div>
      </div>

      <ErrorCard error={pageError} onDismiss={() => setPageError(null)} />

      {/* Live Engine KPI Bar */}
      <div className="kpi-grid">
        <div className="kpi-card">
          <span className="kpi-label">{t.transfers.throughput}</span>
          <span className="kpi-value">{formatSpeed(liveStats.speedBps)}</span>
          <span className="kpi-meta">{formatBytes(liveStats.bytesTransferred)}</span>
        </div>
        <div className="kpi-card">
          <span className="kpi-label">{t.transfers.activeJobs}</span>
          <span className="kpi-value">{liveStats.activeJobIds.length}</span>
          <span className="kpi-meta">
            {liveStats.daemonOnline ? t.status.online : t.status.offline}
          </span>
        </div>
        <div className="kpi-card">
          <span className="kpi-label">{t.transfers.filesDone}</span>
          <span className="kpi-value">{liveStats.transfersDone}</span>
          <span className="kpi-meta">
            {liveStats.activeTransfers.length} {t.transfers.activeTransfers}
          </span>
        </div>
      </div>

      {/* Active File Transfers */}
      {liveStats.activeTransfers.length > 0 && (
        <div className="card" style={{ marginBottom: 18 }}>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              marginBottom: 12,
            }}
          >
            <strong>{t.transfers.activeTransfers}</strong>
            <span className="badge badge-accent">{formatSpeed(liveStats.speedBps)}</span>
          </div>
          <div className="stack">
            {liveStats.activeTransfers.map((item, idx) => (
              <div key={`${item.name}-${idx}`}>
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    fontSize: 12.5,
                    marginBottom: 4,
                    gap: 12,
                  }}
                >
                  <span
                    style={{
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                      whiteSpace: "nowrap",
                    }}
                  >
                    {item.name}
                  </span>
                  <span style={{ color: "var(--text-muted)", flexShrink: 0 }}>
                    {formatSpeed(item.speed)} · {Math.round(item.percentage)}%
                  </span>
                </div>
                <div className="progress-track">
                  <div
                    className="progress-fill"
                    style={{ width: `${Math.min(100, Math.max(0, item.percentage))}%` }}
                  />
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Jobs List */}
      {jobs.length === 0 ? (
        <div className="card empty-state">
          <h3>{t.transfers.emptyTitle}</h3>
          <p>{t.transfers.emptyDesc}</p>
          <button className="btn btn-primary" onClick={openCreate}>
            <Plus size={15} />
            {t.transfers.newJob}
          </button>
        </div>
      ) : (
        <div className="stack">
          {jobs.map((job) => {
            const isRunning =
              liveStats.activeJobIds.includes(job.id) || job.lastStatus === "running";
            const statusKey = (isRunning ? "running" : job.lastStatus) as keyof typeof t.status;
            const statusLabel = t.status[statusKey] ?? job.lastStatus;

            return (
              <div key={job.id} className="card">
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "flex-start",
                    gap: 12,
                    flexWrap: "wrap",
                  }}
                >
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                      <strong style={{ fontSize: 15 }}>{job.name}</strong>
                      <span className="badge badge-accent">{modeLabel(job.mode)}</span>
                      {job.zipBeforeUpload && (
                        <span className="badge">{t.transfers.zipBadge}</span>
                      )}
                      <span className={statusBadgeClass(isRunning ? "running" : job.lastStatus)}>
                        {statusLabel}
                      </span>
                    </div>

                    <div
                      style={{
                        display: "flex",
                        alignItems: "center",
                        gap: 8,
                        marginTop: 8,
                        fontSize: 13,
                        color: "var(--text-secondary)",
                        flexWrap: "wrap",
                      }}
                    >
                      <code>
                        {job.sourceRemote === "local"
                          ? job.sourcePath
                          : `${job.sourceRemote}:${job.sourcePath}`}
                      </code>
                      <ArrowRight size={14} style={{ flexShrink: 0 }} />
                      <code>
                        {job.destRemote === "local"
                          ? job.destPath
                          : `${job.destRemote}:${job.destPath}`}
                      </code>
                    </div>

                    <div
                      style={{
                        display: "flex",
                        gap: 14,
                        marginTop: 8,
                        fontSize: 12,
                        color: "var(--text-muted)",
                        flexWrap: "wrap",
                        alignItems: "center",
                      }}
                    >
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 4,
                          color: isRunning ? "var(--accent)" : undefined,
                          fontWeight: isRunning ? 600 : undefined,
                        }}
                      >
                        <Clock size={12} />
                        {t.transfers.lastRun}:{" "}
                        {isRunning
                          ? t.transfers.currentlyRunning
                          : job.lastRunAt
                            ? `${formatTimestamp(job.lastRunAt, locale)}${
                                formatRelativeTime(job.lastRunAt, locale)
                                  ? ` (${formatRelativeTime(job.lastRunAt, locale)})`
                                  : ""
                              }`
                            : t.transfers.neverRan}
                      </span>
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 4,
                          color:
                            job.enabled && job.scheduleCron
                              ? "var(--text-secondary)"
                              : "var(--text-muted)",
                        }}
                      >
                        <CalendarClock size={12} />
                        {!job.scheduleCron
                          ? t.transfers.scheduleManual
                          : !job.enabled
                            ? t.transfers.schedulePaused
                            : `${t.transfers.nextRun}: ${formatTimestamp(job.nextRunAt, locale)}${
                                formatCountdown(job.nextRunAt)
                                  ? ` (${formatCountdown(job.nextRunAt)} ${t.transfers.fromNow})`
                                  : ""
                              }`}
                      </span>
                      <span>
                        {job.transfers}× {t.transfers.threads}
                      </span>
                      {job.bwLimit && <span>{job.bwLimit}</span>}
                    </div>

                    {job.lastError &&
                      (job.lastStatus === "failed" ||
                        job.lastStatus === "retrying" ||
                        job.lastStatus === "insufficient_space") && (
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          gap: 6,
                          marginTop: 8,
                          padding: "6px 10px",
                          borderRadius: "var(--radius-sm)",
                          background:
                            job.lastStatus === "retrying"
                              ? "var(--warning-soft)"
                              : "var(--danger-soft)",
                          color:
                            job.lastStatus === "retrying"
                              ? "var(--warning)"
                              : "var(--danger)",
                          fontSize: 12,
                          wordBreak: "break-word",
                        }}
                      >
                        <AlertTriangle size={13} style={{ flexShrink: 0 }} />
                        <span>
                          {job.lastError}
                          {job.consecutiveFailures >= 2 &&
                            ` (${job.consecutiveFailures} ${t.transfers.failedStreak})`}
                        </span>
                      </div>
                    )}
                  </div>

                  <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                    {isRunning ? (
                      <button
                        className="btn btn-danger btn-sm"
                        onClick={() => handleStop(job.id)}
                        disabled={busyJobId === job.id}
                        title={t.tooltips.stopJob}
                      >
                        <Pause size={14} />
                        {t.transfers.stop}
                      </button>
                    ) : (
                      <button
                        className="btn btn-primary btn-sm"
                        onClick={() => handleRun(job.id)}
                        disabled={busyJobId === job.id}
                        title={t.tooltips.runJob}
                      >
                        <Play size={14} />
                        {t.transfers.runNow}
                      </button>
                    )}
                    <button
                      className="btn btn-sm"
                      onClick={() => handleToggle(job)}
                      title={t.tooltips.toggleJob}
                    >
                      {job.enabled ? "ON" : "OFF"}
                    </button>
                    <ActionMenu
                      label={t.common.more}
                      items={[
                        ...(hasDryRun
                          ? [
                              {
                                label: t.transfers.preview,
                                title: t.tooltips.previewJob,
                                icon: <Eye size={14} />,
                                disabled: busyJobId === job.id || isRunning,
                                onClick: () => handlePreview(job),
                              } as ActionMenuItem,
                            ]
                          : []),
                        ...(hasIntegrity
                          ? [
                              {
                                label: t.transfers.verify,
                                title: t.tooltips.verifyJob,
                                icon: <ShieldCheck size={14} />,
                                disabled: busyJobId === job.id || isRunning,
                                onClick: () => handleVerify(job),
                              } as ActionMenuItem,
                            ]
                          : []),
                        {
                          label: t.transfers.edit,
                          title: t.tooltips.editJob,
                          icon: <Pencil size={14} />,
                          onClick: () => openEdit(job),
                        },
                        {
                          label: t.transfers.delete,
                          title: t.tooltips.deleteJob,
                          icon: <Trash2 size={14} />,
                          danger: true,
                          onClick: () => handleDelete(job.id),
                        },
                      ]}
                    />
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Create / Edit Job Modal */}
      {modalOpen && (
        <div className="modal-backdrop" onClick={() => setModalOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">
                {editingId ? t.transfers.editJob : t.transfers.newJob}
              </h2>
              <button className="icon-btn" onClick={() => setModalOpen(false)}>
                <X size={16} />
              </button>
            </div>

            <ErrorCard error={error} onDismiss={() => setError(null)} />

            <form onSubmit={handleSave}>
              <div className="form-grid">
                <div className="field full">
                  <label>{t.transfers.jobName}</label>
                  <input
                    className="input"
                    required
                    placeholder={t.transfers.jobNamePlaceholder}
                    value={form.name}
                    onChange={(e) => {
                      const nextName = e.target.value;
                      setForm((prev) => ({
                        ...prev,
                        name: nextName,
                        destPath:
                          !editingId && !destPathTouched && prev.destRemote !== "local"
                            ? defaultCloudDestPath(nextName)
                            : prev.destPath,
                      }));
                    }}
                  />
                </div>

                {/* Source Endpoint */}
                <div className="field">
                  <label>{t.transfers.sourceService}</label>
                  <select
                    className="select"
                    value={form.sourceRemote}
                    onChange={(e) => setForm({ ...form, sourceRemote: e.target.value })}
                  >
                    <option value="local">{t.transfers.localStorage}</option>
                    {services.map((s) => (
                      <option key={s.name} value={s.name}>
                        {s.name} ({s.providerType})
                      </option>
                    ))}
                  </select>
                </div>

                <div className="field">
                  <label>{t.transfers.sourcePath}</label>
                  <div className="input-row">
                    <input
                      className="input"
                      placeholder={form.sourceRemote === "local" ? "C:/Users/..." : "Photos/2026"}
                      value={form.sourcePath}
                      onChange={(e) => setForm({ ...form, sourcePath: e.target.value })}
                    />
                    {form.sourceRemote === "local" && (
                      <>
                        <button
                          type="button"
                          className="icon-btn"
                          onClick={() => handleBrowseFile("sourcePath")}
                          title={t.transfers.browseFile}
                        >
                          <FileText size={15} />
                        </button>
                        <button
                          type="button"
                          className="icon-btn"
                          onClick={() => handleBrowseFolder("sourcePath")}
                          title={t.transfers.browse}
                        >
                          <FolderOpen size={15} />
                        </button>
                      </>
                    )}
                  </div>
                </div>

                {/* Destination Endpoint */}
                <div className="field">
                  <label>{t.transfers.destService}</label>
                  <select
                    className="select"
                    value={form.destRemote}
                    onChange={(e) => {
                      const nextRemote = e.target.value;
                      setForm((prev) => ({
                        ...prev,
                        destRemote: nextRemote,
                        destPath:
                          !editingId && !destPathTouched
                            ? nextRemote === "local"
                              ? ""
                              : defaultCloudDestPath(prev.name)
                            : prev.destPath,
                      }));
                    }}
                  >
                    <option value="local">{t.transfers.localStorage}</option>
                    {services.map((s) => (
                      <option key={s.name} value={s.name}>
                        {s.name} ({s.providerType})
                      </option>
                    ))}
                  </select>
                </div>

                <div className="field">
                  <label>{t.transfers.destPath}</label>
                  <div className="input-row">
                    <input
                      className="input"
                      placeholder={
                        form.destRemote === "local" ? "D:/Backups" : "/AutoBackup/{taskname}"
                      }
                      value={form.destPath}
                      onChange={(e) => {
                        setDestPathTouched(true);
                        setForm({ ...form, destPath: e.target.value });
                      }}
                    />
                    {form.destRemote === "local" && (
                      <button
                        type="button"
                        className="icon-btn"
                        onClick={() => handleBrowseFolder("destPath")}
                        title={t.transfers.browse}
                      >
                        <FolderOpen size={15} />
                      </button>
                    )}
                  </div>
                </div>

                {/* Mode */}
                <div className="field">
                  <label className="label-with-hint">
                    <span>{t.analytics.colMode}</span>
                    <Hint text={t.hints.mode} />
                  </label>
                  <select
                    className="select"
                    value={form.mode}
                    onChange={(e) =>
                      setForm({ ...form, mode: e.target.value as TransferMode })
                    }
                  >
                    <option value="copy">{t.transfers.modeCopy}</option>
                    <option value="sync">{t.transfers.modeSync}</option>
                    <option value="move">{t.transfers.modeMove}</option>
                  </select>
                </div>

                {/* Schedule */}
                <div className="field">
                  <label className="label-with-hint">
                    <span>{t.transfers.schedule}</span>
                    <Hint text={t.hints.schedule} />
                  </label>
                  <select
                    className="select"
                    value={
                      !customCronMode &&
                      SCHEDULE_PRESETS.some((p) => p.value === form.scheduleCron)
                        ? form.scheduleCron
                        : "__custom__"
                    }
                    onChange={(e) => {
                      if (e.target.value === "__custom__") {
                        setCustomCronMode(true);
                        if (!form.scheduleCron) {
                          setForm({ ...form, scheduleCron: "*/30 * * * *" });
                        }
                      } else {
                        setCustomCronMode(false);
                        setForm({ ...form, scheduleCron: e.target.value });
                      }
                    }}
                  >
                    {SCHEDULE_PRESETS.map((p) => (
                      <option key={p.key} value={p.value}>
                        {t.transfers[p.key]}
                      </option>
                    ))}
                    <option value="__custom__">{t.transfers.scheduleCustom}</option>
                  </select>
                </div>

                {customCronMode && (
                  <div className="field full">
                    <label>{t.transfers.customCronLabel}</label>
                    <input
                      className="input"
                      required
                      placeholder={t.transfers.customCronPlaceholder}
                      value={form.scheduleCron}
                      onChange={(e) => setForm({ ...form, scheduleCron: e.target.value })}
                    />
                  </div>
                )}

                <div className="field">
                  <label className="label-with-hint">
                    <span>{t.transfers.threads}</span>
                    <Hint text={t.hints.threads} />
                  </label>
                  <input
                    className="input"
                    type="number"
                    min={1}
                    max={64}
                    value={form.transfers ?? 8}
                    onChange={(e) =>
                      setForm({ ...form, transfers: Number(e.target.value) || 8 })
                    }
                  />
                </div>

                <div className="field">
                  <label className="label-with-hint">
                    <span>{t.transfers.bwLimit}</span>
                    <Hint text={t.hints.bwLimit} />
                  </label>
                  <input
                    className="input"
                    placeholder="e.g. 50M"
                    value={form.bwLimit ?? ""}
                    onChange={(e) => setForm({ ...form, bwLimit: e.target.value })}
                  />
                </div>

                <div className="field full">
                  <label className="label-with-hint">
                    <span>{t.transfers.backupDir}</span>
                    <Hint text={t.hints.backupDir} />
                  </label>
                  <input
                    className="input"
                    placeholder={t.transfers.backupDirPlaceholder}
                    value={form.backupDir ?? ""}
                    onChange={(e) => setForm({ ...form, backupDir: e.target.value })}
                  />
                </div>

                {form.sourceRemote === "local" && (
                  <div className="field full">
                    <label className="checkbox-row">
                      <input
                        type="checkbox"
                        checked={Boolean(form.zipBeforeUpload)}
                        onChange={(e) =>
                          setForm({ ...form, zipBeforeUpload: e.target.checked })
                        }
                      />
                      <span className="label-with-hint">
                        <span>{t.transfers.zipBeforeUpload}</span>
                        {hasMaxCompression && (
                          <span className="badge badge-success">
                            {t.transfers.maxCompressionActive}
                          </span>
                        )}
                        <Hint text={t.hints.zipBeforeUpload} />
                      </span>
                    </label>
                  </div>
                )}

                <div className="field full">
                  <label className="checkbox-row">
                    <input
                      type="checkbox"
                      checked={form.enabled}
                      onChange={(e) => setForm({ ...form, enabled: e.target.checked })}
                    />
                    <span>{t.transfers.enabled}</span>
                  </label>
                </div>
              </div>

              <div className="modal-footer">
                <button
                  type="button"
                  className="btn"
                  onClick={() => setModalOpen(false)}
                >
                  {t.transfers.cancel}
                </button>
                <button type="submit" className="btn btn-primary" disabled={saving}>
                  {saving ? t.common.loading : t.transfers.save}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
      {/* Cross-Platform Local File & Folder Browser Modal (Android & Desktop) */}
      {browserState && (
        <div
          className="modal-backdrop"
          style={{ zIndex: 120 }}
          onClick={() => setBrowserState(null)}
        >
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">
                {browserState.allowFiles
                  ? t.transfers.browserTitle
                  : t.transfers.browserFolderTitle}
              </h2>
              <button className="icon-btn" onClick={() => setBrowserState(null)}>
                <X size={16} />
              </button>
            </div>

            <ErrorCard
              error={browserState.error}
              onDismiss={() =>
                setBrowserState((prev) => (prev ? { ...prev, error: null } : null))
              }
            />

            {browserState.listing?.roots && browserState.listing.roots.length > 0 && (
              <div
                style={{
                  display: "flex",
                  gap: 6,
                  flexWrap: "wrap",
                  marginBottom: 10,
                }}
              >
                {browserState.listing.roots.map((root) => (
                  <button
                    key={root.path}
                    type="button"
                    className={`btn btn-sm ${
                      browserState.listing?.currentPath === root.path ? "btn-primary" : ""
                    }`}
                    onClick={() => navigateLocalBrowser(root.path)}
                  >
                    {root.name}
                  </button>
                ))}
              </div>
            )}

            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                marginBottom: 10,
              }}
            >
              <button
                type="button"
                className="btn btn-sm"
                disabled={!browserState.listing?.parentPath || browserState.loading}
                onClick={() =>
                  browserState.listing?.parentPath &&
                  navigateLocalBrowser(browserState.listing.parentPath)
                }
                title={t.transfers.parentFolder}
              >
                <ArrowUp size={14} />
                {t.transfers.parentFolder}
              </button>
              <code
                style={{
                  flex: 1,
                  minWidth: 0,
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                  fontSize: 12,
                  color: "var(--text-secondary)",
                }}
                title={browserState.listing?.currentPath ?? ""}
              >
                {browserState.listing?.currentPath ?? "…"}
              </code>
            </div>

            <div
              style={{
                maxHeight: 300,
                overflowY: "auto",
                border: "1px solid var(--border-color)",
                borderRadius: "var(--radius-sm)",
                background: "var(--bg-app)",
                padding: 6,
                display: "flex",
                flexDirection: "column",
                gap: 2,
              }}
            >
              {browserState.loading ? (
                <div style={{ padding: 16, textAlign: "center", color: "var(--text-muted)" }}>
                  {t.common.loading}
                </div>
              ) : !browserState.listing || browserState.listing.entries.length === 0 ? (
                <div style={{ padding: 16, textAlign: "center", color: "var(--text-muted)" }}>
                  {t.transfers.emptyFolder}
                </div>
              ) : (
                browserState.listing.entries
                  .filter((e) => e.isDir || browserState.allowFiles)
                  .map((entry) => (
                    <button
                      key={entry.path}
                      type="button"
                      className="menu-item"
                      style={{ justifyContent: "space-between" }}
                      onClick={() => {
                        if (entry.isDir) {
                          navigateLocalBrowser(entry.path);
                        } else {
                          setForm((prev) => ({
                            ...prev,
                            [browserState.field]: entry.path,
                          }));
                          setBrowserState(null);
                        }
                      }}
                    >
                      <span
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 8,
                          minWidth: 0,
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {entry.isDir ? (
                          <Folder size={15} style={{ flexShrink: 0, color: "var(--accent)" }} />
                        ) : (
                          <FileText size={15} style={{ flexShrink: 0, color: "var(--text-muted)" }} />
                        )}
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                          {entry.name}
                        </span>
                      </span>
                      {!entry.isDir && (
                        <span style={{ fontSize: 11.5, color: "var(--text-muted)", flexShrink: 0 }}>
                          {formatBytes(entry.size)}
                        </span>
                      )}
                    </button>
                  ))
              )}
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn"
                onClick={() => setBrowserState(null)}
              >
                {t.transfers.cancel}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                disabled={!browserState.listing?.currentPath}
                onClick={() => {
                  if (browserState.listing?.currentPath) {
                    setForm((prev) => ({
                      ...prev,
                      [browserState.field]: browserState.listing!.currentPath,
                    }));
                    setBrowserState(null);
                  }
                }}
              >
                <Check size={14} />
                {t.transfers.selectThisFolder}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Dry-Run Preview Modal */}
      {previewResult && (
        <div className="modal-backdrop" onClick={() => setPreviewResult(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">
                {t.transfers.previewTitle}: {previewResult.jobName}
              </h2>
              <button className="icon-btn" onClick={() => setPreviewResult(null)}>
                <X size={16} />
              </button>
            </div>
            <div style={{ marginBottom: 12 }}>
              <span className="badge badge-accent">
                {t.transfers.previewFiles}: {previewResult.data.filesToTransfer}
              </span>
            </div>
            {previewResult.data.notices.length === 0 ? (
              <p style={{ color: "var(--text-muted)", fontSize: 13 }}>
                {t.transfers.previewEmpty}
              </p>
            ) : (
              <div
                style={{
                  maxHeight: 280,
                  overflowY: "auto",
                  background: "var(--bg-app)",
                  border: "1px solid var(--border-color)",
                  borderRadius: "var(--radius-sm)",
                  padding: 10,
                  fontFamily: "monospace",
                  fontSize: 11.5,
                  display: "flex",
                  flexDirection: "column",
                  gap: 4,
                }}
              >
                {previewResult.data.notices.map((line, i) => (
                  <div key={i} style={{ wordBreak: "break-all" }}>
                    {line}
                  </div>
                ))}
              </div>
            )}
            <div className="modal-footer">
              <button className="btn btn-primary" onClick={() => setPreviewResult(null)}>
                {t.common.close}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
