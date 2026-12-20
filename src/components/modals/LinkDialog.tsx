import { Link2, X } from "lucide-react";
import { useEffect, useId, useRef, type ReactNode } from "react";
import { useEscapeKey } from "../../hooks/useEscapeKey";

interface LinkDialogProps {
  title: string;
  subtitle?: string;
  children: ReactNode;
  footer?: ReactNode;
  busy?: boolean;
  onClose: () => void;
}

export function LinkDialog({ title, subtitle, children, footer, busy, onClose }: LinkDialogProps) {
  const id = useId();
  const panel = useRef<HTMLDivElement>(null);
  useEscapeKey(onClose, busy);
  useEffect(() => {
    if (!panel.current?.contains(document.activeElement)) panel.current?.focus();
  }, [title]);

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby={id}
      onClick={(e) => { if (!busy && e.target === e.currentTarget) onClose(); }}>
      <div ref={panel} tabIndex={-1} className="modal-panel max-w-lg">
        <div className="modal-header">
          <span className="modal-icon"><Link2 /></span>
          <div className="flex-1">
            <h2 id={id} className="modal-title">{title}</h2>
            {subtitle && <p className="modal-subtitle">{subtitle}</p>}
          </div>
          <button type="button" aria-label="关闭" className="modal-close" disabled={busy} onClick={onClose}>
            <X />
          </button>
        </div>
        <div className="modal-body space-y-3">{children}</div>
        {footer && <div className="modal-footer flex-wrap">{footer}</div>}
      </div>
    </div>
  );
}
