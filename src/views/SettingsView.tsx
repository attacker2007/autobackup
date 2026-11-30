import React, { useState } from "react";
import { Plus, Puzzle, RotateCw, Save, Trash2 } from "lucide-react";
import { useI18n } from "../i18n";
import type { Locale } from "../i18n/locales";
import type { AppSettings, DaemonStatus, PluginManifest } from "../types";
import { formatDuration } from "../utils/format";

interface SettingsViewProps {
  settings: AppSettings;
  daemonStatus: DaemonStatus | null;
  plugins: PluginManifest[];
  pluginsDir: string;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onRestartDaemon: () => Promise<void>;
  onTogglePlugin: (id: string, enabled: boolean) => Promise<void>;
  onCreateWebhookPlugin: (name: string, url: string) => Promise<void>;
  onDeletePlugin: (id: string) => Promise<void>;
}

export function SettingsView({
  settings,
  daemonStatus,
  plugins,
  pluginsDir,
  onSaveSettings,
  onRestartDaemon,
  onTogglePlugin,
  onCreateWebhookPlugin,
  onDeletePlugin,
}: SettingsViewProps) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [saving, setSaving] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [whName, setWhName] = useState("");
  const [whUrl, setWhUrl] = useState("");

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await onSaveSettings(draft);
    } finally {
      setSaving(false);
    }
  };

  const handleRestart = async () => {
    setRestarting(true);
    try {
      await onRestartDaemon();
    } finally {
      setRestarting(false);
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

  return (
    <form onSubmit={handleSubmit} className="stack">
      <div className="page-header" style={{ marginBottom: 4 }}>
        <div>
          <h1 className="page-title">{t.settings.title}</h1>
          <p className="page-subtitle">{t.settings.subtitle}</p>
        </div>
        <button type="submit" className="btn btn-primary" disabled={saving}>
          <Save size={15} />
          {saving ? t.common.loading : t.settings.save}
        </button>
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
          <div className="form-grid">
            <div className="field">
              <label>{t.settings.keepaliveMins}</label>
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
              <label>{t.settings.oauthBrokerUrl}</label>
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
            <label>{t.settings.defaultTransfers}</label>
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
            <label>{t.settings.defaultCheckers}</label>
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
            <label>{t.settings.globalBwLimit}</label>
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
          >
            <RotateCw size={14} />
            {t.settings.restartEngine}
          </button>
        </div>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))",
            gap: 10,
            fontSize: 12.5,
          }}
        >
          <div>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.rcloneVersion}</div>
            <strong>{daemonStatus?.rcloneVersion ?? "—"}</strong>
          </div>
          <div>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.uptime}</div>
            <strong>{formatDuration((daemonStatus?.uptimeSeconds ?? 0) * 1000)}</strong>
          </div>
          <div>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.restarts}</div>
            <strong>{daemonStatus?.restartCount ?? 0}</strong>
          </div>
          <div>
            <div style={{ color: "var(--text-muted)" }}>{t.settings.configPath}</div>
            <code style={{ fontSize: 11.5 }}>{daemonStatus?.configPath ?? "—"}</code>
          </div>
        </div>
      </div>

      {/* Plugin Host */}
      <div className="card">
        <div style={{ display: "flex", alignItems: "center", gap: 8, marginBottom: 6 }}>
          <Puzzle size={16} />
          <strong>{t.settings.plugins}</strong>
        </div>
        <p style={{ margin: "0 0 10px", fontSize: 12.5, color: "var(--text-muted)" }}>
          {t.settings.pluginsDesc}
        </p>
        <div style={{ fontSize: 12, color: "var(--text-muted)", marginBottom: 12 }}>
          {t.settings.pluginsDir}: <code>{pluginsDir || "—"}</code>
        </div>
        <div
          className="form-grid"
          style={{
            marginBottom: 14,
            padding: 12,
            borderRadius: "var(--radius-sm)",
            background: "var(--bg-subtle)",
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
                onClick={async () => {
                  await onCreateWebhookPlugin(whName.trim(), whUrl.trim());
                  setWhName("");
                  setWhUrl("");
                }}
              >
                <Plus size={14} />
                {t.settings.webhookCreate}
              </button>
            </div>
          </div>
        </div>
        {plugins.length === 0 ? (
          <div style={{ fontSize: 13, color: "var(--text-muted)" }}>
            {t.settings.noPlugins}
          </div>
        ) : (
          <div className="stack">
            {plugins.map((p) => (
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
                <div style={{ minWidth: 0 }}>
                  <strong>
                    {p.name} <span className="badge">v{p.version}</span>
                  </strong>
                  <div
                    style={{
                      fontSize: 12,
                      color: "var(--text-muted)",
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                    }}
                  >
                    {p.description}
                  </div>
                </div>
                <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => onTogglePlugin(p.id, !p.enabled)}
                  >
                    {p.enabled ? "ON" : "OFF"}
                  </button>
                  <button
                    type="button"
                    className="icon-btn"
                    onClick={() => onDeletePlugin(p.id)}
                  >
                    <Trash2 size={14} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </form>
  );
}
