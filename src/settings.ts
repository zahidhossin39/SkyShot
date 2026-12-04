import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { pretty as prettyKeys, step } from "./hotkey-record";

type Action = "capture" | "text";
type SettingsView = {
  hotkeyCapture: string;
  hotkeyText: string;
  captureActive: boolean;
  textActive: boolean;
  wayland: boolean;
  waylandCaptureTrigger?: string;
  waylandTextTrigger?: string;
  waylandDeclined?: boolean;
  prtscConflict: boolean;
  prtscOffer: boolean;
  saveDir: string;
  saveDirIsDefault: boolean;
  autostart: boolean;
  historyDays: number;
  aiProvider: "claude" | "gemini";
  aiKeyHint: string;
  tapKey: string;
  tapSupported: boolean;
  tapAllowed: boolean;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const errorEl = $("hotkey-error");
const buttons = document.querySelectorAll<HTMLButtonElement>("button.hotkey");

const MAC = navigator.userAgent.includes("Mac");
const WINDOWS = navigator.userAgent.includes("Windows");
const pretty = (accel: string) => prettyKeys(accel, MAC);

/** "Ctrl + PrtSc" -> <kbd>Ctrl</kbd> + <kbd>PrtSc</kbd> */
function keycaps(el: HTMLElement, combo: string) {
  el.replaceChildren(
    ...combo.split(" + ").flatMap((k, i) => {
      const key = Object.assign(document.createElement("kbd"), { textContent: k });
      return i ? [Object.assign(document.createElement("span"), { className: "plus", textContent: "+" }), key] : [key];
    }),
  );
}

let current: SettingsView;

function render(v: SettingsView) {
  current = v;
  buttons.forEach((b) => {
    const action = b.dataset.action as Action;
    keycaps(b, pretty(action === "capture" ? v.hotkeyCapture : v.hotkeyText));
    b.classList.remove("recording");
  });
  setStatus(
    $("capture-status"),
    v.captureActive,
    v.wayland
      ? {
          cmd: "skyshot --capture",
          preferred: pretty(v.hotkeyCapture),
          bound: v.waylandCaptureTrigger ?? "",
          declined: !!v.waylandDeclined,
        }
      : undefined,
  );
  setStatus(
    $("text-status"),
    v.textActive,
    v.wayland
      ? {
          cmd: "skyshot --text",
          preferred: pretty(v.hotkeyText),
          bound: v.waylandTextTrigger ?? "",
          declined: !!v.waylandDeclined,
        }
      : undefined,
  );
  $("prtsc-conflict").hidden = !v.prtscConflict;
  $("use-prtsc").hidden = !v.prtscOffer;
  renderTap(v);
  $("save-dir").textContent = v.saveDir;
  $("save-dir").title = v.saveDir;
  $("reset-dir").hidden = v.saveDirIsDefault;
  $<HTMLInputElement>("autostart").checked = v.autostart;
  const days = $<HTMLSelectElement>("history-days");
  // A value set outside the presets (hand-edited settings.json) still shows up.
  if (![...days.options].some((o) => o.value === String(v.historyDays))) {
    days.add(new Option(`${v.historyDays} days`, String(v.historyDays)));
  }
  days.value = String(v.historyDays);
  $<HTMLSelectElement>("ai-provider").value = v.aiProvider;
  const name = v.aiProvider === "gemini" ? "Gemini" : "Claude";
  setStatus($("ai-key-status"), !!v.aiKeyHint);
  $("ai-key-status").textContent = v.aiKeyHint
    ? `${name} key saved (${v.aiKeyHint}) in ${MAC ? "your Mac's Keychain" : WINDOWS ? "Windows Credential Manager" : "your system keyring"}`
    : `No ${name} key. Text is read on this computer only.`;
  $("ai-remove").hidden = !v.aiKeyHint;
}

type WaylandStatus = { cmd: string; preferred: string; bound: string; declined: boolean };

const normTrigger = (s: string) => s.toLowerCase().replace(/\s+/g, "").replace(/\bwin\b/g, "super");

/** `wayland`: on Wayland the desktop owns hotkeys, so show portal overrides or point at System Settings. */
function setStatus(el: HTMLElement, active: boolean, wayland?: WaylandStatus) {
  el.className = `status ${active ? "ok" : "bad"}`;
  if (active) {
    if (wayland?.bound && normTrigger(wayland.bound) !== normTrigger(wayland.preferred)) {
      el.textContent = `Active — desktop assigned "${wayland.bound}" (overrides preferred "${wayland.preferred}")`;
    } else if (wayland?.bound) {
      el.textContent = `Active (${wayland.bound})`;
    } else {
      el.textContent = "Active";
    }
    return;
  }
  if (wayland) {
    el.textContent = wayland.declined
      ? `Not active — desktop prompt was cancelled. Click the shortcut or Reset to grant access, or bind: ${wayland.cmd}`
      : `Not active — confirm it in your desktop's prompt, or add a shortcut in System Settings that runs: ${wayland.cmd}`;
  } else {
    el.textContent = "Not active — another app is using this shortcut";
  }
}

// ---------------------------------------------------------------- double-tap

const tapSelect = $<HTMLSelectElement>("tap-key");
const TAP_NAMES: Record<string, string> = MAC
  ? { RightCtrl: "Right Control", RightAlt: "Right Option", RightShift: "Right Shift", RightCmd: "Right Cmd" }
  : { RightCtrl: "Right Ctrl", RightAlt: "Right Alt", RightShift: "Right Shift" };
for (const o of tapSelect.options) {
  if (o.value) o.textContent = TAP_NAMES[o.value] ?? o.textContent;
  // A Win-key tap opens Start (Windows) or the launcher (Linux).
  if (o.value === "RightCmd") o.hidden = !MAC;
}

function renderTap(v: SettingsView) {
  tapSelect.value = v.tapKey;
  tapSelect.disabled = !v.tapSupported;
  const hint = $("tap-hint");
  hint.className = "hint";
  if (!v.tapSupported) {
    hint.textContent = "Not available on Wayland: the desktop doesn't let apps watch keys.";
  } else if (!v.tapKey) {
    hint.textContent = "Tap one key twice, quickly. One key, nothing to hold.";
  } else if (!v.tapAllowed) {
    hint.className = "status bad";
    hint.textContent = `Works now. Also turn on Sky Shot in System Settings > Privacy & Security > Input Monitoring, so ${TAP_NAMES[v.tapKey]} + a letter isn't taken for a tap.`;
  } else {
    hint.className = "status ok";
    hint.textContent = `Active: tap ${TAP_NAMES[v.tapKey]} twice to capture`;
  }
}

tapSelect.addEventListener("change", async () => {
  try {
    render(await invoke<SettingsView>("set_tap_key", { key: tapSelect.value }));
  } catch (err) {
    tapSelect.value = current.tapKey;
    showError(String(err));
  }
});

function showError(msg: string) {
  errorEl.textContent = msg;
  errorEl.hidden = !msg;
}

async function refresh() {
  render(await invoke<SettingsView>("get_settings"));
}

// ---------------------------------------------------------------- hotkey recorder
// While recording, global hotkeys are paused so pressing the current combo doesn't
// trigger a capture.

let recording: { action: Action; button: HTMLButtonElement } | null = null;

async function startRecording(button: HTMLButtonElement) {
  if (recording) await stopRecording();
  showError("");
  await invoke("pause_hotkeys", { paused: true });
  recording = { action: button.dataset.action as Action, button };
  button.classList.add("recording");
  button.textContent = "Press keys…";
}

async function stopRecording() {
  recording = null;
  await invoke("pause_hotkeys", { paused: false });
  await refresh();
}

async function commit(accel: string) {
  if (!recording) return;
  const { action } = recording;
  try {
    render(await invoke<SettingsView>("set_hotkey", { action, accel }));
  } catch (err) {
    showError(String(err));
  }
  await stopRecording();
}

window.addEventListener(
  "keydown",
  (e) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.code === "PrintScreen") return; // Windows only delivers PrtSc on keyup
    const s = step(e, MAC);
    if (s.kind === "cancel") return void stopRecording();
    if (s.kind === "wait") return void (recording.button.textContent = s.text);
    commit(s.accel);
  },
  true,
);

