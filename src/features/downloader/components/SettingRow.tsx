import React from "react";

export interface SettingRowProps {
  title: string;
  subtitle?: string;
  children: React.ReactNode;
  /** Stack the control under the label — for wide controls that need the full row width. */
  stack?: boolean;
}

export function SettingRow({ title, subtitle, children, stack }: SettingRowProps) {
  return (
    <div className={`row${stack ? " row--stack" : ""}`}>
      <div>
        {title}
        {subtitle && <small>{subtitle}</small>}
      </div>
      {children}
    </div>
  );
}
