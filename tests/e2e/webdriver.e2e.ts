import { afterEach, expect, it, vi } from "vitest";
import {
  HKLM_ADDITIONAL_ARGS_KEY,
  HKLM_USER_DATA_FOLDER_KEY,
  installHklmWebView2Policy,
} from "./attached";
import { Session } from "./webdriver";

afterEach(() => vi.unstubAllGlobals());

it("attaches to an explicitly launched WebView2 without asking the driver to launch another app", async () => {
  const request = vi.fn().mockResolvedValue({
    ok: true,
    text: async () => JSON.stringify({ value: { sessionId: "owned-webview" } }),
  });
  vi.stubGlobal("fetch", request);
  const session = await Session.open(4444, "C:/isolated/app.exe", "127.0.0.1:9222");
  expect(session.id).toBe("owned-webview");
  const body = JSON.parse(request.mock.calls[0][1].body as string);
  expect(body.capabilities.alwaysMatch).toEqual({
    browserName: "webview2",
    "ms:edgeOptions": { debuggerAddress: "127.0.0.1:9222" },
  });
});

it("keeps the intermediary launch protocol for ordinary sessions", async () => {
  const request = vi.fn().mockResolvedValue({
    ok: true,
    text: async () => JSON.stringify({ value: { sessionId: "launched-webview" } }),
  });
  vi.stubGlobal("fetch", request);
  await Session.open(4444, "C:/isolated/app.exe");
  const body = JSON.parse(request.mock.calls[0][1].body as string);
  expect(body.capabilities.alwaysMatch).toEqual({
    "tauri:options": { application: "C:/isolated/app.exe" },
  });
});

it("writes and removes executable-scoped HKLM WebView2 policies for elevated Windows runners", () => {
  const calls: string[][] = [];
  const runReg = (args: string[]) => {
    calls.push(args);
    return { status: 0, stdout: "", stderr: "" };
  };
  const cleanup = installHklmWebView2Policy(
    "C:\\_cargo-e2e\\release\\vrcast-studio.exe",
    9222,
    "C:\\Temp\\vrcast-webview-1\\",
    runReg,
  );
  expect(calls).toEqual([
    [
      "add",
      HKLM_ADDITIONAL_ARGS_KEY,
      "/v",
      "vrcast-studio.exe",
      "/t",
      "REG_SZ",
      "/d",
      "--remote-debugging-port=9222",
      "/f",
      "/reg:64",
    ],
    [
      "add",
      HKLM_USER_DATA_FOLDER_KEY,
      "/v",
      "vrcast-studio.exe",
      "/t",
      "REG_SZ",
      "/d",
      "C:\\Temp\\vrcast-webview-1",
      "/f",
      "/reg:64",
    ],
  ]);

  cleanup();
  expect(calls.slice(2)).toEqual([
    ["delete", HKLM_ADDITIONAL_ARGS_KEY, "/v", "vrcast-studio.exe", "/f", "/reg:64"],
    ["delete", HKLM_USER_DATA_FOLDER_KEY, "/v", "vrcast-studio.exe", "/f", "/reg:64"],
  ]);
  // Cleanup is idempotent so a double stop cannot delete unrelated entries.
  cleanup();
  expect(calls.length).toBe(4);
});

it("rolls back the first HKLM policy entry if the second write fails", () => {
  const calls: string[][] = [];
  const runReg = (args: string[]) => {
    calls.push(args);
    if (args[0] === "add" && args[1] === HKLM_USER_DATA_FOLDER_KEY) {
      return { status: 1, stdout: "", stderr: "ERROR: Access is denied." };
    }
    return { status: 0, stdout: "", stderr: "" };
  };
  expect(() =>
    installHklmWebView2Policy("C:\\app\\vrcast-studio.exe", 9222, "C:\\Temp\\prof", runReg),
  ).toThrow("Access is denied");
  expect(calls).toEqual([
    [
      "add",
      HKLM_ADDITIONAL_ARGS_KEY,
      "/v",
      "vrcast-studio.exe",
      "/t",
      "REG_SZ",
      "/d",
      "--remote-debugging-port=9222",
      "/f",
      "/reg:64",
    ],
    [
      "add",
      HKLM_USER_DATA_FOLDER_KEY,
      "/v",
      "vrcast-studio.exe",
      "/t",
      "REG_SZ",
      "/d",
      "C:\\Temp\\prof",
      "/f",
      "/reg:64",
    ],
    ["delete", HKLM_ADDITIONAL_ARGS_KEY, "/v", "vrcast-studio.exe", "/f", "/reg:64"],
  ]);
});