window.addEventListener(
  "keyup",
  (e) => {
    if (recording && e.code === "PrintScreen") {
      e.preventDefault();
      const s = step(e, MAC);
      if (s.kind === "commit") commit(s.accel);
    }
  },
  true,
);

window.addEventListener("blur", () => {
  if (recording) stopRecording();
});

buttons.forEach((b) => b.addEventListener("click", () => startRecording(b)));

$("reset-hotkeys").addEventListener("click", async () => {
  showError("");
  render(await invoke<SettingsView>("reset_hotkeys"));
});

// ---------------------------------------------------------------- saving & general

$("open-dir").addEventListener("click", () => invoke("open_save_dir"));
$("change-dir").addEventListener("click", async () => render(await invoke<SettingsView>("pick_save_dir")));
$("reset-dir").addEventListener("click", async () => render(await invoke<SettingsView>("reset_save_dir")));

$<HTMLInputElement>("autostart").addEventListener("change", async (e) => {
  const enabled = (e.target as HTMLInputElement).checked;
  try {
    render(await invoke<SettingsView>("set_autostart", { enabled }));
  } catch (err) {
    $<HTMLInputElement>("autostart").checked = current.autostart;
    showError(String(err));
  }
});

// Pinning: Rust keeps it; the toolbar button and tray item change it too.
const pinning = $<HTMLInputElement>("pinning");
invoke<boolean>("get_pinning").then((on) => (pinning.checked = on), () => {});
listen<boolean>("pinning:changed", (e) => (pinning.checked = e.payload));
pinning.addEventListener("change", () => invoke("set_pinning", { enabled: pinning.checked }).catch((err) => showError(String(err))));

