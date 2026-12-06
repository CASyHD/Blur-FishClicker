import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { logDiagnostic } from "../diagnostics";
import {
  missingPermissions,
  type PermissionKey,
  type PermissionStatus,
} from "../permissions";
import "./PermissionsBanner.css";

const POLL_MS = 1500;

/**
 * macOS only: lists the privacy permissions that are not granted yet and polls
 * until the user has flipped every switch in System Settings. Renders nothing
 * on other platforms or once everything is granted.
 */
export default function PermissionsBanner() {
  const [status, setStatus] = useState<PermissionStatus | null>(null);

  useEffect(() => {
    let cancelled = false;
    invoke<PermissionStatus>("get_permission_status")
      .then((next) => {
        if (!cancelled) setStatus(next);
      })
      .catch((err) =>
        logDiagnostic("PermissionsBanner.initial", { error: String(err) }),
      );
    return () => {
      cancelled = true;
    };
  }, []);

  const missing = missingPermissions(status);
  const anyMissing = missing.length > 0;

  useEffect(() => {
    if (!anyMissing) return;
    const timer = window.setInterval(() => {
      invoke<PermissionStatus>("get_permission_status")
        .then(setStatus)
        .catch(() => {});
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [anyMissing]);

  const grant = useCallback(async (key: PermissionKey) => {
    try {
      setStatus(
        await invoke<PermissionStatus>("request_permission", { kind: key }),
      );
    } catch (err) {
      logDiagnostic("PermissionsBanner.grant", { error: String(err) });
    }
  }, []);

  if (!anyMissing) return null;

  return (
    <div className="permissions-banner" role="status">
      <span className="permissions-banner-title">
        macOS needs your permission before this app can work:
      </span>
      <ul className="permissions-banner-list">
        {missing.map((row) => (
          <li key={row.key} className="permissions-banner-item">
            <span>
              <strong>{row.label}</strong> - {row.why}
            </span>
            <button
              type="button"
              className="permissions-banner-btn"
              onClick={() => void grant(row.key)}
            >
              Open Settings
            </button>
          </li>
        ))}
      </ul>
      <span className="permissions-banner-hint">
        Switch the app on in the list, then come back. If a permission looks
        enabled but stays missing, remove the app from the list and add it
        again, then restart it.
      </span>
    </div>
  );
}
