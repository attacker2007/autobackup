import React, { useEffect, useState } from "react";
import { Bug, Copy, ExternalLink, X } from "lucide-react";
import { api } from "../api";
import { useI18n } from "../i18n";

interface ReportIssueModalProps {
  open: boolean;
  initialError?: string | null;
  onClose: () => void;
  onNotify: (msg: string) => void;
}

const GITHUB_ISSUES_NEW = "https://github.com/attacker2007/autobackup/issues/new";

export function ReportIssueModal({
  open,
  initialError,
  onClose,
  onNotify,
}: ReportIssueModalProps) {
  const { t } = useI18n();
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [includeDiag, setIncludeDiag] = useState(true);
  const [diagnostics, setDiagnostics] = useState("");
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    if (!open) return;
    setTitle(initialError ? "Error encountered in AutoBackup" : "");
    setDescription(
      initialError ? `Encountered the following error:\n\`\`\`\n${initialError}\n\`\`\`\n\nSteps to reproduce:\n1. ` : ""
    );
    api
      .getDiagnosticsBundle()
      .then(setDiagnostics)
      .catch(() => setDiagnostics(""));
  }, [open, initialError]);

  if (!open) return null;

  const buildBody = () => {
    const parts = [description.trim() || "(Describe what happened)"];
    if (includeDiag && diagnostics) {
      parts.push(diagnostics);
    }
    return parts.join("\n\n---\n\n");
  };

  const handleOpenGitHub = async (e: React.FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    try {
      const params = new URLSearchParams({
        title: title.trim() || "Bug report from AutoBackup",
        body: buildBody(),
        labels: "bug",
      });
      const url = `${GITHUB_ISSUES_NEW}?${params.toString()}`;
      const bridge = (
        window as unknown as { AndroidBridge?: { openExternalUrl?: (u: string) => boolean } }
      ).AndroidBridge;
      if (bridge?.openExternalUrl?.(url)) {
        // Opened in Android GitHub app or default browser
      } else {
        try {
          await api.openExternalUrl(url);
        } catch {
          window.open(url, "_blank", "noopener,noreferrer");
        }
      }
      onNotify(t.issue.openedGithub);
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  const handleCopy = () => {
    const full = `# ${title.trim() || "AutoBackup Issue"}\n\n${buildBody()}`;
    navigator.clipboard?.writeText(full);
    onNotify(t.issue.copied);
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2 className="modal-title" style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Bug size={17} />
            {t.issue.title}
          </h2>
          <button className="icon-btn" onClick={onClose} title={t.common.close}>
            <X size={16} />
          </button>
        </div>

        <p style={{ margin: "0 0 12px", fontSize: 12.5, color: "var(--text-muted)" }}>
          {t.issue.subtitle}
        </p>

        <form onSubmit={handleOpenGitHub} className="stack">
          <div className="field">
            <label>{t.issue.summaryLabel}</label>
            <input
              className="input"
              required
              placeholder={t.issue.summaryPlaceholder}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
            />
          </div>

          <div className="field">
            <label>{t.issue.detailsLabel}</label>
            <textarea
              className="textarea"
              rows={5}
              required
              placeholder={t.issue.detailsPlaceholder}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </div>

          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={includeDiag}
              onChange={(e) => setIncludeDiag(e.target.checked)}
            />
            <span style={{ fontSize: 12.5 }}>{t.issue.includeDiagnostics}</span>
          </label>

          <div className="modal-footer">
            <button type="button" className="btn" onClick={handleCopy}>
              <Copy size={14} />
              {t.issue.copyReport}
            </button>
            <button type="submit" className="btn btn-primary" disabled={submitting}>
              <ExternalLink size={14} />
              {t.issue.submitGithub}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