$<HTMLSelectElement>("history-days").addEventListener("change", async (e) => {
  const select = e.target as HTMLSelectElement;
  const days = Number(select.value);
  const shorter = days !== 0 && (current.historyDays === 0 || days < current.historyDays);
  // Shortening deletes older (unstarred) shots right away, so check first.
  if (shorter && !confirm(`Delete unstarred screenshots older than ${select.selectedOptions[0].text}?`)) {
    select.value = String(current.historyDays);
    return;
  }
  try {
    render(await invoke<SettingsView>("set_history_days", { days }));
  } catch (err) {
    select.value = String(current.historyDays);
    showError(String(err));
  }
});
$("open-history").addEventListener("click", () => invoke("open_history_window"));

async function setAi(key?: string) {
  const provider = $<HTMLSelectElement>("ai-provider").value;
  try {
    render(await invoke<SettingsView>("set_ai", { provider, key }));
    $<HTMLInputElement>("ai-key").value = "";
  } catch (err) {
    showError(String(err));
  }
}
$("ai-provider").addEventListener("change", () => setAi());
$("ai-save").addEventListener("click", () => {
  const key = $<HTMLInputElement>("ai-key").value.trim();
  if (key) setAi(key);
});
$("ai-key").addEventListener("keydown", (e) => {
  if (e.key === "Enter") $("ai-save").click();
});
$("ai-remove").addEventListener("click", () => setAi(""));

// ---------------------------------------------------------------- theme
// "shutter-theme" in localStorage is shared with the History window (same origin); its
// <head> script applies it before paint and a `storage` listener follows live changes.

type Theme = "system" | "light" | "dark";
const THEME_KEY = "shutter-theme";

function readTheme(): Theme {
  try {
    const t = localStorage.getItem(THEME_KEY);
    if (t === "light" || t === "dark") return t;
  } catch {}
  return "system";
}

