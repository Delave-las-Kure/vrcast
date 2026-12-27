/**
 * T342 — the browser driver the end-to-end harness needs, fetched rather than assumed.
 *
 * `tauri-driver` does not talk to the webview itself: it forwards to the platform's own
 * WebDriver, and that driver has to be **the same version as the webview**. On Windows that
 * is Microsoft's `msedgedriver`, whose version has to match the installed Edge; on Linux it
 * is `WebKitWebDriver`, which comes from the system's own package.
 *
 * The two are not symmetrical and this script does not pretend they are: on Windows it can
 * fetch the right one, on Linux it can only say which package to install. Downloading a
 * system library behind the package manager's back is how a machine ends up with two of
 * them.
 *
 * **What it must never do is succeed quietly when it did nothing.** The harness this feeds
 * replaced a `test:e2e` that printed a note and exited zero, and a check that always passes
 * is worse than no check: its green is read as a result.
 */

import {
  createWriteStream,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { pipeline } from "node:stream/promises";
import { Readable } from "node:stream";

const HERE = dirname(fileURLToPath(import.meta.url));
const APP = join(HERE, "..");

/**
 * Where the driver goes.
 *
 * Under `target/`, which is already ignored by git: it is twenty megabytes of somebody
 * else's binary, and it belongs in the repository exactly as little as FFmpeg does.
 */
export const DRIVER_DIR = join(APP, "src-tauri", "target", "webdriver");

/**
 * Where the versions live, in the order they are asked for.
 *
 * **The WebView2 runtime first, and that is the whole point.** The application's window is a
 * WebView2, not Edge, and the driver has to match *that*. They are usually the same version —
 * on the machine this was written on both were 151.0.4129.107 — which is exactly why taking
 * Edge's looks right until it is not. Edge is a fallback, for a machine that has it without a
 * separate runtime registration.
 *
 * The runtime registers per machine or per user, and both are looked at: installed without
 * administrator rights it lands under the user.
 */
const VERSION_KEYS = [
  [
    "WebView2",
    "HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
  ],
  [
    "WebView2",
    "HKLM\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
  ],
  [
    "WebView2",
    "HKCU\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
  ],
  [
    "Edge",
    "HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{56EB18F8-B008-4CBD-B6D2-8C97FE7E9062}",
  ],
  [
    "Edge",
    "HKLM\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{56EB18F8-B008-4CBD-B6D2-8C97FE7E9062}",
  ],
];

/** What the driver has to match, and which of the two it was read from. */
export function webviewVersion() {
  for (const [what, key] of VERSION_KEYS) {
    const out = spawnSync("reg", ["query", key, "/v", "pv"], { encoding: "utf8" });
    const found = /pv\s+REG_SZ\s+([0-9.]+)/.exec(out.stdout ?? "");
    if (found) return { what, version: found[1] };
  }
  return null;
}

function findNestedExecutable(dir, filename) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isFile() && entry.name.toLowerCase() === filename) return full;
    if (entry.isDirectory()) {
      const nested = findNestedExecutable(full, filename);
      if (nested) return nested;
    }
  }
  return null;
}

async function downloadZip(url, zip) {
  for (let attempt = 1; ; attempt++) {
    const answer = await fetch(url);
    if (!answer.ok) {
      throw new Error(
        `Edge WebDriver is not published (${answer.status} at ${url}). Edge updates ` +
          "itself and its driver follows a moment later; try again, or install the driver by hand.",
      );
    }
    const expected = Number(answer.headers.get("content-length") ?? "0");
    await pipeline(Readable.fromWeb(answer.body), createWriteStream(zip));
    const size = statSync(zip).size;
    const head = readFileSync(zip).subarray(0, 4);
    const isZip = head.length >= 2 && head[0] === 0x50 && head[1] === 0x4b;
    const truncated = expected > 0 && size !== expected;
    if (isZip && !truncated) return size;
    if (attempt < 2) {
      rmSync(zip, { force: true });
      continue;
    }
    const preview = readFileSync(zip, "utf8").slice(0, 200).replace(/\s+/g, " ").trim();
    rmSync(zip, { force: true });
    throw new Error(
      `Edge WebDriver download from ${url} was invalid (bytes=${size}, expected=${expected || "unknown"}, ` +
        `content-type=${answer.headers.get("content-type") ?? "none"}, head=${JSON.stringify(preview)})`,
    );
  }
}

