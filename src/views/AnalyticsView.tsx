import { useEffect, useState } from "react";
import { BarChart3, RefreshCw, Wifi } from "lucide-react";
import { api } from "../api";
import { useI18n } from "../i18n";
import type { AnalyticsSummary, PeerDeviceStats, TransferRun } from "../types";
import { formatBytes, formatDuration, formatRelativeTime, formatSpeed, formatTimestamp } from "../utils/format";

interface AnalyticsViewProps {
  analytics: AnalyticsSummary | null;
  runs: TransferRun[];
  loading: boolean;
  enabledPlugins: Set<string>;
  onRefresh: () => Promise<void>;
}

export function AnalyticsView({
  analytics,
  runs,
  loading,
  enabledPlugins,
  onRefresh,
}: AnalyticsViewProps) {
  const { t, locale } = useI18n();
  const [statusFilter, setStatusFilter] = useState<"all" | "success" | "failed">("all");
  const [peerStats, setPeerStats] = useState<PeerDeviceStats[]>([]);
  const [scanningPeers, setScanningPeers] = useState(false);

  const hasDeviceHub =
    enabledPlugins.has("device-sync-hub") || enabledPlugins.has("qr-device-pairing");

  const refreshPeerStats = async () => {
    setScanningPeers(true);
    try {
      const list = await api.getNearbyPeerStats(2000);
      setPeerStats(list);
    } catch {
      // LAN discovery unavailable or no peers
    } finally {
      setScanningPeers(false);
    }
  };

  useEffect(() => {
    if (hasDeviceHub) {
      refreshPeerStats();
    }
  }, [hasDeviceHub]);

  const filteredRuns = runs.filter((r) => {
    if (statusFilter === "success") return r.status === "success" || r.status === "up_to_date";
    if (statusFilter === "failed") return r.status === "failed" || r.status === "insufficient_space";
    return true;
  });

  const maxDailyBytes = Math.max(
    1,
    ...(analytics?.daily.map((d) => d.bytesTransferred) ?? [1])
  );
  const maxServiceBytes = Math.max(
    1,
    ...(analytics?.byService.map((s) => s.bytesTransferred) ?? [1])
  );

  const statusBadgeClass = (status: string) => {
    if (status === "success" || status === "up_to_date") return "badge badge-success";
    if (status === "failed" || status === "insufficient_space") return "badge badge-danger";
    if (status === "running") return "badge badge-accent";
    return "badge badge-warning";
  };

  return (
    <div>
      <div className="page-header">
        <div>
          <h1 className="page-title">{t.analytics.title}</h1>
          <p className="page-subtitle">{t.analytics.subtitle}</p>
        </div>
        <button className="btn" onClick={onRefresh} disabled={loading}>
          <RefreshCw size={15} />
        </button>
      </div>

      {hasDeviceHub && (
        <div className="card" style={{ marginBottom: 18 }}>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 10,
              flexWrap: "wrap",
              marginBottom: 10,
            }}
          >
            <strong style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
              <Wifi size={15} />
              {t.analytics.linkedDevicesTitle}
            </strong>
            <button
              type="button"
              className="btn btn-sm"
              disabled={scanningPeers}
              onClick={refreshPeerStats}
            >
              <RefreshCw size={13} />
              {t.analytics.scanPeerStats}
            </button>
          </div>

          {peerStats.length === 0 ? (
            <div style={{ fontSize: 12.5, color: "var(--text-muted)" }}>
              {scanningPeers ? t.common.loading : t.analytics.noPeerStats}
            </div>
          ) : (
            <div className="kpi-grid" style={{ marginBottom: 0 }}>
              {peerStats.map((peer) => (
                <div key={`${peer.ip}:${peer.port}`} className="kpi-card">
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 6 }}>
                    <strong>{peer.deviceName}</strong>
                    <span className="badge">{peer.platform}</span>
                  </div>
                  <div className="kpi-value" style={{ fontSize: 17 }}>
                    {formatSpeed(peer.speedBps)} · {peer.activeJobs} active
                  </div>
                  <div className="kpi-meta">
                    {t.analytics.today}: {formatBytes(peer.totalBytesToday)} ·{" "}
                    {t.analytics.last30d}: {formatBytes(peer.totalBytes30d)}
                  </div>
                  <div className="kpi-meta">
                    {peer.totalRuns} {t.analytics.totalRuns} · {peer.successRate.toFixed(1)}% · v{peer.appVersion}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {!analytics || analytics.totalRuns === 0 ? (
        <div className="card empty-state">
          <BarChart3 size={32} />
          <p>{t.analytics.noData}</p>
        </div>
      ) : (
        <>
          <div className="kpi-grid">
            <div className="kpi-card">
              <span className="kpi-label">{t.analytics.today}</span>
              <span className="kpi-value">{formatBytes(analytics.totalBytesToday)}</span>
              <span className="kpi-meta">{formatBytes(analytics.totalBytesAllTime)}</span>
            </div>
            <div className="kpi-card">
              <span className="kpi-label">{t.analytics.last30d}</span>
              <span className="kpi-value">{formatBytes(analytics.totalBytes30d)}</span>
              <span className="kpi-meta">{analytics.totalFilesAllTime} files</span>
            </div>
            <div className="kpi-card">
              <span className="kpi-label">{t.analytics.avgSpeed}</span>
              <span className="kpi-value">{formatSpeed(analytics.avgSpeedBps)}</span>
              <span className="kpi-meta">
                {t.analytics.peakSpeed}: {formatSpeed(analytics.peakSpeedBps)}
              </span>
            </div>
            <div className="kpi-card">
              <span className="kpi-label">{t.analytics.successRate}</span>
              <span className="kpi-value">{analytics.successRate.toFixed(1)}%</span>
              <span className="kpi-meta">
                {analytics.totalRuns} {t.analytics.totalRuns}
              </span>
            </div>
          </div>

          <div className="grid-2" style={{ marginBottom: 18 }}>
            {/* Lightweight Pure-SVG Daily Volume Chart */}
            <div className="card">
              <div style={{ fontWeight: 600, marginBottom: 14 }}>
                {t.analytics.dailyVolume}
              </div>
              {analytics.daily.length === 0 ? (
                <div style={{ color: "var(--text-muted)", fontSize: 13 }}>—</div>
              ) : (
                <svg
                  viewBox={`0 0 ${Math.max(260, analytics.daily.length * 32)} 140`}
                  style={{ width: "100%", height: 150, display: "block" }}
                  role="img"
                  aria-label={t.analytics.dailyVolume}
                >
                  {analytics.daily.map((d, i) => {
                    const barHeight = Math.max(
                      4,
                      Math.round((d.bytesTransferred / maxDailyBytes) * 105)
                    );
                    const x = i * 32 + 6;
                    const y = 114 - barHeight;
                    return (
                      <g key={d.date}>
                        <rect
                          x={x}
                          y={y}
                          width={20}
                          height={barHeight}
                          rx={4}
                          fill="var(--accent)"
                        >
                          <title>
                            {d.date}: {formatBytes(d.bytesTransferred)} ({d.runsCount} runs)
                          </title>
                        </rect>
                        <text
                          x={x + 10}
                          y={132}
                          textAnchor="middle"
                          fontSize={9}
                          fill="var(--text-muted)"
                        >
                          {d.date.slice(5)}
                        </text>
                      </g>
                    );
                  })}
                </svg>
              )}
            </div>

            {/* Per-Service Breakdown */}
            <div className="card">
              <div style={{ fontWeight: 600, marginBottom: 14 }}>
                {t.analytics.byService}
              </div>
              <div className="stack">
                {analytics.byService.map((svc) => (
                  <div key={svc.service}>
                    <div
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        fontSize: 12.5,
                        marginBottom: 4,
                      }}
                    >
                      <strong>{svc.service}</strong>
                      <span style={{ color: "var(--text-muted)" }}>
                        {formatBytes(svc.bytesTransferred)} ({svc.runsCount})
                      </span>
                    </div>
                    <div className="progress-track">
                      <div
                        className="progress-fill"
                        style={{
                          width: `${Math.max(
                            4,
                            (svc.bytesTransferred / maxServiceBytes) * 100
                          )}%`,
                        }}
                      />
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </div>

          {/* Recent Runs Table */}
          <div className="card">
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 10,
                flexWrap: "wrap",
                marginBottom: 12,
              }}
            >
              <div style={{ fontWeight: 600 }}>{t.analytics.recentRuns}</div>
              <div style={{ display: "flex", gap: 6 }}>
                {(
                  [
                    { id: "all", label: t.analytics.filterAll },
                    { id: "success", label: t.analytics.filterPassed },
                    { id: "failed", label: t.analytics.filterFailed },
                  ] as const
                ).map((f) => (
                  <button
                    key={f.id}
                    type="button"
                    className={`btn btn-sm ${statusFilter === f.id ? "btn-primary" : ""}`}
                    onClick={() => setStatusFilter(f.id)}
                  >
                    {f.label}
                  </button>
                ))}
              </div>
            </div>
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>{t.analytics.colTime}</th>
                    <th>{t.analytics.colJob}</th>
                    <th>{t.analytics.colRoute}</th>
                    <th>{t.analytics.colMode}</th>
                    <th>{t.analytics.colTransferred}</th>
                    <th>{t.analytics.colSpeed}</th>
                    <th>{t.analytics.colDuration}</th>
                    <th>{t.analytics.colStatus}</th>
                  </tr>
                </thead>
                <tbody>
                  {filteredRuns.map((run) => {
                    const statusKey = run.status as keyof typeof t.status;
                    const rel = formatRelativeTime(run.startedAt, locale);
                    return (
                      <tr key={run.id}>
                        <td style={{ color: "var(--text-secondary)" }}>
                          <div>{formatTimestamp(run.startedAt, locale)}</div>
                          {rel && (
                            <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{rel}</div>
                          )}
                        </td>
                        <td style={{ maxWidth: 280, whiteSpace: "normal" }}>
                          <strong style={{ wordBreak: "break-word" }}>{run.jobName}</strong>
                          {run.errorMessage &&
                            (run.status === "failed" || run.status === "insufficient_space") && (
                            <div
                              style={{
                                fontSize: 11.5,
                                color: "var(--danger)",
                                marginTop: 2,
                                whiteSpace: "normal",
                                overflowWrap: "anywhere",
                                wordBreak: "break-word",
                                maxWidth: 280,
                              }}
                              title={run.errorMessage}
                            >
                              {run.errorMessage}
                            </div>
                          )}
                        </td>
                        <td
                          style={{
                            color: "var(--text-secondary)",
                            maxWidth: 260,
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                          }}
                          title={`${run.sourceLabel} → ${run.destLabel}`}
                        >
                          <code>{run.sourceLabel}</code> → <code>{run.destLabel}</code>
                        </td>
                        <td>
                          <span className="badge">{run.mode}</span>
                        </td>
                        <td>{formatBytes(run.bytesTransferred)}</td>
                        <td>{formatSpeed(run.avgSpeedBps)}</td>
                        <td>{formatDuration(run.durationMs)}</td>
                        <td>
                          <span className={statusBadgeClass(run.status)}>
                            {t.status[statusKey] ?? run.status}
                          </span>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
