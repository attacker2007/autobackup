import React, { useState } from "react";
import {
  CheckCircle2,
  Cloud,
  ExternalLink,
  Plus,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { api } from "../api";
import { useI18n } from "../i18n";
import type { ServiceRemote } from "../types";
import { formatBytes, formatTimestamp } from "../utils/format";

interface ServicesViewProps {
  services: ServiceRemote[];
  loading: boolean;
  onRefresh: () => Promise<void>;
  onNotify: (msg: string) => void;
}

const PROVIDERS = [
  { id: "drive", label: "Google Drive", auth: "oauth" },
  { id: "onedrive", label: "Microsoft OneDrive", auth: "oauth" },
  { id: "dropbox", label: "Dropbox", auth: "oauth" },
  { id: "pcloud", label: "pCloud", auth: "oauth" },
  { id: "box", label: "Box", auth: "oauth" },
  { id: "s3", label: "Amazon S3 / R2 / MinIO", auth: "s3" },
  { id: "webdav", label: "WebDAV / TeraBox", auth: "webdav" },
  { id: "sftp", label: "SFTP / SSH", auth: "sftp" },
  { id: "mega", label: "MEGA", auth: "userpass" },
] as const;

export function ServicesView({
  services,
  loading,
  onRefresh,
  onNotify,
}: ServicesViewProps) {
  const { t, locale } = useI18n();
  const [modalOpen, setModalOpen] = useState(false);
  const [name, setName] = useState("");
  const [provider, setProvider] = useState<string>("drive");
  const [params, setParams] = useState<Record<string, string>>({});
  const [authorizing, setAuthorizing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [refreshingAll, setRefreshingAll] = useState(false);
  const [checkingName, setCheckingName] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const selectedProvider = PROVIDERS.find((p) => p.id === provider) ?? PROVIDERS[0];

  const handleOAuth = async () => {
    setAuthorizing(true);
    setError(null);
    try {
      const token = await api.authorizeServiceOAuth(provider);
      setParams((prev) => ({ ...prev, token }));
    } catch (err) {
      setError(String(err));
    } finally {
      setAuthorizing(false);
    }
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await api.createService({
        name: name.trim(),
        providerType: provider,
        parameters: params,
      });
      setModalOpen(false);
      setName("");
      setParams({});
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleImport = async () => {
    try {
      const file = await api.pickConfFile();
      if (!file) return;
      const count = await api.importRcloneConfig(file);
      onNotify(`${t.services.importedCount}: ${count}`);
      await onRefresh();
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    }
  };

  const handleRefreshAll = async () => {
    setRefreshingAll(true);
    try {
      await api.refreshAllSessions();
      await onRefresh();
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    } finally {
      setRefreshingAll(false);
    }
  };

  const handleCheck = async (svcName: string) => {
    setCheckingName(svcName);
    try {
      await api.checkServiceSession(svcName);
      await onRefresh();
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    } finally {
      setCheckingName(null);
    }
  };

  const handleDelete = async (svcName: string) => {
    if (!window.confirm(t.services.confirmDelete)) return;
    try {
      await api.deleteService(svcName);
      await onRefresh();
    } catch (err) {
      onNotify(`${t.common.error}: ${String(err)}`);
    }
  };

  const healthBadge = (status: ServiceRemote["health"]["status"]) => {
    if (status === "healthy") return "badge badge-success";
    if (status === "refreshing") return "badge badge-accent";
    if (status === "auth_required") return "badge badge-danger";
    if (status === "offline") return "badge badge-warning";
    return "badge";
  };

  return (
    <div>
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.services.title}</h1>
          <p className="page-subtitle">{t.services.subtitle}</p>
        </div>
        <div className="header-actions">
          <button
            className="btn"
            onClick={handleRefreshAll}
            disabled={refreshingAll || loading}
          >
            <RefreshCw size={15} />
            {t.services.refreshAll}
          </button>
          <button className="btn" onClick={handleImport}>
            <Upload size={15} />
            {t.services.importConfig}
          </button>
          <button
            className="btn btn-primary"
            onClick={() => {
              setError(null);
              setModalOpen(true);
            }}
          >
            <Plus size={15} />
            {t.services.addService}
          </button>
        </div>
      </div>

      {services.length === 0 ? (
        <div className="card empty-state">
          <Cloud size={32} />
          <h3>{t.services.emptyTitle}</h3>
          <p>{t.services.emptyDesc}</p>
          <div style={{ display: "flex", gap: 8, marginTop: 6 }}>
            <button className="btn" onClick={handleImport}>
              <Upload size={15} />
              {t.services.importConfig}
            </button>
            <button className="btn btn-primary" onClick={() => setModalOpen(true)}>
              <Plus size={15} />
              {t.services.addService}
            </button>
          </div>
        </div>
      ) : (
        <div className="grid-2">
          {services.map((svc) => {
            const pct =
              svc.health.usedBytes && svc.health.totalBytes && svc.health.totalBytes > 0
                ? Math.min(100, (svc.health.usedBytes / svc.health.totalBytes) * 100)
                : null;

            return (
              <div key={svc.name} className="card stack">
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "flex-start",
                    gap: 10,
                  }}
                >
                  <div>
                    <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                      <strong style={{ fontSize: 15 }}>{svc.name}</strong>
                      <span className="badge">{svc.providerType}</span>
                    </div>
                    <div style={{ marginTop: 6 }}>
                      <span className={healthBadge(svc.health.status)}>
                        {svc.health.status === "healthy" ? (
                          <CheckCircle2 size={12} />
                        ) : (
                          <ShieldAlert size={12} />
                        )}
                        {t.status[svc.health.status] ?? svc.health.status}
                      </span>
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 6 }}>
                    <button
                      className="btn btn-sm"
                      onClick={() => handleCheck(svc.name)}
                      disabled={checkingName === svc.name}
                    >
                      <RefreshCw size={13} />
                      {t.services.testSession}
                    </button>
                    <button
                      className="icon-btn"
                      onClick={() => handleDelete(svc.name)}
                      aria-label={t.services.remove}
                    >
                      <Trash2 size={14} />
                    </button>
                  </div>
                </div>

                {pct !== null && (
                  <div>
                    <div
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        fontSize: 12,
                        color: "var(--text-muted)",
                        marginBottom: 4,
                      }}
                    >
                      <span>{t.services.storageUsed}</span>
                      <span>
                        {formatBytes(svc.health.usedBytes ?? 0)} /{" "}
                        {formatBytes(svc.health.totalBytes ?? 0)}
                      </span>
                    </div>
                    <div className="progress-track">
                      <div className="progress-fill" style={{ width: `${pct}%` }} />
                    </div>
                  </div>
                )}

                {svc.health.message && (
                  <div style={{ fontSize: 12, color: "var(--danger)" }}>
                    {svc.health.message}
                  </div>
                )}

                <div style={{ fontSize: 12, color: "var(--text-muted)" }}>
                  {t.services.lastChecked}: {formatTimestamp(svc.health.lastChecked, locale)}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Add Service Modal */}
      {modalOpen && (
        <div className="modal-backdrop" onClick={() => setModalOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">{t.services.addService}</h2>
              <button className="icon-btn" onClick={() => setModalOpen(false)}>
                <X size={16} />
              </button>
            </div>

            {error && <div className="alert-banner">{error}</div>}

            <form onSubmit={handleSave}>
              <div className="form-grid">
                <div className="field">
                  <label>{t.services.serviceName}</label>
                  <input
                    className="input"
                    required
                    pattern="[A-Za-z0-9_-]+"
                    placeholder={t.services.serviceNamePlaceholder}
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                  />
                </div>

                <div className="field">
                  <label>{t.services.provider}</label>
                  <select
                    className="select"
                    value={provider}
                    onChange={(e) => {
                      setProvider(e.target.value);
                      setParams({});
                    }}
                  >
                    {PROVIDERS.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.label}
                      </option>
                    ))}
                  </select>
                </div>

                {selectedProvider.auth === "oauth" && (
                  <>
                    <div className="field full">
                      <button
                        type="button"
                        className="btn"
                        onClick={handleOAuth}
                        disabled={authorizing}
                      >
                        <ExternalLink size={15} />
                        {authorizing ? t.services.authorizing : t.services.authorizeOAuth}
                      </button>
                    </div>
                    <div className="field full">
                      <label>{t.services.oauthToken}</label>
                      <textarea
                        className="textarea"
                        rows={3}
                        required
                        placeholder='{"access_token":"...","refresh_token":"..."}'
                        value={params.token ?? ""}
                        onChange={(e) => setParams({ ...params, token: e.target.value })}
                      />
                    </div>
                  </>
                )}

                {selectedProvider.auth === "s3" && (
                  <>
                    <div className="field">
                      <label>{t.services.accessKey}</label>
                      <input
                        className="input"
                        required
                        value={params.access_key_id ?? ""}
                        onChange={(e) =>
                          setParams({ ...params, access_key_id: e.target.value })
                        }
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.secretKey}</label>
                      <input
                        className="input"
                        type="password"
                        required
                        value={params.secret_access_key ?? ""}
                        onChange={(e) =>
                          setParams({ ...params, secret_access_key: e.target.value })
                        }
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.endpoint}</label>
                      <input
                        className="input"
                        placeholder="https://..."
                        value={params.endpoint ?? ""}
                        onChange={(e) => setParams({ ...params, endpoint: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.region}</label>
                      <input
                        className="input"
                        placeholder="us-east-1"
                        value={params.region ?? ""}
                        onChange={(e) => setParams({ ...params, region: e.target.value })}
                      />
                    </div>
                  </>
                )}

                {selectedProvider.auth === "webdav" && (
                  <>
                    <div className="field full">
                      <label>{t.services.url}</label>
                      <input
                        className="input"
                        required
                        placeholder="https://..."
                        value={params.url ?? ""}
                        onChange={(e) => setParams({ ...params, url: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.username}</label>
                      <input
                        className="input"
                        value={params.user ?? ""}
                        onChange={(e) => setParams({ ...params, user: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.password}</label>
                      <input
                        className="input"
                        type="password"
                        value={params.pass ?? ""}
                        onChange={(e) => setParams({ ...params, pass: e.target.value })}
                      />
                    </div>
                  </>
                )}

                {selectedProvider.auth === "sftp" && (
                  <>
                    <div className="field">
                      <label>{t.services.host}</label>
                      <input
                        className="input"
                        required
                        value={params.host ?? ""}
                        onChange={(e) => setParams({ ...params, host: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.port}</label>
                      <input
                        className="input"
                        placeholder="22"
                        value={params.port ?? "22"}
                        onChange={(e) => setParams({ ...params, port: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.username}</label>
                      <input
                        className="input"
                        required
                        value={params.user ?? ""}
                        onChange={(e) => setParams({ ...params, user: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.password}</label>
                      <input
                        className="input"
                        type="password"
                        value={params.pass ?? ""}
                        onChange={(e) => setParams({ ...params, pass: e.target.value })}
                      />
                    </div>
                  </>
                )}

                {selectedProvider.auth === "userpass" && (
                  <>
                    <div className="field">
                      <label>{t.services.username}</label>
                      <input
                        className="input"
                        required
                        value={params.user ?? ""}
                        onChange={(e) => setParams({ ...params, user: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.password}</label>
                      <input
                        className="input"
                        type="password"
                        required
                        value={params.pass ?? ""}
                        onChange={(e) => setParams({ ...params, pass: e.target.value })}
                      />
                    </div>
                  </>
                )}
              </div>

              <div className="modal-footer">
                <button
                  type="button"
                  className="btn"
                  onClick={() => setModalOpen(false)}
                >
                  {t.services.cancel}
                </button>
                <button type="submit" className="btn btn-primary" disabled={saving}>
                  {saving ? t.common.loading : t.services.save}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
}
