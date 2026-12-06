import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import PermissionsBanner from "../components/PermissionsBanner";
import { missingPermissions } from "../permissions";
import { tauri } from "./tauriHarness";

vi.mock(
  "@tauri-apps/api/core",
  async () => (await import("./tauriHarness")).coreModule,
);

const ALL_GRANTED = {
  supported: true,
  accessibility: true,
  inputMonitoring: true,
  screenRecording: true,
};

describe("missingPermissions", () => {
  it("is empty when the platform has no permissions to grant", () => {
    expect(
      missingPermissions({
        ...ALL_GRANTED,
        supported: false,
        accessibility: false,
      }),
    ).toEqual([]);
    expect(missingPermissions(null)).toEqual([]);
  });

  it("lists only what is still missing", () => {
    const rows = missingPermissions({
      ...ALL_GRANTED,
      inputMonitoring: false,
      screenRecording: false,
    });
    expect(rows.map((row) => row.key)).toEqual([
      "inputMonitoring",
      "screenRecording",
    ]);
  });
});

describe("PermissionsBanner", () => {
  beforeEach(() => {
    tauri.reset();
  });

  it("renders nothing on platforms without permissions", async () => {
    const { container } = render(<PermissionsBanner />);
    await waitFor(() =>
      expect(
        tauri
          .invokes()
          .some((call) => call.command === "get_permission_status"),
      ).toBe(true),
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("shows missing permissions and requests the clicked one", async () => {
    tauri.setInvokeResult("get_permission_status", {
      ...ALL_GRANTED,
      accessibility: false,
    });
    tauri.setInvokeResult("request_permission", ALL_GRANTED);

    render(<PermissionsBanner />);
    const button = await screen.findByRole("button", { name: "Open Settings" });
    expect(screen.getByText("Accessibility")).toBeInTheDocument();
    expect(screen.queryByText("Screen Recording")).not.toBeInTheDocument();

    await userEvent.click(button);
    await waitFor(() =>
      expect(
        tauri.invokes().find((call) => call.command === "request_permission")
          ?.args,
      ).toEqual({ kind: "accessibility" }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("status")).not.toBeInTheDocument(),
    );
  });
});