async function fetchWindowsDriver() {
  const found = webviewVersion();
  if (!found) {
    throw new Error(
      "Neither the WebView2 runtime nor Edge is registered on this machine. The application's " +
        "window IS a WebView2 — without the runtime it does not open at all, and there is " +
        "nothing for the harness to drive.\n" +
        "  Install it: https://developer.microsoft.com/microsoft-edge/webview2/",
    );
  }
  const { what, version } = found;
  console.log(`The webview to match: ${what} ${version}`);

  const exe = join(DRIVER_DIR, "msedgedriver.exe");
  const stamp = join(DRIVER_DIR, "version.txt");
  if (existsSync(exe) && existsSync(stamp) && readFileSync(stamp, "utf8").trim() === version) {
    console.log(`Edge WebDriver ${version} is already in place: ${exe}`);
    return exe;
  }

  // The exact version, not "latest". A driver a minor version away from the browser refuses
  // to start with a message about the mismatch, and that message reaches the harness as a
  // failure nobody can read.
  const url = `https://msedgedriver.microsoft.com/${version}/edgedriver_win64.zip`;
  console.log(`Downloading Edge WebDriver ${version}…`);

  mkdirSync(DRIVER_DIR, { recursive: true });
  const zip = join(DRIVER_DIR, "edgedriver.zip");
  const zipSize = await downloadZip(url, zip);

  // Expand-Archive rather than a zip library: unpacking one archive is not worth a
  // dependency, and every dependency here has to pass the licence check and be listed.
  // ErrorAction Stop is required: PowerShell 5.1 exits 0 on non-terminating cmdlet errors.
  const unpack = spawnSync(
    "powershell",
    [
      "-NoProfile",
      "-Command",
      `$ErrorActionPreference = 'Stop'; Expand-Archive -Force -LiteralPath '${zip}' -DestinationPath '${DRIVER_DIR}' -ErrorAction Stop`,
    ],
    { encoding: "utf8" },
  );
  rmSync(zip, { force: true });
  if (unpack.status !== 0) {
    throw new Error(
      `failed to unpack Edge WebDriver ${version} (${zipSize} bytes from ${url}, code ${unpack.status}): ` +
        `${(unpack.stderr || unpack.stdout || "").trim()}`,
    );
  }

  if (!existsSync(exe)) {
    const nested = findNestedExecutable(DRIVER_DIR, "msedgedriver.exe");
    if (nested) renameSync(nested, exe);
  }

  if (!existsSync(exe)) {
    const entries = readdirSync(DRIVER_DIR);
    throw new Error(
      `the archive unpacked (${zipSize} bytes from ${url}, ${what} ${version}) but ${exe} is not there; ` +
        `entries=${JSON.stringify(entries)} stderr=${JSON.stringify((unpack.stderr ?? "").trim())}`,
    );
  }
  writeFileSync(stamp, version, "utf8");
  console.log(`Edge WebDriver ${version} is ready: ${exe}`);
  return exe;
}

function findLinuxDriver() {
  const out = spawnSync("which", ["WebKitWebDriver"], { encoding: "utf8" });
  const path = (out.stdout ?? "").trim();
  if (path) {
    console.log(`WebKitWebDriver is in place: ${path}`);
    return path;
  }
  throw new Error(
    "WebKitWebDriver was not found. It comes from the system's own package, and fetching it " +
      "behind the package manager's back would leave the machine with two of them.\n" +
      "  Install it:  sudo apt-get install -y webkit2gtk-driver\n" +
      "  A window also needs somewhere to open — on a machine with no display, run the " +
      "harness under xvfb-run.",
  );
}

/** Where the native driver is, fetching it first if that is possible on this platform. */
export async function ensureDriver() {
  return process.platform === "win32" ? await fetchWindowsDriver() : findLinuxDriver();
}

if (
  import.meta.url === `file://${process.argv[1]}` ||
  process.argv[1]?.endsWith("fetch-webdriver.mjs")
) {
  ensureDriver().catch((e) => {
    console.error(String(e.message ?? e));
    process.exit(1);
  });
}
