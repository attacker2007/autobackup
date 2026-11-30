import { Bell, FolderLock, Globe, HardDrive, ShieldCheck, X } from "lucide-react";
import { useI18n } from "../i18n";

export function PermissionsModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { t } = useI18n();
  if (!open) return null;

  const items = [
    {
      icon: FolderLock,
      title: t.permissions.storageTitle,
      desc: t.permissions.storageDesc,
    },
    {
      icon: Bell,
      title: t.permissions.bgTitle,
      desc: t.permissions.bgDesc,
    },
    {
      icon: Globe,
      title: t.permissions.netTitle,
      desc: t.permissions.netDesc,
    },
    {
      icon: HardDrive,
      title: t.permissions.dataTitle,
      desc: t.permissions.dataDesc,
    },
  ];

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <ShieldCheck size={18} style={{ color: "var(--accent)" }} />
            <h2 className="modal-title">{t.permissions.title}</h2>
          </div>
          <button className="icon-btn" onClick={onClose} title={t.common.close}>
            <X size={16} />
          </button>
        </div>

        <p style={{ margin: "0 0 14px", fontSize: 13, color: "var(--text-secondary)" }}>
          {t.permissions.intro}
        </p>

        <div className="stack">
          {items.map(({ icon: Icon, title, desc }) => (
            <div
              key={title}
              style={{
                display: "flex",
                gap: 12,
                padding: "10px 12px",
                borderRadius: "var(--radius-sm)",
                background: "var(--bg-subtle)",
              }}
            >
              <Icon size={18} style={{ color: "var(--accent)", flexShrink: 0, marginTop: 2 }} />
              <div>
                <strong style={{ fontSize: 13.5 }}>{title}</strong>
                <div style={{ fontSize: 12.5, color: "var(--text-muted)", marginTop: 2 }}>
                  {desc}
                </div>
              </div>
            </div>
          ))}
        </div>

        <div className="modal-footer">
          <button className="btn btn-primary" onClick={onClose}>
            {t.permissions.understood}
          </button>
        </div>
      </div>
    </div>
  );
}
