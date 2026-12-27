/** Microsoft's explicit WebView2 attach protocol for the clean hosted Windows runner. */
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, win32 } from "node:path";

export interface AttachedApplication {
  debuggerAddress: string;
  stop(): Promise<void>;
}

const HKLM_WEBVIEW2_POLICY = "HKLM\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2";
export const HKLM_ADDITIONAL_ARGS_KEY = `${HKLM_WEBVIEW2_POLICY}\\AdditionalBrowserArguments`;
export const HKLM_USER_DATA_FOLDER_KEY = `${HKLM_WEBVIEW2_POLICY}\\UserDataFolder`;

export interface RegistryRunner {
  (args: string[]): { status: number | null; stdout: string; stderr: string };
}

function defaultRegistryRunner(args: string[]) {
  const res = spawnSync("reg", args, { encoding: "utf8" });
  return { status: res.status, stdout: res.stdout ?? "", stderr: res.stderr ?? "" };
}

/**
 * WebView2 v150+ ignores `WEBVIEW2_*` environment variables and HKCU overrides when the
 * host runs elevated (as GitHub Actions `windows-latest` does). Machine-level HKLM policy
 * entries scoped strictly to this executable remain honoured and are removed on stop.
 */
export function installHklmWebView2Policy(
  application: string,
  port: number,
  profile: string,
  runReg: RegistryRunner = defaultRegistryRunner,
): () => void {
  const exe = win32.basename(application);
  const cleanProfile = profile.replace(/[\\/]+$/, "");
  const entries: Array<[string, string]> = [
    [HKLM_ADDITIONAL_ARGS_KEY, `--remote-debugging-port=${port}`],
    [HKLM_USER_DATA_FOLDER_KEY, cleanProfile],
  ];
  const installed: string[] = [];
  const cleanup = () => {
    for (const key of installed.splice(0)) {
      runReg(["delete", key, "/v", exe, "/f", "/reg:64"]);
    }
  };
  try {
    for (const [key, value] of entries) {
      const res = runReg(["add", key, "/v", exe, "/t", "REG_SZ", "/d", value, "/f", "/reg:64"]);
      if (res.status !== 0) {
        throw new Error(
          `failed to write WebView2 HKLM policy ${key}\\${exe} (code ${res.status}): ${res.stderr || res.stdout}`.trim(),
        );
      }
      installed.push(key);
    }
  } catch (e) {
    cleanup();
    throw e;
  }
  return cleanup;
}

async function unusedLoopbackPort(): Promise<number> {
  const reservation = createServer();
  await new Promise<void>((resolve, reject) => {
    reservation.once("error", reject);
    reservation.listen(0, "127.0.0.1", resolve);
  });
  const address = reservation.address();
  if (!address || typeof address === "string") throw new Error("no loopback port assigned");
  await new Promise<void>((resolve, reject) =>
    reservation.close((e) => (e ? reject(e) : resolve())),
  );
  return address.port;
}

function timeoutDiagnostics(profile: string, useHklmPolicy: boolean): string {
  let profileEntries = "<unreadable>";
  try {
    const entries = readdirSync(profile);
    profileEntries = entries.length > 0 ? entries.slice(0, 10).join(", ") : "<empty>";
  } catch {
    /* ignore */
  }
  const webviewProcs = spawnSync(
    "tasklist",
    ["/FI", "IMAGENAME eq msedgewebview2.exe", "/FO", "CSV", "/NH"],
    { encoding: "utf8" },
  );
  const procs = (webviewProcs.stdout ?? "").trim().replace(/\r?\n/g, "; ");
  return `[attach-diag] hklmPolicy=${useHklmPolicy} profileEntries=${profileEntries} webviewProcs=${procs}\n`;
}

export async function startAttachedApplication(
  application: string,
  extraEnv: Record<string, string>,
  said: string[],
  patienceMs: number,
): Promise<AttachedApplication> {
  const port = await unusedLoopbackPort();
  const debuggerAddress = `127.0.0.1:${port}`;
  const profile = mkdtempSync(join(tmpdir(), "vrcast-webview-"));
  const useHklmPolicy = process.env.VRCAST_WEBDRIVER_HKLM_POLICY === "1";
  let removePolicy: (() => void) | undefined;
  let child: ChildProcess | undefined;
  const stop = async () => {
    try {
      if (child?.pid && child.exitCode === null) {
        // Only our own child, never somebody else's app or a process-name wildcard.
        spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
      }
      for (let attempt = 0; ; attempt++) {
        try {
          rmSync(profile, { recursive: true, force: true });
          break;
        } catch (e) {
          if (attempt === 4) throw e;
          await new Promise((resolve) => setTimeout(resolve, 200));
        }
      }
    } finally {
      removePolicy?.();
      removePolicy = undefined;
    }
  };
  try {
    if (useHklmPolicy) {
      removePolicy = installHklmWebView2Policy(application, port, profile);
    }
    // No DevToolsActivePort discovery: the writable profile and endpoint belong to this
    // harness. Driver version matching remains ensureDriver's job and is not bypassed.
    child = spawn(application, [], {
      stdio: ["ignore", "pipe", "pipe"],
      env: {
        ...process.env,
        ...extraEnv,
        TAURI_WEBVIEW_AUTOMATION: "true",
        WEBVIEW2_USER_DATA_FOLDER: profile,
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      },
    });
    child.stdout?.on("data", (b) => said.push(String(b)));
    child.stderr?.on("data", (b) => said.push(String(b)));
    let startError: Error | undefined;
    child.on("error", (e) => {
      startError = e;
    });
    const until = Date.now() + patienceMs;
    for (;;) {
      if (startError) throw startError;
      if (child.exitCode !== null) throw new Error(`application exited ${child.exitCode}`);
      try {
        const response = await fetch(`http://${debuggerAddress}/json/version`, {
          signal: AbortSignal.timeout(1000),
        });
        const version = response.ok
          ? ((await response.json()) as { webSocketDebuggerUrl?: string })
          : undefined;
        if (version?.webSocketDebuggerUrl) return { debuggerAddress, stop };
      } catch {
        /* the webview has not started listening yet */
      }
      if (Date.now() >= until) {
        said.push(timeoutDiagnostics(profile, useHklmPolicy));
        throw new Error("the application did not expose its WebView2 debugging endpoint");
      }
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
  } catch (e) {
    await stop();
    throw e;
  }
}
