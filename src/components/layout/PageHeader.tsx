import type { ReactNode } from "react";

export interface PageHeaderProps {
  title: ReactNode;
  titleSuffix?: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
  className?: string;
  children?: ReactNode;
}

export function PageHeader({
  title,
  titleSuffix,
  meta,
  actions,
  className,
  children,
}: PageHeaderProps) {
  const hasChildren = children !== undefined && children !== null && children !== false;

  return (
    <header
      className={`shrink-0 border-b border-[var(--border-subtle)] bg-[var(--bg-surface)] ${
        hasChildren ? "min-h-16" : "h-16"
      } ${className ?? ""}`}
    >
      <div
        className={`${
          hasChildren ? "h-[63px]" : "h-full"
        } px-5 flex items-center justify-between gap-4`}
      >
        <div className="min-w-0 flex-1 flex flex-col justify-center gap-0.5">
          <div className="flex items-center gap-2 min-w-0">
            <h1 className="text-[17px] font-semibold tracking-tight leading-6 text-[var(--text-primary)] truncate">
              {title}
            </h1>
            {titleSuffix && (
              <div className="flex items-center gap-1.5 shrink-0">{titleSuffix}</div>
            )}
          </div>
          {meta && (
            <div className="text-xs leading-4 text-[var(--text-muted)] flex items-center gap-1.5 min-w-0">
              {meta}
            </div>
          )}
        </div>

        {actions && <div className="flex items-center gap-2 shrink-0">{actions}</div>}
      </div>

      {children}
    </header>
  );
}
