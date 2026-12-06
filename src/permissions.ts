export interface PermissionStatus {
  supported: boolean;
  accessibility: boolean;
  inputMonitoring: boolean;
  screenRecording: boolean;
}

export type PermissionKey =
  "accessibility" | "inputMonitoring" | "screenRecording";

export interface PermissionRow {
  key: PermissionKey;
  label: string;
  why: string;
}

export const PERMISSION_ROWS: PermissionRow[] = [
  {
    key: "accessibility",
    label: "Accessibility",
    why: "needed to send clicks and key presses",
  },
  {
    key: "inputMonitoring",
    label: "Input Monitoring",
    why: "needed for global hotkeys",
  },
  {
    key: "screenRecording",
    label: "Screen Recording",
    why: "needed for the Pixel Trigger",
  },
];

/** Rows that still lack their permission. Empty when unsupported or all granted. */
export function missingPermissions(
  status: PermissionStatus | null,
): PermissionRow[] {
  if (!status || !status.supported) return [];
  return PERMISSION_ROWS.filter((row) => !status[row.key]);
}