function applyTheme(t: Theme) {
  if (t === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = t;
  // The title bar is drawn by Windows: tell it too, or it stays light in dark mode.
  getCurrentWindow().setTheme(t === "system" ? null : t).catch(() => {});
  document.querySelectorAll<HTMLButtonElement>("#theme button").forEach((b) =>
    b.setAttribute("aria-pressed", String(b.dataset.themeChoice === t)),
  );
}

document.querySelectorAll<HTMLButtonElement>("#theme button").forEach((b) =>
  b.addEventListener("click", () => {
    const t = b.dataset.themeChoice as Theme;
    try {
      if (t === "system") localStorage.removeItem(THEME_KEY);
      else localStorage.setItem(THEME_KEY, t);
    } catch {}
    applyTheme(t);
  }),
);
window.addEventListener("storage", (e) => {
  if (e.key === THEME_KEY || e.key === null) applyTheme(readTheme());
});
applyTheme(readTheme());

// ---------------------------------------------------------------- pages

const navButtons = document.querySelectorAll<HTMLButtonElement>("nav [data-page]");
function showPage(name: string) {
  if (!document.querySelector(`section[data-page="${name}"]`)) name = "shortcuts";
  document.querySelectorAll<HTMLElement>("section.page").forEach((s) => (s.hidden = s.dataset.page !== name));
  navButtons.forEach((b) => (b.dataset.page === name ? b.setAttribute("aria-current", "page") : b.removeAttribute("aria-current")));
}
navButtons.forEach((b) => b.addEventListener("click", () => showPage(b.dataset.page!)));
// Always opens on the first page, like a fresh start (owner's call: no "where you left off").
showPage("shortcuts");

refresh();
// Back from Windows' keyboard settings: the Snipping Tool warning may be gone now.
window.addEventListener("focus", () => !recording && refresh());
$("use-prtsc").addEventListener("click", async () => render(await invoke<SettingsView>("use_prtsc_alone")));
$("open-prtsc-setting").addEventListener("click", () => invoke("open_prtsc_setting"));
// Wayland binds hotkeys in the background (the desktop may ask first); show the result.
listen("hotkeys:changed", refresh);

// ---------------------------------------------------------------- updates
getVersion().then((v) => ($("version").textContent = `Version ${v}`));

$("open-logs").addEventListener("click", () => invoke("open_logs").catch((e) => (updateStatus.textContent = String(e))));

const updateBtn = $<HTMLButtonElement>("update-btn");
const updateLabel = updateBtn.querySelector<HTMLElement>(".upd-label")!;
const updateStatus = $("update-status");
let available: { version: string; manual: boolean } | null = null;

// The button walks through states; CSS animates each (spinner, bobbing arrow, filling bar,
// shimmer, drawn tick, shake). `--p` is the download fraction for the fill.
type UpdState = "idle" | "checking" | "latest" | "available" | "downloading" | "installing" | "done" | "error";
function setUpdate(state: UpdState, label: string, status?: string) {
  updateBtn.dataset.state = state;
  updateLabel.textContent = label;
  if (status !== undefined) updateStatus.textContent = status;
  updateBtn.disabled = state === "checking" || state === "downloading" || state === "installing" || state === "done";
  updateBtn.classList.toggle("primary", state === "available");
}

const mb = (n: number) => (n / 1048576).toFixed(1);
listen<{ done: number; total: number | null }>("update:progress", ({ payload: { done, total } }) => {
  if (updateBtn.dataset.state !== "downloading") return;
  const p = total ? Math.min(done / total, 1) : 0;
  updateBtn.style.setProperty("--p", String(p));
  updateBtn.classList.toggle("unsized", !total);
  updateLabel.textContent = total ? `Downloading ${Math.round(p * 100)}%` : "Downloading…";
  updateStatus.textContent = total ? `${mb(done)} of ${mb(total)} MB` : `${mb(done)} MB`;
});
listen("update:installing", () => setUpdate("installing", "Installing…", "Almost there. Sky Shot restarts on its own."));
listen("update:done", () => setUpdate("done", "Restarting", "Updated. Opening the new version…"));

/** At least `ms` long, so a fast answer doesn't flash the spinner. */
const atLeast = <T,>(p: Promise<T>, ms: number) => Promise.all([p, new Promise((r) => setTimeout(r, ms))]).then(([v]) => v);
let latestTimer = 0;

updateBtn.addEventListener("click", async () => {
  clearTimeout(latestTimer);
  try {
    if (available) {
      // .deb/.rpm installs: Rust opens the download page instead of installing.
      if (available.manual) return void (await invoke("install_update"));
      updateBtn.style.setProperty("--p", "0");
      setUpdate("downloading", "Downloading…", `Getting version ${available.version}…`);
      await invoke("install_update");
      return; // the app restarts
    }
    setUpdate("checking", "Checking…", "Looking for a newer version…");
    const u = await atLeast(invoke<{ version: string; manual: boolean } | null>("check_update"), 700);
    available = u;
    if (!u) {
      setUpdate("latest", "Up to date", "You have the latest version.");
      latestTimer = window.setTimeout(() => setUpdate("idle", "Check for updates"), 2600);
      return;
    }
    setUpdate(
      "available",
      u.manual ? `Download ${u.version}` : `Update to ${u.version}`,
      u.manual
        ? `Version ${u.version} is available. Install it with your package manager or from the download page.`
        : `Version ${u.version} is available.`,
    );
  } catch (e) {
    setUpdate("error", available ? "Try again" : "Check for updates", `Couldn't update: ${e}`);
  }
});
