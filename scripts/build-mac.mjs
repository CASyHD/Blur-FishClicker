// macOS build wrapper: signs with a stable local identity when one exists,
// so Accessibility / Input Monitoring / Screen Recording grants survive rebuilds.
// Order: $APPLE_SIGNING_IDENTITY, then "BlurFishClicker Dev" from the keychain, then ad-hoc ("-").
import { execFileSync, spawnSync } from "node:child_process";

const LOCAL_IDENTITY = "BlurFishClicker Dev";

function keychainHas(name) {
  try {
    const out = execFileSync(
      "security",
      ["find-identity", "-v", "-p", "codesigning"],
      {
        encoding: "utf8",
      },
    );
    return out.includes(`"${name}"`);
  } catch {
    return false;
  }
}

let identity = process.env.APPLE_SIGNING_IDENTITY?.trim();
if (!identity) identity = keychainHas(LOCAL_IDENTITY) ? LOCAL_IDENTITY : "-";

console.log(
  identity === "-"
    ? "[build-mac] no signing identity found: ad-hoc signing (permissions reset on every rebuild)"
    : `[build-mac] signing with "${identity}"`,
);

const config = JSON.stringify({
  bundle: { macOS: { signingIdentity: identity } },
});
const args = [
  "tauri",
  "build",
  "--config",
  config,
  ...process.argv.slice(2),
  "--",
  "--no-default-features",
];
const r = spawnSync("npx", args, { stdio: "inherit" });
process.exit(r.status ?? 1);
