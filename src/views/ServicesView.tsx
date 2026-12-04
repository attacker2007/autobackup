import React, { useState } from "react";
import {
  CheckCircle2,
  Cloud,
  CloudCog,
  Copy,
  Download,
  ExternalLink,
  Lock,
  Pencil,
  Plus,
  QrCode,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { api } from "../api";
import { ActionMenu, type ActionMenuItem } from "../components/ActionMenu";
import { ErrorCard } from "../components/ErrorCard";
import { Hint } from "../components/Hint";
import { useI18n } from "../i18n";
import type { CreateCryptInput, PairingExport, ServiceRemote } from "../types";
import { formatBytes, formatTimestamp } from "../utils/format";

interface ServicesViewProps {
  services: ServiceRemote[];
  loading: boolean;
  enabledPlugins: Set<string>;
  onRefresh: () => Promise<void>;
  onNotify: (msg: string) => void;
}

interface ProviderPreset {
  id: string;
  rcloneType: string;
  label: string;
  auth: "oauth" | "s3" | "webdav" | "sftp" | "userpass";
  defaults?: Record<string, string>;
}

const PROVIDERS: ProviderPreset[] = [
  { id: "drive", rcloneType: "drive", label: "Google Drive", auth: "oauth" },
  { id: "onedrive", rcloneType: "onedrive", label: "Microsoft OneDrive", auth: "oauth" },
  { id: "dropbox", rcloneType: "dropbox", label: "Dropbox", auth: "oauth" },
  {
    id: "pcloud",
    rcloneType: "pcloud",
    label: "pCloud (OAuth — US / EU)",
    auth: "oauth",
    defaults: { hostname: "api.pcloud.com" },
  },
  {
    id: "pcloud_webdav",
    rcloneType: "webdav",
    label: "pCloud (WebDAV — Zero-OAuth)",
    auth: "webdav",
    defaults: { vendor: "other", url: "https://ewebdav.pcloud.com" },
  },
  { id: "box", rcloneType: "box", label: "Box", auth: "oauth" },
  {
    id: "r2",
    rcloneType: "s3",
    label: "Cloudflare R2 (Zero-OAuth S3)",
    auth: "s3",
    defaults: { provider: "Cloudflare", region: "auto", acl: "private" },
  },
  {
    id: "b2s3",
    rcloneType: "s3",
    label: "Backblaze B2 (Zero-OAuth S3)",
    auth: "s3",
    defaults: { provider: "Other", region: "us-west-004" },
  },
  {
    id: "s3",
    rcloneType: "s3",
    label: "Amazon S3 / MinIO / Wasabi",
    auth: "s3",
    defaults: { provider: "AWS", region: "us-east-1" },
  },
  {
    id: "nextcloud",
    rcloneType: "webdav",
    label: "Nextcloud / ownCloud (WebDAV)",
    auth: "webdav",
    defaults: { vendor: "nextcloud" },
  },
  {
    id: "webdav",
    rcloneType: "webdav",
    label: "WebDAV / Koofr / Synology / TeraBox",
    auth: "webdav",
    defaults: { vendor: "other" },
  },
  { id: "sftp", rcloneType: "sftp", label: "SFTP / SSH / Tailscale", auth: "sftp" },
  { id: "mega", rcloneType: "mega", label: "MEGA", auth: "userpass" },
];

export function ServicesView({
  services,
  loading,
  enabledPlugins,
  onRefresh,
  onNotify,
}: ServicesViewProps) {
  const { t, locale } = useI18n();
  const hasVaultPlugin = enabledPlugins.has("crypt-vault");
  const hasPairingPlugin = enabledPlugins.has("qr-device-pairing");
  const hasCloudSyncPlugin = enabledPlugins.has("cloud-config-sync");
  const [modalOpen, setModalOpen] = useState(false);
  const [vaultOpen, setVaultOpen] = useState(false);
  const [pairOpen, setPairOpen] = useState(false);
  const [syncOpen, setSyncOpen] = useState(false);
  const [syncHub, setSyncHub] = useState("");
  const [syncPass, setSyncPass] = useState("");

  const [name, setName] = useState("");
  const [providerId, setProviderId] = useState<string>("drive");
  const [params, setParams] = useState<Record<string, string>>({});
  const [authorizing, setAuthorizing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [refreshingAll, setRefreshingAll] = useState(false);
  const [checkingName, setCheckingName] = useState<string | null>(null);
  const [renameTarget, setRenameTarget] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [error, setError] = useState<string | null>(null);

  // Encrypted Crypt Vault state
  const [vaultForm, setVaultForm] = useState<CreateCryptInput>({
    name: "",
    baseRemote: "",
    basePath: "AutoBackupVault",
    password: "",
    salt: "",
    filenameEncryption: "standard",
  });

  // QR Pairing state
  const [pairTab, setPairTab] = useState<"export" | "import">("export");
  const [pairPin, setPairPin] = useState("");
  const [pairExport, setPairExport] = useState<PairingExport | null>(null);
  const [pairImportCode, setPairImportCode] = useState("");

  const selectedProvider =
    PROVIDERS.find((p) => p.id === providerId) ?? PROVIDERS[0];

  const handleOAuth = async () => {
    setAuthorizing(true);
    setError(null);
    try {
      const token = await api.authorizeServicePkce({
        providerType: selectedProvider.rcloneType,
        clientId: params.client_id || undefined,
        clientSecret: params.client_secret || undefined,
        hostname: params.hostname || selectedProvider.defaults?.hostname || undefined,
      });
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
        providerType: selectedProvider.rcloneType,
        parameters: { ...(selectedProvider.defaults ?? {}), ...params },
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

  const handleCreateVault = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await api.createCryptVault(vaultForm);
      setVaultOpen(false);
      setVaultForm({
        name: "",
        baseRemote: services[0]?.name ?? "",
        basePath: "AutoBackupVault",
        password: "",
        salt: "",
        filenameEncryption: "standard",
      });
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleGeneratePairing = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      const res = await api.exportPairing(pairPin);
      setPairExport(res);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleImportPairing = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      const count = await api.importPairing(pairImportCode, pairPin);
      onNotify(`${t.services.importedCount}: ${count}`);
      setPairOpen(false);
      setPairImportCode("");
      setPairPin("");
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleSyncPush = async () => {
    setSaving(true);
    setError(null);
    try {
      const count = await api.syncServicesPush(syncHub, syncPass);
      onNotify(`${t.services.syncPushed} (${count})`);
      setSyncOpen(false);
      setSyncPass("");
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleSyncPull = async () => {
    setSaving(true);
    setError(null);
    try {
      const count = await api.syncServicesPull(syncHub, syncPass);
      onNotify(`${t.services.syncPulled}: ${count}`);
      setSyncOpen(false);
      setSyncPass("");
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

  const handleRenameSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!renameTarget) return;
    setSaving(true);
    setError(null);
    try {
      await api.renameService(renameTarget, renameValue.trim());
      onNotify(`${t.services.renamed}: ${renameValue.trim()}`);
      setRenameTarget(null);
      setRenameValue("");
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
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
            title={t.tooltips.refreshAllSessions}
          >
            <RefreshCw size={15} />
            {t.services.refreshAll}
          </button>
          <button
            className="btn btn-primary"
            onClick={() => {
              setError(null);
              setModalOpen(true);
            }}
            title={t.tooltips.addService}
          >
            <Plus size={15} />
            {t.services.addService}
          </button>
          <ActionMenu
            label={t.common.more}
            items={[
              {
                label: t.services.importConfig,
                title: t.tooltips.importConfig,
                icon: <Upload size={14} />,
                onClick: handleImport,
              },
              ...(hasCloudSyncPlugin && services.length > 0
                ? [
                    {
                      label: t.services.syncDevices,
                      icon: <CloudCog size={14} />,
                      onClick: () => {
                        setError(null);
                        setSyncHub((prev) => prev || services[0]?.name || "");
                        setSyncOpen(true);
                      },
                    } as ActionMenuItem,
                  ]
                : []),
              ...(hasPairingPlugin
                ? [
                    {
                      label: t.services.pairDevices,
                      title: t.tooltips.pairDevices,
                      icon: <QrCode size={14} />,
                      onClick: () => {
                        setError(null);
                        setPairExport(null);
                        setPairOpen(true);
                      },
                    } as ActionMenuItem,
                  ]
                : []),
              ...(hasVaultPlugin && services.length > 0
                ? [
                    {
                      label: t.services.addVault,
                      title: t.tooltips.addVault,
                      icon: <Lock size={14} />,
                      onClick: () => {
                        setError(null);
                        setVaultForm((prev) => ({
                          ...prev,
                          baseRemote: prev.baseRemote || services[0]?.name || "",
                        }));
                        setVaultOpen(true);
                      },
                    } as ActionMenuItem,
                  ]
                : []),
            ]}
          />
        </div>
      </div>

      {services.length === 0 ? (
        <div className="card empty-state">
          <Cloud size={32} />
          <h3>{t.services.emptyTitle}</h3>
          <p>{t.services.emptyDesc}</p>
          <div style={{ display: "flex", gap: 8, marginTop: 6, flexWrap: "wrap", justifyContent: "center" }}>
            <button className="btn" onClick={handleImport} title={t.tooltips.importConfig}>
              <Upload size={15} />
              {t.services.importConfig}
            </button>
            {hasPairingPlugin && (
              <button
                className="btn"
                onClick={() => {
                  setPairTab("import");
                  setError(null);
                  setPairOpen(true);
                }}
                title={t.tooltips.pairDevices}
              >
                <QrCode size={15} />
                {t.services.pairDevices}
              </button>
            )}
            <button className="btn btn-primary" onClick={() => setModalOpen(true)} title={t.tooltips.addService}>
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
                      <span className="badge">
                        {svc.providerType === "crypt" ? <Lock size={11} /> : null}
                        {svc.providerType}
                      </span>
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
                      title={t.tooltips.testSession}
                    >
                      <RefreshCw size={13} />
                      {t.services.testSession}
                    </button>
                    <button
                      className="icon-btn"
                      onClick={() => {
                        setError(null);
                        setRenameTarget(svc.name);
                        setRenameValue(svc.name);
                      }}
                      title={t.tooltips.renameService}
                      aria-label={t.services.rename}
                    >
                      <Pencil size={14} />
                    </button>
                    <button
                      className="icon-btn"
                      onClick={() => handleDelete(svc.name)}
                      title={t.tooltips.removeService}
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

      {/* Rename Service Modal */}
      {renameTarget && (
        <div className="modal-backdrop" onClick={() => setRenameTarget(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">{t.services.renameTitle}</h2>
              <button className="icon-btn" onClick={() => setRenameTarget(null)}>
                <X size={16} />
              </button>
            </div>
            <ErrorCard error={error} onDismiss={() => setError(null)} />
            <form onSubmit={handleRenameSubmit}>
              <div className="field">
                <label>{t.services.newServiceName}</label>
                <input
                  className="input"
                  required
                  autoFocus
                  value={renameValue}
                  onChange={(e) => setRenameValue(e.target.value)}
                />
              </div>
              <div className="modal-footer">
                <button
                  type="button"
                  className="btn"
                  onClick={() => setRenameTarget(null)}
                >
                  {t.services.cancel}
                </button>
                <button
                  type="submit"
                  className="btn btn-primary"
                  disabled={saving || !renameValue.trim()}
                >
                  {saving ? t.common.loading : t.services.rename}
                </button>
              </div>
            </form>
          </div>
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

            <ErrorCard error={error} onDismiss={() => setError(null)} />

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
                    value={providerId}
                    onChange={(e) => {
                      setProviderId(e.target.value);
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
                    {selectedProvider.rcloneType === "pcloud" && (
                      <div className="field full">
                        <label>{t.services.pcloudRegion}</label>
                        <select
                          className="select"
                          value={params.hostname ?? "api.pcloud.com"}
                          onChange={(e) =>
                            setParams({ ...params, hostname: e.target.value })
                          }
                        >
                          <option value="api.pcloud.com">United States (api.pcloud.com)</option>
                          <option value="eapi.pcloud.com">Europe (eapi.pcloud.com)</option>
                        </select>
                      </div>
                    )}
                    <div className="field">
                      <label className="label-with-hint">
                        <span>{t.services.customClientId}</span>
                        <Hint text={t.hints.customClientId} />
                      </label>
                      <input
                        className="input"
                        value={params.client_id ?? ""}
                        onChange={(e) =>
                          setParams({ ...params, client_id: e.target.value })
                        }
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.customClientSecret}</label>
                      <input
                        className="input"
                        type="password"
                        value={params.client_secret ?? ""}
                        onChange={(e) =>
                          setParams({ ...params, client_secret: e.target.value })
                        }
                      />
                    </div>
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
                        placeholder="https://<account>.r2.cloudflarestorage.com"
                        value={params.endpoint ?? ""}
                        onChange={(e) => setParams({ ...params, endpoint: e.target.value })}
                      />
                    </div>
                    <div className="field">
                      <label>{t.services.region}</label>
                      <input
                        className="input"
                        placeholder={selectedProvider.defaults?.region ?? "auto"}
                        value={params.region ?? selectedProvider.defaults?.region ?? ""}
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
                        placeholder="https://cloud.example.com/remote.php/dav/files/user/"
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

      {/* Zero-Knowledge Encrypted Vault Modal */}
      {vaultOpen && (
        <div className="modal-backdrop" onClick={() => setVaultOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">{t.services.vaultTitle}</h2>
              <button className="icon-btn" onClick={() => setVaultOpen(false)}>
                <X size={16} />
              </button>
            </div>
            <ErrorCard error={error} onDismiss={() => setError(null)} />
            <form onSubmit={handleCreateVault}>
              <div className="form-grid">
                <div className="field">
                  <label>{t.services.serviceName}</label>
                  <input
                    className="input"
                    required
                    pattern="[A-Za-z0-9_-]+"
                    placeholder="gdrive-vault"
                    value={vaultForm.name}
                    onChange={(e) => setVaultForm({ ...vaultForm, name: e.target.value })}
                  />
                </div>
                <div className="field">
                  <label>{t.services.vaultBaseRemote}</label>
                  <select
                    className="select"
                    value={vaultForm.baseRemote}
                    onChange={(e) =>
                      setVaultForm({ ...vaultForm, baseRemote: e.target.value })
                    }
                  >
                    {services.map((s) => (
                      <option key={s.name} value={s.name}>
                        {s.name} ({s.providerType})
                      </option>
                    ))}
                  </select>
                </div>
                <div className="field">
                  <label>{t.services.vaultBasePath}</label>
                  <input
                    className="input"
                    required
                    value={vaultForm.basePath}
                    onChange={(e) =>
                      setVaultForm({ ...vaultForm, basePath: e.target.value })
                    }
                  />
                </div>
                <div className="field">
                  <label className="label-with-hint">
                    <span>{t.services.vaultFilenameEnc}</span>
                    <Hint text={t.hints.filenameEnc} />
                  </label>
                  <select
                    className="select"
                    value={vaultForm.filenameEncryption}
                    onChange={(e) =>
                      setVaultForm({
                        ...vaultForm,
                        filenameEncryption: e.target.value as CreateCryptInput["filenameEncryption"],
                      })
                    }
                  >
                    <option value="standard">standard</option>
                    <option value="obfuscate">obfuscate</option>
                    <option value="off">off</option>
                  </select>
                </div>
                <div className="field">
                  <label>{t.services.vaultPassword}</label>
                  <input
                    className="input"
                    type="password"
                    required
                    minLength={6}
                    value={vaultForm.password}
                    onChange={(e) =>
                      setVaultForm({ ...vaultForm, password: e.target.value })
                    }
                  />
                </div>
                <div className="field">
                  <label>{t.services.vaultSalt}</label>
                  <input
                    className="input"
                    type="password"
                    value={vaultForm.salt ?? ""}
                    onChange={(e) => setVaultForm({ ...vaultForm, salt: e.target.value })}
                  />
                </div>
              </div>
              <div className="modal-footer">
                <button type="button" className="btn" onClick={() => setVaultOpen(false)}>
                  {t.services.cancel}
                </button>
                <button type="submit" className="btn btn-primary" disabled={saving}>
                  {saving ? t.common.loading : t.services.addVault}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Desktop <-> Android Encrypted QR Pairing Modal */}
      {pairOpen && (
        <div className="modal-backdrop" onClick={() => setPairOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">{t.services.pairTitle}</h2>
              <button className="icon-btn" onClick={() => setPairOpen(false)}>
                <X size={16} />
              </button>
            </div>
            <div style={{ display: "flex", gap: 8, marginBottom: 14 }}>
              <button
                type="button"
                className={`btn btn-sm ${pairTab === "export" ? "btn-primary" : ""}`}
                onClick={() => {
                  setPairTab("export");
                  setError(null);
                }}
              >
                {t.services.pairExportTab}
              </button>
              <button
                type="button"
                className={`btn btn-sm ${pairTab === "import" ? "btn-primary" : ""}`}
                onClick={() => {
                  setPairTab("import");
                  setError(null);
                }}
              >
                {t.services.pairImportTab}
              </button>
            </div>

            <ErrorCard error={error} onDismiss={() => setError(null)} />

            {pairTab === "export" ? (
              <form onSubmit={handleGeneratePairing} className="stack">
                <div className="field">
                  <label>{t.services.pairPin}</label>
                  <input
                    className="input"
                    type="password"
                    required
                    minLength={4}
                    value={pairPin}
                    onChange={(e) => setPairPin(e.target.value)}
                  />
                </div>
                <button type="submit" className="btn btn-primary" disabled={saving}>
                  <QrCode size={15} />
                  {t.services.pairGenerate}
                </button>
                {pairExport && (
                  <div className="stack" style={{ alignItems: "center", marginTop: 8 }}>
                    {pairExport.qrSvg && (
                      <div
                        style={{
                          background: "#ffffff",
                          padding: 12,
                          borderRadius: 12,
                          border: "1px solid var(--border-color)",
                        }}
                        dangerouslySetInnerHTML={{ __html: pairExport.qrSvg }}
                      />
                    )}
                    <div className="input-row" style={{ width: "100%" }}>
                      <input className="input" readOnly value={pairExport.payload} />
                      <button
                        type="button"
                        className="btn"
                        onClick={() => {
                          navigator.clipboard?.writeText(pairExport.payload);
                          onNotify(t.services.pairCopied);
                        }}
                      >
                        <Copy size={14} />
                      </button>
                    </div>
                  </div>
                )}
              </form>
            ) : (
              <form onSubmit={handleImportPairing} className="stack">
                <div className="field">
                  <label>{t.services.pairCode}</label>
                  <textarea
                    className="textarea"
                    rows={3}
                    required
                    placeholder="AB3:..."
                    value={pairImportCode}
                    onChange={(e) => setPairImportCode(e.target.value)}
                  />
                </div>
                <div className="field">
                  <label>{t.services.pairPin}</label>
                  <input
                    className="input"
                    type="password"
                    required
                    minLength={4}
                    value={pairPin}
                    onChange={(e) => setPairPin(e.target.value)}
                  />
                </div>
                <div className="modal-footer">
                  <button type="button" className="btn" onClick={() => setPairOpen(false)}>
                    {t.services.cancel}
                  </button>
                  <button type="submit" className="btn btn-primary" disabled={saving}>
                    {saving ? t.common.loading : t.services.pairImportBtn}
                  </button>
                </div>
              </form>
            )}
          </div>
        </div>
      )}
      {/* Encrypted Multi-Device Config Sync Modal (cloud-config-sync plugin) */}
      {syncOpen && (
        <div className="modal-backdrop" onClick={() => setSyncOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">{t.services.syncTitle}</h2>
              <button className="icon-btn" onClick={() => setSyncOpen(false)}>
                <X size={16} />
              </button>
            </div>
            <ErrorCard error={error} onDismiss={() => setError(null)} />
            <div className="stack">
              <div className="field">
                <label>{t.services.syncHub}</label>
                <select
                  className="select"
                  value={syncHub}
                  onChange={(e) => setSyncHub(e.target.value)}
                >
                  {services.map((s) => (
                    <option key={s.name} value={s.name}>
                      {s.name} ({s.providerType})
                    </option>
                  ))}
                </select>
              </div>
              <div className="field">
                <label>{t.services.syncPassphrase}</label>
                <input
                  className="input"
                  type="password"
                  minLength={6}
                  value={syncPass}
                  onChange={(e) => setSyncPass(e.target.value)}
                />
              </div>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 4 }}>
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={saving || !syncHub || syncPass.length < 6}
                  onClick={handleSyncPush}
                >
                  <Upload size={14} />
                  {t.services.syncPush}
                </button>
                <button
                  type="button"
                  className="btn"
                  disabled={saving || !syncHub || syncPass.length < 6}
                  onClick={handleSyncPull}
                >
                  <Download size={14} />
                  {t.services.syncPull}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
