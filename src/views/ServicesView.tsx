import React, { useEffect, useRef, useState } from "react";
import {
  ArrowUp,
  Camera,
  Check,
  CheckCircle2,
  Cloud,
  CloudCog,
  Copy,
  Download,
  ExternalLink,
  FileText,
  Folder,
  FolderDown,
  Lock,
  Pencil,
  Plus,
  QrCode,
  Radio,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Upload,
  Wifi,
  X,
} from "lucide-react";
import { api } from "../api";
import { ActionMenu, type ActionMenuItem } from "../components/ActionMenu";
import { ErrorCard } from "../components/ErrorCard";
import { Hint } from "../components/Hint";
import { useI18n } from "../i18n";
import type {
  CreateCryptInput,
  LocalDirListing,
  NearbyDevice,
  NearbyShareInfo,
  PairingExport,
  RemoteEntry,
  ServiceRemote,
} from "../types";
import { formatBytes, formatTimestamp } from "../utils/format";

interface ServicesViewProps {
  services: ServiceRemote[];
  loading: boolean;
  enabledPlugins: Set<string>;
  platform?: string;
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
  platform,
  onRefresh,
  onNotify,
}: ServicesViewProps) {
  const { t, locale } = useI18n();
  const hasVaultPlugin = enabledPlugins.has("crypt-vault");
  const hasPairingPlugin =
    enabledPlugins.has("device-sync-hub") || enabledPlugins.has("qr-device-pairing");
  const hasCloudSyncPlugin =
    enabledPlugins.has("device-sync-hub") || enabledPlugins.has("cloud-config-sync");
  const hasExplorerPlugin = enabledPlugins.has("cloud-explorer");
  const isAndroid = platform === "android" || /android/i.test(navigator.userAgent);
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
  const [explorer, setExplorer] = useState<{
    remote: string;
    path: string;
    entries: RemoteEntry[];
    loading: boolean;
    downloadingPath: string | null;
    error: string | null;
  } | null>(null);
  const [localPicker, setLocalPicker] = useState<{
    listing: LocalDirListing | null;
    loading: boolean;
    error: string | null;
    pendingDownload: { remote: string; remotePath: string; isDir: boolean };
  } | null>(null);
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

  // QR Pairing, Camera Scanner & Nearby LAN Discovery state
  const [pairTab, setPairTab] = useState<"export" | "import" | "nearby">("export");
  const [pairPin, setPairPin] = useState("");
  const [pairExport, setPairExport] = useState<PairingExport | null>(null);
  const [pairImportCode, setPairImportCode] = useState("");
  const [cameraActive, setCameraActive] = useState(false);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const cameraStreamRef = useRef<MediaStream | null>(null);
  const scanTimerRef = useRef<number | null>(null);
  const [nearbyShare, setNearbyShare] = useState<NearbyShareInfo | null>(null);
  const [nearbyDevices, setNearbyDevices] = useState<NearbyDevice[]>([]);
  const [scanningNearby, setScanningNearby] = useState(false);
  const [selectedNearby, setSelectedNearby] = useState<NearbyDevice | null>(null);
  const [directIpInput, setDirectIpInput] = useState("");

  const stopCameraScanner = () => {
    if (scanTimerRef.current !== null) {
      window.clearInterval(scanTimerRef.current);
      scanTimerRef.current = null;
    }
    if (cameraStreamRef.current) {
      cameraStreamRef.current.getTracks().forEach((t) => t.stop());
      cameraStreamRef.current = null;
    }
    setCameraActive(false);
  };

  useEffect(() => {
    if (!pairOpen) {
      stopCameraScanner();
    }
    return () => {
      stopCameraScanner();
    };
  }, [pairOpen]);

  const startCameraScanner = async () => {
    setError(null);
    const BarcodeDetectorCtor = (
      window as unknown as {
        BarcodeDetector?: new (opts: { formats: string[] }) => {
          detect: (src: HTMLVideoElement) => Promise<Array<{ rawValue: string }>>;
        };
      }
    ).BarcodeDetector;

    if (!navigator.mediaDevices?.getUserMedia || !BarcodeDetectorCtor) {
      setError(t.services.pairCameraUnsupported);
      return;
    }

    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: "environment" },
      });
      cameraStreamRef.current = stream;
      setCameraActive(true);
      const detector = new BarcodeDetectorCtor({ formats: ["qr_code"] });

      window.setTimeout(() => {
        if (videoRef.current) {
          videoRef.current.srcObject = stream;
          videoRef.current.play().catch(() => {});
        }
      }, 60);

      scanTimerRef.current = window.setInterval(async () => {
        if (!videoRef.current || videoRef.current.readyState < 2) return;
        try {
          const codes = await detector.detect(videoRef.current);
          const match = codes.find((c) => c.rawValue?.trim().startsWith("AB3:"));
          if (match) {
            setPairImportCode(match.rawValue.trim());
            stopCameraScanner();
            onNotify(t.services.pairQrScanned);
          }
        } catch {
          // Ignore single frame detection errors
        }
      }, 280);
    } catch (err) {
      stopCameraScanner();
      setError(String(err));
    }
  };

  const handleStartNearbyShare = async () => {
    setSaving(true);
    setError(null);
    try {
      const info = await api.startNearbyShare(pairPin);
      setNearbyShare(info);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleStopNearbyShare = async () => {
    await api.stopNearbyShare().catch(() => {});
    setNearbyShare(null);
  };

  const handleScanNearby = async () => {
    setScanningNearby(true);
    setError(null);
    setSelectedNearby(null);
    try {
      const found = await api.discoverNearbyDevices(3000);
      setNearbyDevices(found);
    } catch (err) {
      setError(String(err));
    } finally {
      setScanningNearby(false);
    }
  };

  const handleImportNearby = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedNearby) return;
    setSaving(true);
    setError(null);
    try {
      const count = await api.importFromNearbyDevice(
        selectedNearby.ip,
        selectedNearby.port,
        pairPin
      );
      onNotify(`${t.services.importedCount}: ${count}`);
      setPairOpen(false);
      setPairPin("");
      setSelectedNearby(null);
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleSyncFullNearby = async () => {
    if (!selectedNearby) return;
    setSaving(true);
    setError(null);
    try {
      const res = await api.syncFullFromNearbyDevice(
        selectedNearby.ip,
        selectedNearby.port,
        pairPin
      );
      onNotify(
        `${t.services.pairFullSynced} (${res.servicesImported} services, ${res.pluginsImported} plugins)`
      );
      setPairOpen(false);
      setPairPin("");
      setSelectedNearby(null);
      await onRefresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  const handleSendFileToNearby = async () => {
    if (!selectedNearby) return;
    setError(null);
    try {
      const file = await api.pickFile();
      if (!file) return;
      setSaving(true);
      const savedPath = await api.sendFileToNearbyDevice(
        selectedNearby.ip,
        selectedNearby.port,
        file
      );
      onNotify(`${t.services.pairFileSent}: ${savedPath}`);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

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

  const openCloudExplorer = async (remote: string, path = "") => {
    setExplorer({
      remote,
      path,
      entries: [],
      loading: true,
      downloadingPath: null,
      error: null,
    });
    try {
      const entries = await api.listRemoteEntries(remote, path);
      setExplorer({
        remote,
        path,
        entries,
        loading: false,
        downloadingPath: null,
        error: null,
      });
    } catch (err) {
      setExplorer({
        remote,
        path,
        entries: [],
        loading: false,
        downloadingPath: null,
        error: String(err),
      });
    }
  };

  const executeCloudDownload = async (
    remote: string,
    remotePath: string,
    isDir: boolean,
    localDest: string
  ) => {
    setExplorer((prev) =>
      prev ? { ...prev, downloadingPath: remotePath || "__root__", error: null } : null
    );
    try {
      const savedPath = await api.downloadFromRemote(remote, remotePath, isDir, localDest);
      onNotify(`${t.services.downloadedTo}: ${savedPath}`);
    } catch (err) {
      setExplorer((prev) => (prev ? { ...prev, error: String(err) } : null));
    } finally {
      setExplorer((prev) => (prev ? { ...prev, downloadingPath: null } : null));
    }
  };

  const startCloudDownload = async (remote: string, remotePath: string, isDir: boolean) => {
    if (isAndroid) {
      setLocalPicker({
        listing: null,
        loading: true,
        error: null,
        pendingDownload: { remote, remotePath, isDir },
      });
      try {
        const listing = await api.listLocalEntries("/storage/emulated/0/Download").catch(() =>
          api.listLocalEntries()
        );
        setLocalPicker((prev) => (prev ? { ...prev, listing, loading: false } : null));
      } catch (err) {
        setLocalPicker((prev) =>
          prev ? { ...prev, loading: false, error: String(err) } : null
        );
      }
      return;
    }

    try {
      const folder = await api.pickFolder();
      if (!folder) return;
      await executeCloudDownload(remote, remotePath, isDir, folder);
    } catch (err) {
      setExplorer((prev) => (prev ? { ...prev, error: String(err) } : null));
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
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                    {hasExplorerPlugin && (
                      <button
                        className="btn btn-primary btn-sm"
                        onClick={() => openCloudExplorer(svc.name, "")}
                        title={t.tooltips.browseCloud}
                      >
                        <FolderDown size={13} />
                        {t.services.browseCloud}
                      </button>
                    )}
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

      {/* Cloud Explorer & Downloader Modal (cloud-explorer plugin) */}
      {explorer && (
        <div className="modal-backdrop" onClick={() => setExplorer(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">
                {t.services.explorerTitle}: {explorer.remote}
              </h2>
              <button className="icon-btn" onClick={() => setExplorer(null)}>
                <X size={16} />
              </button>
            </div>

            <ErrorCard
              error={explorer.error}
              onDismiss={() => setExplorer((prev) => (prev ? { ...prev, error: null } : null))}
            />

            <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 10 }}>
              <button
                type="button"
                className={`btn btn-sm ${explorer.path === "" ? "btn-primary" : ""}`}
                onClick={() => openCloudExplorer(explorer.remote, "")}
              >
                {t.services.explorerRoot}
              </button>
              <button
                type="button"
                className={`btn btn-sm ${
                  explorer.path === "AutoBackup" || explorer.path.startsWith("AutoBackup/")
                    ? "btn-primary"
                    : ""
                }`}
                onClick={() => openCloudExplorer(explorer.remote, "AutoBackup")}
              >
                {t.services.explorerAutoBackup}
              </button>
              <button
                type="button"
                className="btn btn-sm"
                disabled={!explorer.path || explorer.loading}
                onClick={() => {
                  const parts = explorer.path.split("/").filter(Boolean);
                  parts.pop();
                  openCloudExplorer(explorer.remote, parts.join("/"));
                }}
              >
                <ArrowUp size={13} />
                {t.transfers.parentFolder}
              </button>
              <button
                type="button"
                className="icon-btn"
                disabled={explorer.loading}
                onClick={() => openCloudExplorer(explorer.remote, explorer.path)}
                title={t.tooltips.refresh}
              >
                <RefreshCw size={13} />
              </button>
            </div>

            <div style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 8 }}>
              <code>
                {explorer.remote}:/{explorer.path}
              </code>
            </div>

            <div
              style={{
                maxHeight: 320,
                overflowY: "auto",
                border: "1px solid var(--border-color)",
                borderRadius: "var(--radius-sm)",
                background: "var(--bg-app)",
                padding: 6,
                display: "flex",
                flexDirection: "column",
                gap: 4,
              }}
            >
              {explorer.loading ? (
                <div style={{ padding: 18, textAlign: "center", color: "var(--text-muted)" }}>
                  {t.common.loading}
                </div>
              ) : explorer.entries.length === 0 ? (
                <div style={{ padding: 18, textAlign: "center", color: "var(--text-muted)" }}>
                  {t.services.explorerEmpty}
                </div>
              ) : (
                explorer.entries.map((entry) => {
                  const isBusy = explorer.downloadingPath === entry.path;
                  return (
                    <div
                      key={entry.path}
                      style={{
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 8,
                        padding: "6px 8px",
                        borderRadius: "var(--radius-sm)",
                        background: "var(--bg-surface)",
                      }}
                    >
                      <button
                        type="button"
                        className="menu-item"
                        style={{ flex: 1, minWidth: 0, padding: "2px 4px" }}
                        onClick={() => {
                          if (entry.isDir) {
                            openCloudExplorer(explorer.remote, entry.path);
                          }
                        }}
                      >
                        {entry.isDir ? (
                          <Folder size={15} style={{ flexShrink: 0, color: "var(--accent)" }} />
                        ) : (
                          <FileText size={15} style={{ flexShrink: 0, color: "var(--text-muted)" }} />
                        )}
                        <span
                          style={{
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                          }}
                        >
                          {entry.name}
                        </span>
                      </button>
                      <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
                        {!entry.isDir && (
                          <span style={{ fontSize: 11.5, color: "var(--text-muted)" }}>
                            {formatBytes(entry.size)}
                          </span>
                        )}
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={explorer.downloadingPath !== null}
                          onClick={() =>
                            startCloudDownload(explorer.remote, entry.path, entry.isDir)
                          }
                          title={t.services.downloadItem}
                        >
                          <Download size={13} />
                          {isBusy ? t.services.downloading : t.services.downloadItem}
                        </button>
                      </div>
                    </div>
                  );
                })
              )}
            </div>

            <div className="modal-footer">
              <button type="button" className="btn" onClick={() => setExplorer(null)}>
                {t.common.close}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                disabled={explorer.downloadingPath !== null || explorer.loading}
                onClick={() => startCloudDownload(explorer.remote, explorer.path, true)}
              >
                <Download size={14} />
                {explorer.downloadingPath === (explorer.path || "__root__")
                  ? t.services.downloading
                  : t.services.downloadFolder}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Android Local Destination Picker for Cloud Downloads */}
      {localPicker && (
        <div
          className="modal-backdrop"
          style={{ zIndex: 130 }}
          onClick={() => setLocalPicker(null)}
        >
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <h2 className="modal-title">{t.transfers.browserFolderTitle}</h2>
              <button className="icon-btn" onClick={() => setLocalPicker(null)}>
                <X size={16} />
              </button>
            </div>
            <ErrorCard
              error={localPicker.error}
              onDismiss={() => setLocalPicker((prev) => (prev ? { ...prev, error: null } : null))}
            />
            {localPicker.listing?.roots && (
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 10 }}>
                {localPicker.listing.roots.map((r) => (
                  <button
                    key={r.path}
                    type="button"
                    className={`btn btn-sm ${
                      localPicker.listing?.currentPath === r.path ? "btn-primary" : ""
                    }`}
                    onClick={async () => {
                      setLocalPicker((prev) => (prev ? { ...prev, loading: true } : null));
                      try {
                        const listing = await api.listLocalEntries(r.path);
                        setLocalPicker((prev) =>
                          prev ? { ...prev, listing, loading: false, error: null } : null
                        );
                      } catch (err) {
                        setLocalPicker((prev) =>
                          prev ? { ...prev, loading: false, error: String(err) } : null
                        );
                      }
                    }}
                  >
                    {r.name}
                  </button>
                ))}
              </div>
            )}
            <div style={{ fontSize: 12, color: "var(--text-secondary)", marginBottom: 8 }}>
              <code>{localPicker.listing?.currentPath ?? "…"}</code>
            </div>
            <div
              style={{
                maxHeight: 240,
                overflowY: "auto",
                border: "1px solid var(--border-color)",
                borderRadius: "var(--radius-sm)",
                background: "var(--bg-app)",
                padding: 6,
              }}
            >
              {localPicker.listing?.entries
                .filter((e) => e.isDir)
                .map((entry) => (
                  <button
                    key={entry.path}
                    type="button"
                    className="menu-item"
                    onClick={async () => {
                      setLocalPicker((prev) => (prev ? { ...prev, loading: true } : null));
                      try {
                        const listing = await api.listLocalEntries(entry.path);
                        setLocalPicker((prev) =>
                          prev ? { ...prev, listing, loading: false, error: null } : null
                        );
                      } catch (err) {
                        setLocalPicker((prev) =>
                          prev ? { ...prev, loading: false, error: String(err) } : null
                        );
                      }
                    }}
                  >
                    <Folder size={15} style={{ color: "var(--accent)" }} />
                    <span>{entry.name}</span>
                  </button>
                ))}
            </div>
            <div className="modal-footer">
              <button type="button" className="btn" onClick={() => setLocalPicker(null)}>
                {t.transfers.cancel}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                disabled={!localPicker.listing?.currentPath}
                onClick={async () => {
                  const dest = localPicker.listing?.currentPath;
                  const dl = localPicker.pendingDownload;
                  setLocalPicker(null);
                  if (dest) {
                    await executeCloudDownload(dl.remote, dl.remotePath, dl.isDir, dest);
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
            <div style={{ display: "flex", gap: 8, marginBottom: 14, flexWrap: "wrap" }}>
              <button
                type="button"
                className={`btn btn-sm ${pairTab === "export" ? "btn-primary" : ""}`}
                onClick={() => {
                  stopCameraScanner();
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
              <button
                type="button"
                className={`btn btn-sm ${pairTab === "nearby" ? "btn-primary" : ""}`}
                onClick={() => {
                  stopCameraScanner();
                  setPairTab("nearby");
                  setError(null);
                  handleScanNearby();
                }}
              >
                <Wifi size={13} />
                {t.services.pairNearbyTab}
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
                <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                  <button type="submit" className="btn btn-primary" disabled={saving}>
                    <QrCode size={15} />
                    {t.services.pairGenerate}
                  </button>
                  {nearbyShare ? (
                    <button
                      type="button"
                      className="btn btn-danger"
                      onClick={handleStopNearbyShare}
                    >
                      <Radio size={15} />
                      {t.services.pairStopNearby}
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="btn"
                      disabled={saving || pairPin.trim().length < 4}
                      onClick={handleStartNearbyShare}
                    >
                      <Wifi size={15} />
                      {t.services.pairShareNearby}
                    </button>
                  )}
                </div>
                {nearbyShare && (
                  <div
                    style={{
                      padding: "8px 12px",
                      borderRadius: "var(--radius-sm)",
                      background: "var(--success-soft)",
                      color: "var(--success)",
                      fontSize: 12.5,
                      display: "flex",
                      alignItems: "center",
                      gap: 8,
                    }}
                  >
                    <Radio size={14} />
                    <span>
                      {t.services.pairSharingActive}: <strong>{nearbyShare.deviceName}</strong> ·{" "}
                      <code>
                        {nearbyShare.localIp}:{nearbyShare.port}
                      </code>
                    </span>
                  </div>
                )}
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
            ) : pairTab === "import" ? (
              <form onSubmit={handleImportPairing} className="stack">
                <div style={{ display: "flex", gap: 8 }}>
                  {cameraActive ? (
                    <button
                      type="button"
                      className="btn btn-danger btn-sm"
                      onClick={stopCameraScanner}
                    >
                      <Camera size={14} />
                      {t.services.pairStopCamera}
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={startCameraScanner}
                    >
                      <Camera size={14} />
                      {t.services.pairScanCamera}
                    </button>
                  )}
                </div>
                {cameraActive && (
                  <video
                    ref={videoRef}
                    playsInline
                    muted
                    style={{
                      width: "100%",
                      maxHeight: 240,
                      borderRadius: "var(--radius-sm)",
                      background: "#000",
                      objectFit: "cover",
                    }}
                  />
                )}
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
            ) : (
              <div className="stack">
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={scanningNearby}
                    onClick={handleScanNearby}
                  >
                    <RefreshCw size={14} />
                    {scanningNearby ? t.services.pairScanningNearby : t.services.pairScanNearby}
                  </button>
                </div>

                {nearbyDevices.length === 0 && !scanningNearby ? (
                  <div style={{ fontSize: 12.5, color: "var(--text-muted)", padding: "8px 0" }}>
                    {t.services.pairNoNearby}
                  </div>
                ) : (
                  <div className="stack">
                    {nearbyDevices.map((dev) => {
                      const isSel =
                        selectedNearby?.ip === dev.ip && selectedNearby?.port === dev.port;
                      return (
                        <button
                          key={`${dev.ip}:${dev.port}`}
                          type="button"
                          className="menu-item"
                          style={{
                            justifyContent: "space-between",
                            border: isSel
                              ? "1px solid var(--accent)"
                              : "1px solid var(--border-color)",
                            background: isSel ? "var(--accent-soft)" : "var(--bg-subtle)",
                          }}
                          onClick={() => setSelectedNearby(dev)}
                        >
                          <span style={{ display: "flex", alignItems: "center", gap: 8 }}>
                            <Wifi size={15} style={{ color: "var(--accent)" }} />
                            <strong>{dev.deviceName}</strong>
                            <span className="badge">{dev.platform}</span>
                          </span>
                          <span style={{ fontSize: 11.5, color: "var(--text-muted)" }}>
                            {dev.ip} · {dev.remoteCount}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                )}

                <div className="field">
                  <label>{t.services.pairDirectIpLabel}</label>
                  <div className="input-row">
                    <input
                      className="input"
                      placeholder={t.services.pairDirectIpPlaceholder}
                      value={directIpInput}
                      onChange={(e) => setDirectIpInput(e.target.value)}
                    />
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={!directIpInput.includes(":")}
                      onClick={() => {
                        const [ipRaw, portRaw] = directIpInput.trim().split(":");
                        const port = Number(portRaw);
                        if (!ipRaw || !Number.isFinite(port) || port <= 0) return;
                        setSelectedNearby({
                          ip: ipRaw.trim(),
                          port,
                          deviceName: `${ipRaw.trim()}:${port}`,
                          platform: "LAN",
                          remoteCount: 0,
                        });
                      }}
                    >
                      {t.services.pairConnectIp}
                    </button>
                  </div>
                </div>

                {selectedNearby && (
                  <form onSubmit={handleImportNearby} className="stack">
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
                    <div className="modal-footer" style={{ flexWrap: "wrap" }}>
                      <button
                        type="button"
                        className="btn"
                        disabled={saving}
                        onClick={handleSendFileToNearby}
                      >
                        <Upload size={14} />
                        {t.services.pairSendFile}
                      </button>
                      <button type="submit" className="btn" disabled={saving}>
                        {t.services.pairImportNearby}
                      </button>
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={saving || pairPin.trim().length < 4}
                        onClick={handleSyncFullNearby}
                      >
                        {saving ? t.common.loading : t.services.pairSyncFullNearby}
                      </button>
                    </div>
                  </form>
                )}
              </div>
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
