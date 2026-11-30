import { useState } from "react";
import { HelpCircle } from "lucide-react";

/**
 * Compact hover + tap hint icon for explaining technical terms on both Desktop and Android/touch.
 */
export function Hint({ text }: { text: string }) {
  const [open, setOpen] = useState(false);

  return (
    <span
      className="hint-wrap"
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => setOpen(false)}
    >
      <button
        type="button"
        className="hint-trigger"
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          setOpen((v) => !v);
        }}
        aria-label={text}
      >
        <HelpCircle size={13} />
      </button>
      {open && <span className="hint-popover" role="tooltip">{text}</span>}
    </span>
  );
}
