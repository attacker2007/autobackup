import { useState } from "react";
import { AlertTriangle, Bug, ChevronDown, ChevronUp, X } from "lucide-react";
import { diagnoseError } from "../utils/errors";
import { useI18n } from "../i18n";

export function ErrorCard({
  error,
  onDismiss,
}: {
  error: string | null;
  onDismiss?: () => void;
}) {
  const { t } = useI18n();
  const [showRaw, setShowRaw] = useState(false);

  if (!error) return null;
  const info = diagnoseError(error);

  return (
    <div className="error-card" role="alert">
      <div className="error-card-head">
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <AlertTriangle size={16} />
          <strong>{info.title}</strong>
        </div>
        {onDismiss && (
          <button type="button" className="icon-btn" onClick={onDismiss} title={t.common.close}>
            <X size={14} />
          </button>
        )}
      </div>

      <ol className="error-steps">
        {info.steps.map((step, i) => (
          <li key={i}>{step}</li>
        ))}
      </ol>

      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10, flexWrap: "wrap" }}>
        <button
          type="button"
          className="error-details-toggle"
          onClick={() => setShowRaw((v) => !v)}
        >
          {showRaw ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
          <span>{t.common.technicalDetails}</span>
        </button>

        <button
          type="button"
          className="error-details-toggle"
          onClick={() =>
            window.dispatchEvent(
              new CustomEvent("autobackup:report-issue", { detail: { error: info.raw } })
            )
          }
        >
          <Bug size={13} />
          <span>{t.common.reportProblem}</span>
        </button>
      </div>

      {showRaw && <pre className="error-raw">{info.raw}</pre>}
    </div>
  );
}
