import React, { useEffect, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  Download,
  FileUp,
  Link2,
  Plus,
  Puzzle,
  RotateCw,
  Save,
  Send,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
} from "lucide-react";
import { ErrorCard } from "../components/ErrorCard";
import { Hint } from "../components/Hint";
import { useI18n } from "../i18n";
import type { Locale } from "../i18n/locales";
import type { AppSettings, CatalogPlugin, DaemonStatus, PluginManifest } from "../types";
import { formatDuration } from "../utils/format";

interface SettingsViewProps {
  settings: AppSettings;
  daemonStatus: DaemonStatus | null;
  plugins: PluginManifest[];
  catalog: CatalogPlugin[];
  pluginsDir: string;
  enabledPlugins: Set<string>;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onRestartDaemon: () => Promise<void>;
  onTogglePlugin: (id: string, enabled: boolean) => Promise<void>;
  onUpdatePluginSettings: (id: string, settings: Record<string, string>) => Promise<void>;
  onInstallCatalogPlugin: (id: string) => Promise<void>;
  onInstallPluginFromUrl: (url: string) => Promise<void>;
  onInstallPluginFromFile: () => Promise<void>;
  onCreateWebhookPlugin: (name: string, url: string) => Promise<void>;
  onTestWebhookPlugin: (id: string) => Promise<void>;
  onDeletePlugin: (id: string) => Promise<void>;
  onCheckUpdates: () => Promise<void>;
  onOpenPermissions: () => void;
}

export function SettingsView({
  settings,
  daemonStatus,
  plugins,
  catalog,
  pluginsDir,
  enabledPlugins,
  onSaveSettings,
  onRestartDaemon,
  onTogglePlugin,
  onUpdatePluginSettings,
  onInstallCatalogPlugin,
  onInstallPluginFromUrl,
  onInstallPluginFromFile,
  onCreateWebhookPlugin,
  onTestWebhookPlugin,
  onDeletePlugin,
  onCheckUpdates,
  onOpenPermissions,
}: SettingsViewProps) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<AppSettings>(settings);
  useEffect(() => {
    setDraft(settings);
  }, [settings]);
  const [saving, setSaving] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [pluginUrl, setPluginUrl] = useState("");
  const [whName, setWhName] = useState("");
  const [whUrl, setWhUrl] = useState("");
  const [expandedPluginId, setExpandedPluginId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const pluginSettingDefs = (
    pluginId: string
  ): Array<{
    key: string;
    label: string;
    defaultValue: string;
    options: Array<{ value: string; label: string }>;
  }> => {
    if (pluginId === "storage-saver") {
      return [
        {
          key: "compression_level",
          label: t.settings.psCompressionLevel,
          defaultValue: "balanced",
          options: [
            { value: "fast", label: t.settings.psCompFast },
            { value: "balanced", label: t.settings.psCompBalanced },
            { value: "maximum", label: t.settings.psCompMax },
          ],
        },
        {
          key: "skip_incompressible",
          label: t.settings.psSkipIncompressible,
          defaultValue: "true",
          options: [
            { value: "true", label: t.settings.psSkipYes },
            { value: "false", label: t.settings.psSkipNo },
          ],
        },
        {
          key: "cpu_profile",
          label: t.settings.psCpuProfile,
          defaultValue: "gentle",
          options: [
            { value: "eco", label: t.settings.psCpuEco },
            { value: "gentle", label: t.settings.psCpuGentle },
            { value: "turbo", label: t.settings.psCpuTurbo },
          ],
        },
      ];
    }
    if (pluginId === "smart-optimizer") {
      return [
        {
          key: "filter_preset",
          label: t.settings.psFilterPreset,
          defaultValue: "dev_full",
          options: [
            { value: "dev_full", label: t.settings.psFilterDevFull },
            { value: "standard", label: t.settings.psFilterStandard },
            { value: "off", label: t.settings.psFilterOff },
          ],
        },
        {
          key: "daytime_bw_cap",
          label: t.settings.psDaytimeCap,
          defaultValue: "10M",
          options: [
            { value: "5M", label: "5 MB/s" },
            { value: "10M", label: "10 MB/s" },
            { value: "25M", label: "25 MB/s" },
            { value: "off", label: t.settings.psCapOff },
          ],
        },
      ];
    }
    if (pluginId === "transfer-safety-suite") {
      return [
        {
          key: "auto_post_verify",
          label: t.settings.psAutoVerify,
          defaultValue: "true",
          options: [
            { value: "true", label: t.settings.psAutoVerifyYes },
            { value: "false", label: t.settings.psAutoVerifyNo },
          ],
        },
      ];
    }
    if (pluginId === "device-sync-hub") {
      return [
        {
          key: "discovery_mode",
          label: t.settings.psDiscoveryMode,
          defaultValue: "lan_and_qr",
          options: [
            { value: "lan_and_qr", label: t.settings.psDiscLanQr },
            { value: "qr_only", label: t.settings.psDiscQrOnly },
            { value: "manual_ip", label: t.settings.psDiscManual },
          ],
        },
        {
          key: "allow_file_receive",
          label: t.settings.psAllowFileRecv,
          defaultValue: "true",
          options: [
            { value: "true", label: t.settings.psAllowFileYes },
            { value: "false", label: t.settings.psAllowFileNo },
          ],
        },
        {
          key: "share_live_stats",
          label: t.settings.psShareStats,
          defaultValue: "true",
          options: [
            { value: "true", label: t.settings.psShareStatsYes },
            { value: "false", label: t.settings.psShareStatsNo },
          ],
        },
        {
          key: "discovery_timeout",
          label: t.settings.psDiscTimeout,
          defaultValue: "3000",
          options: [
            { value: "3000", label: "3s" },
            { value: "5000", label: "5s" },
            { value: "8000", label: "8s" },
          ],
        },
      ];
    }
    if (pluginId === "alerts-watchdog") {
      return [
        {
          key: "failure_threshold",
          label: t.settings.psFailThreshold,
          defaultValue: "2",
          options: [
            { value: "1", label: t.settings.psFail1 },
            { value: "2", label: t.settings.psFail2 },
            { value: "3", label: t.settings.psFail3 },
          ],
        },
      ];
    }
    return [];
  };

  const hasWebhookPlugin =
    enabledPlugins.has("alerts-watchdog") || enabledPlugins.has("webhook-alerts");

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await onSaveSettings(draft);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleRestart = async () => {
    setRestarting(true);
    setError(null);
    try {
      await onRestartDaemon();
    } catch (err) {
      setError(String(err));
    } finally {
      setRestarting(false);
    }
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    setError(null);
    try {
      await onCheckUpdates();
    } catch (err) {
      setError(String(err));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleAutostartChange = async (enabled: boolean) => {
    setDraft((prev) => ({ ...prev, autostart: enabled }));
    try {
      const mod = await import("@tauri-apps/plugin-autostart");
      if (enabled) {
        await mod.enable();
      } else {
        await mod.disable();
      }
    } catch {
      // Ignored on Android / platforms without desktop autostart
    }
  };

  const runPluginAction = async (fn: () => Promise<void>) => {
    setError(null);
    try {
      await fn();
    } catch (err) {
      setError(String(err));
    }
  };

  return (
    <form onSubmit={handleSubmit} className="stack">
      <div className="page-header" style={{ marginBottom: 4 }}>
        <div>
          <h1 className="page-title">{t.settings.title}</h1>
          <p className="page-subtitle">{t.settings.subtitle}</p>
        </div>
        <div className="header-actions">
          <button
            type="button"
            className="btn"
            onClick={onOpenPermissions}
            title={t.permissions.title}
          >
            <ShieldCheck size={15} />
            {t.permissions.button}
          </button>
          <button
            type="button"
            className="btn"
            onClick={handleCheckUpdate}
            disabled={checkingUpdate}
            title={t.settings.checkUpdates}
          >
            <Download size={15} />
            {t.settings.checkUpdates}
          </button>
          <button type="submit" className="btn btn-primary" disabled={saving}>
            <Save size={15} />
            {saving ? t.common.loading : t.settings.save}
          </button>
        </div>
      </div>

      <ErrorCard error={error} onDismiss={() => setError(null)} />

      {/* Standalone Plugin Store & Manager */}
      <div className="card">
        <div style={{ display: "flex", alignItems: "center", gap: 8, marginBottom: 6 }}>
          <Puzzle size={16} />
          <strong>{t.settings.plugins}</strong>
        </div>
        <p style={{ margin: "0 0 12px", fontSize: 12.5, color: "var(--text-muted)" }}>
          {t.settings.pluginsDesc}
        </p>

        {/* Official Standalone Plugin Store (works identically on Windows, macOS & Android) */}
        <div style={{ fontSize: 12, fontWeight: 600, color: "var(--text-secondary)", marginBottom: 8 }}>
          {t.settings.pluginStore}
        </div>
        <div className="stack" style={{ marginBottom: 14 }}>
          {catalog.map((item) => {
            const settingFields = pluginSettingDefs(item.id);
            const isExpanded = expandedPluginId === item.id;
            const currentSettings = item.settings ?? {};
            return (
              <div
                key={item.id}
                style={{
                  display: "flex",
                  flexDirection: "column",
                  padding: "10px 12px",
                  borderRadius: "var(--radius-sm)",
                  background: "var(--bg-subtle)",
                  gap: 10,
                }}
              >
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: 12,
                    flexWrap: "wrap",
                  }}
                >
                  <div style={{ minWidth: 200, flex: 1 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                      <strong>{item.name}</strong>
                      <span className="badge">{item.category}</span>
                      <span className="badge">v{item.version}</span>
                    </div>
                    <div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 2 }}>
                      {item.description}
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 6, flexShrink: 0, alignItems: "center" }}>
                    {!item.installed ? (
                      <button
                        type="button"
                        className="btn btn-primary btn-sm"
                        onClick={() => runPluginAction(() => onInstallCatalogPlugin(item.id))}
                        title={t.settings.installPlugin}
                      >
                        <Plus size={13} />
                        {t.settings.installPlugin}
                      </button>
                    ) : (
                      <>
                        {settingFields.length > 0 && (
                          <button
                            type="button"
                            className={`btn btn-sm ${isExpanded ? "btn-primary" : ""}`}
                            onClick={() =>
                              setExpandedPluginId(isExpanded ? null : item.id)
                            }
                            title={t.settings.pluginSettingsBtn}
                          >
                            <SlidersHorizontal size={13} />
                            {t.settings.pluginSettingsBtn}
                            {isExpanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
                          </button>
                        )}
                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={() =>
                            runPluginAction(() => onTogglePlugin(item.id, !item.enabled))
                          }
                          title={item.enabled ? "Disable plugin" : "Enable plugin"}
                        >
                          {item.enabled ? "ON" : "OFF"}
                        </button>
                        <button
                          type="button"
                          className="icon-btn"
                          onClick={() => runPluginAction(() => onDeletePlugin(item.id))}
                          title={t.settings.uninstallPlugin}
                        >
                          <Trash2 size={14} />
                        </button>
                      </>
                    )}
                  </div>
                </div>

                {item.installed && isExpanded && settingFields.length > 0 && (
                  <div
                    className="form-grid"
                    style={{
                      paddingTop: 10,
                      borderTop: "1px solid var(--border-color)",
                    }}
                  >
                    {settingFields.map((field) => (
                      <div key={field.key} className="field">
                        <label>{field.label}</label>
                        <select
                          className="select"
                          value={currentSettings[field.key] ?? field.defaultValue}
                          onChange={(e) => {
                            const next = {
                              ...currentSettings,
                              [field.key]: e.target.value,
                            };
                            runPluginAction(() => onUpdatePluginSettings(item.id, next));
                          }}
                        >
                          {field.options.map((opt) => (
                            <option key={opt.value} value={opt.value}>
                              {opt.label}
                            </option>
                          ))}
                        </select>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            );
          })}
        </div>

        {/* Install Custom Plugin from URL or JSON file (no hidden folders needed) */}
        <div
          className="form-grid"
          style={{
            marginBottom: 14,
            padding: 12,
            borderRadius: "var(--radius-sm)",
            background: "var(--bg-subtle)",
          }}
        >
          <div className="field full">
            <label>{t.settings.installFromUrl}</label>
            <div className="input-row">
              <input
                className="input"
                placeholder="https://example.com/plugin.json"
                value={pluginUrl}
                onChange={(e) => setPluginUrl(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-sm"
                disabled={!pluginUrl.trim()}
                onClick={() =>
                  runPluginAction(async () => {
                    await onInstallPluginFromUrl(pluginUrl.trim());
                    setPluginUrl("");
                  })
                }
              >
                <Link2 size={14} />
                {t.settings.installPlugin}
              </button>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => runPluginAction(onInstallPluginFromFile)}
                title={t.settings.installFromFile}
              >
                <FileUp size={14} />
                {t.settings.installFromFile}
              </button>
            </div>
          </div>
        </div>

        {/* Webhook Alerts Config (only visible when webhook-alerts plugin is installed & enabled) */}
        {hasWebhookPlugin && (
          <div
            className="form-grid"
            style={{
              marginBottom: 14,
              padding: 12,
              borderRadius: "var(--radius-sm)",
              border: "1px solid var(--border-color)",
            }}
          >
            <div className="field">
              <label>{t.settings.webhookName}</label>
              <input
                className="input"
                placeholder="Discord Alerts"
                value={whName}
                onChange={(e) => setWhName(e.target.value)}
              />
            </div>
            <div className="field">
              <label>{t.settings.webhookUrl}</label>
              <div className="input-row">
                <input
                  className="input"
                  placeholder="https://discord.com/api/webhooks/..."
                  value={whUrl}
                  onChange={(e) => setWhUrl(e.target.value)}
                />
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={!whName.trim() || !whUrl.trim()}
                  onClick={() =>
                    runPluginAction(async () => {
                      await onCreateWebhookPlugin(whName.trim(), whUrl.trim());
                      setWhName("");
                      setWhUrl("");
                    })
                  }
                >
                  <Plus size={14} />
                  {t.settings.webhookCreate}
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Custom / Webhook Installed Plugins */}
        {plugins.filter((p) => !catalog.some((c) => c.id === p.id)).length > 0 && (
          <div className="stack" style={{ marginBottom: 10 }}>
            {plugins
              .filter((p) => !catalog.some((c) => c.id === p.id))
              .map((p) => (
                <div
                  key={p.id}
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    padding: "10px 12px",
                    borderRadius: "var(--radius-sm)",
                    background: "var(--bg-subtle)",
                    gap: 10,
                  }}
                >
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <strong>
                      {p.name} <span className="badge">v{p.version}</span>
                    </strong>
                    <div
                      style={{
                        fontSize: 12,
                        color: "var(--text-muted)",
                        overflowWrap: "anywhere",
                        wordBreak: "break-word",
                      }}
                    >
                      {p.description}
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 6, flexShrink: 0, alignItems: "center" }}>
                    {p.webhookUrl && (
                      <button
                        type="button"
                        className="btn btn-sm"
                        onClick={() => runPluginAction(() => onTestWebhookPlugin(p.id))}
                        title={t.settings.webhookTest}
                      >
                        <Send size={13} />
                        {t.settings.webhookTest}
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => runPluginAction(() => onTogglePlugin(p.id, !p.enabled))}
                    >
                      {p.enabled ? "ON" : "OFF"}
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      onClick={() => runPluginAction(() => onDeletePlugin(p.id))}
                    >
                      <Trash2 size={14} />
                    </button>
                  </div>
                </div>
              ))}
          </div>
        )}

        <div
          style={{
            fontSize: 11.5,
            color: "var(--text-muted)",
            overflowWrap: "anywhere",
            wordBreak: "break-word",
          }}
        >
          {t.settings.pluginsDir}: <code>{pluginsDir || "—"}</code>
        </div>
      </div>

      {/* Appearance & Language */}
      <div className="card">
        <div style={{ fontWeight: 600, marginBottom: 14 }}>{t.settings.general}</div>
        <div className="form-grid">
          <div className="field">
            <label>{t.settings.theme}</label>
            <select
              className="select"
              value={draft.theme}
              onChange={(e) =>
                setDraft({ ...draft, theme: e.target.value as AppSettings["theme"] })
              }
            >
              <option value="system">{t.settings.themeSystem}</option>
              <option value="light">{t.settings.themeLight}</option>
              <option value="dark">{t.settings.themeDark}</option>
            </select>
          </div>
          <div className="field">
            <label>{t.settings.language}</label>
            <select
              className="select"
              value={draft.language}
              onChange={(e) =>
                setDraft({ ...draft, language: e.target.value as Locale })
              }
            >
              <option value="en">English</option>
              <option value="ar">العربية (RTL)</option>
              <option value="es">Español</option>
            </select>
          </div>
        </div>
      </div>

      {/* Background & Long-Lasting Sessions */}
      <div className="card">
        <div style={{ fontWeight: 600, marginBottom: 14 }}>{t.settings.background}</div>
        <div className="stack">
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={draft.runInBackground}
              onChange={(e) =>
                setDraft({ ...draft, runInBackground: e.target.checked })
              }
            />
            <span>{t.settings.runInBackground}</span>
          </label>
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={draft.autostart}
              onChange={(e) => handleAutostartChange(e.target.checked)}
            />
            <span>{t.settings.autostart}</span>
          </label>
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={draft.notificationsEnabled}
              onChange={(e) =>
                setDraft({ ...draft, notificationsEnabled: e.target.checked })
              }
            />
            <span>{t.settings.notifications}</span>
          </label>
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={draft.pauseOnMetered}
              onChange={(e) =>
                setDraft({ ...draft, pauseOnMetered: e.target.checked })
              }
            />
            <span>{t.settings.pauseOnMetered}</span>
          </label>
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={draft.autoUpdate}
              onChange={(e) =>
                setDraft({ ...draft, autoUpdate: e.target.checked })
              }
            />
            <span className="label-with-hint">
              <span>{t.settings.autoUpdate}</span>
              <Hint text={t.hints.autoUpdate} />
            </span>
          </label>
          <div className="form-grid">
            <div className="field">
              <label className="label-with-hint">
                <span>{t.settings.maxRetries}</span>
                <Hint text={t.hints.retries} />
              </label>
              <input
                className="input"
                type="number"
                min={0}
                max={5}
                value={draft.maxRetries}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    maxRetries: Math.max(0, Math.min(5, Number(e.target.value) || 0)),
                  })
                }
              />
            </div>
            <div className="field">
              <label>{t.settings.retryDelaySecs}</label>
              <input
                className="input"
                type="number"
                min={10}
                max={300}
                value={draft.retryDelaySecs}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    retryDelaySecs: Math.max(10, Math.min(300, Number(e.target.value) || 30)),
                  })
                }
              />
            </div>
          </div>
          <div className="form-grid">
            <div className="field">
              <label className="label-with-hint">
                <span>{t.settings.keepaliveMins}</span>
                <Hint text={t.hints.keepalive} />
              </label>
              <input
                className="input"
                type="number"
                min={5}
                max={240}
                value={draft.sessionKeepaliveMins}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    sessionKeepaliveMins: Number(e.target.value) || 30,
                  })
                }
              />
            </div>
            <div className="field">
              <label className="label-with-hint">
                <span>{t.settings.oauthBrokerUrl}</span>
                <Hint text={t.hints.oauthBroker} />
              </label>
              <input
                className="input"
                placeholder="https://oauth.yourdomain.workers.dev"
                value={draft.oauthBrokerUrl}
                onChange={(e) =>
                  setDraft({ ...draft, oauthBrokerUrl: e.target.value })
                }
              />
            </div>
          </div>
        </div>
      </div>

      {/* Speed & Resource Limits */}
      <div className="card">
        <div style={{ fontWeight: 600, marginBottom: 14 }}>{t.settings.performance}</div>
        <div className="form-grid">
          <div className="field">
            <label>{t.settings.maxConcurrent}</label>
            <input
              className="input"
              type="number"
              min={1}
              max={16}
              value={draft.maxConcurrentJobs}
              onChange={(e) =>
                setDraft({ ...draft, maxConcurrentJobs: Number(e.target.value) || 3 })
              }
            />
          </div>
          <div className="field">
            <label className="label-with-hint">
              <span>{t.settings.defaultTransfers}</span>
              <Hint text={t.hints.threads} />
            </label>
            <input
              className="input"
              type="number"
              min={1}
              max={64}
              value={draft.defaultTransfers}
              onChange={(e) =>
                setDraft({ ...draft, defaultTransfers: Number(e.target.value) || 8 })
              }
            />
          </div>
          <div className="field">
            <label className="label-with-hint">
              <span>{t.settings.defaultCheckers}</span>
              <Hint text={t.hints.checkers} />
            </label>
            <input
              className="input"
              type="number"
              min={1}
              max={64}
              value={draft.defaultCheckers}
              onChange={(e) =>
                setDraft({ ...draft, defaultCheckers: Number(e.target.value) || 16 })
              }
            />
          </div>
          <div className="field">
            <label className="label-with-hint">
              <span>{t.settings.globalBwLimit}</span>
              <Hint text={t.hints.bwLimit} />
            </label>
            <input
              className="input"
              placeholder="e.g. 100M"
              value={draft.globalBwLimit}
              onChange={(e) => setDraft({ ...draft, globalBwLimit: e.target.value })}
            />
          </div>
        </div>
      </div>

      {/* Engine Status */}
      <div className="card">
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            marginBottom: 12,
          }}
        >
          <strong>{t.settings.engine}</strong>
          <button
            type="button"
            className="btn btn-sm"
            onClick={handleRestart}
            disabled={restarting}
            title={t.tooltips.restartEngine}
          >
            <RotateCw size={14} />
            {t.settings.restartEngine}
          </button>
        </div>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fit, minmax(170px, 1fr))",
            gap: 12,
            fontSize: 12.5,
          }}
        >
          <div style={{ minWidth: 0 }}>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.appVersion}</div>
            <strong>{daemonStatus?.appVersion ? `v${daemonStatus.appVersion}` : "—"}</strong>
          </div>
          <div style={{ minWidth: 0 }}>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.platform}</div>
            <strong style={{ textTransform: "capitalize" }}>{daemonStatus?.platform ?? "—"}</strong>
          </div>
          <div style={{ minWidth: 0 }}>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.rcloneVersion}</div>
            <strong>{daemonStatus?.rcloneVersion ?? "—"}</strong>
          </div>
          <div style={{ minWidth: 0 }}>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.uptime}</div>
            <strong>{formatDuration((daemonStatus?.uptimeSeconds ?? 0) * 1000)}</strong>
          </div>
          <div style={{ minWidth: 0 }}>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.restarts}</div>
            <strong>{daemonStatus?.restartCount ?? 0}</strong>
          </div>
          <div style={{ minWidth: 0, gridColumn: "1 / -1" }}>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.configPath}</div>
            <code
              style={{
                fontSize: 11.5,
                display: "block",
                overflowWrap: "anywhere",
                wordBreak: "break-word",
              }}
            >
              {daemonStatus?.configPath ?? "—"}
            </code>
          </div>
        </div>
      </div>
    </form>
  );
}
