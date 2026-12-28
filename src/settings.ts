import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { pretty as prettyKeys, step } from "./hotkey-record";
import { primaryModLabel } from "./platform";
import { hideGallery, showGallery } from "./gallery";

type Action = "capture" | "text" | "record";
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
  storeManaged: boolean;
  historyDays: number;
  aiProvider: "claude" | "gemini";
  aiKeyHint: string;
  tapKey: string;
  tapSupported: boolean;
  tapAllowed: boolean;
  hotkeyRecord: string;
  recordActive: boolean;
  recDir: string;
  recFps: number;
  recQuality: "Low" | "Standard" | "High" | "Max";
  recMaxHeight: number;
  recMic: boolean;
  recMicDevice: string;
  recVoiceClarity: boolean;
  recSystemAudio: boolean;
  recCursor: boolean;
  recConstantFps: boolean;
  recShowSelf: boolean;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const errorEl = $("hotkey-error");
const bannerEl = $("settings-error");
const bannerTextEl = $("settings-error-text");
const buttons = document.querySelectorAll<HTMLButtonElement>("button.hotkey");

function showError(msg: string) {
  errorEl.textContent = msg;
  errorEl.hidden = !msg;
}

function showBanner(msg: string) {
  bannerTextEl.textContent = msg;
  bannerEl.hidden = !msg;
}

$("settings-error-close").addEventListener("click", () => showBanner(""));

document.querySelectorAll<HTMLElement>("[data-mod]").forEach((k) => {
  k.textContent = primaryModLabel();
});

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
    keycaps(b, pretty(action === "capture" ? v.hotkeyCapture : action === "record" ? v.hotkeyRecord : v.hotkeyText));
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
  setStatus($("record-status"), v.recordActive);
  renderRecording(v);
  $("prtsc-conflict").hidden = !v.prtscConflict;
  $("use-prtsc").hidden = !v.prtscOffer;
  renderTap(v);
  $("save-dir").textContent = v.saveDir;
  $("save-dir").title = v.saveDir;
  $("reset-dir").hidden = v.saveDirIsDefault;
  $<HTMLInputElement>("autostart").checked = v.autostart;
  if (v.storeManaged) {
    updateBtn.hidden = true;
    rail.hidden = true;
    updateStatus.textContent = "Managed automatically by Microsoft Store.";
  }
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

async function refresh() {
  render(await invoke<SettingsView>("get_settings"));
}

// ---------------------------------------------------------------- hotkey recorder
// While recording, global hotkeys are paused so pressing the current combo doesn't
// trigger a capture.

type Mod = "Ctrl" | "Alt" | "Shift" | "Super";
const MOD_ORDER: Mod[] = ["Ctrl", "Alt", "Shift", "Super"];
let recording: {
  action: Action;
  button: HTMLButtonElement;
  peakMods: Set<Mod>;
  sawPrintDown: boolean;
  modsReleasedAt: number;
} | null = null;

const MODIFIER = /^(Control|Shift|Alt|Meta|OS|Super)(Left|Right)?$/;

function currentMods(e: KeyboardEvent): Mod[] {
  const m: Mod[] = [];
  if (e.ctrlKey) m.push("Ctrl");
  if (e.altKey) m.push("Alt");
  if (e.shiftKey) m.push("Shift");
  if (e.metaKey) m.push("Super");
  return m;
}

function pruneReleasedMods() {
  if (recording?.modsReleasedAt && performance.now() - recording.modsReleasedAt > 1000) {
    recording.peakMods.clear();
    recording.modsReleasedAt = 0;
    recording.sawPrintDown = false;
  }
}

async function startRecording(button: HTMLButtonElement) {
  if (recording) await stopRecording();
  showError("");
  showBanner("");
  try {
    await invoke("pause_hotkeys", { paused: true });
  } catch (err) {
    showError(String(err));
    return;
  }
  recording = {
    action: button.dataset.action as Action,
    button,
    peakMods: new Set(),
    sawPrintDown: false,
    modsReleasedAt: 0,
  };
  button.classList.add("recording");
  button.textContent = "Press keys…";
}

async function stopRecording() {
  if (!recording) return;
  recording = null;
  try {
    await invoke("pause_hotkeys", { paused: false });
  } finally {
    await refresh().catch((err) => showBanner(String(err)));
  }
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
    const cur = currentMods(e);
    pruneReleasedMods();
    if (e.code === "PrintScreen") {
      recording.sawPrintDown = true;
      cur.forEach((m) => recording!.peakMods.add(m));
      recording.modsReleasedAt = 0;
      return; // Windows only delivers PrtSc on keyup
    }
    if (MODIFIER.test(e.code)) {
      if (recording.modsReleasedAt) {
        recording.peakMods.clear();
        recording.modsReleasedAt = 0;
      }
      cur.forEach((m) => recording!.peakMods.add(m));
    }
    const s = step(e, MAC);
    if (s.kind === "cancel") return void stopRecording();
    if (s.kind === "wait") return void (recording.button.textContent = s.text);
    void commit(s.accel);
  },
  true,
);

window.addEventListener(
  "keyup",
  (e) => {
    if (!recording) return;
    if (MODIFIER.test(e.code)) {
      e.preventDefault();
      if (currentMods(e).length === 0 && recording.peakMods.size > 0) {
        recording.modsReleasedAt = performance.now();
      }
      return;
    }
    if (e.code === "PrintScreen") {
      e.preventDefault();
      e.stopPropagation();
      const cur = currentMods(e);
      const keepPeak =
        recording.sawPrintDown ||
        cur.length > 0 ||
        (recording.modsReleasedAt > 0 && performance.now() - recording.modsReleasedAt <= 1000);
      const used = keepPeak
        ? MOD_ORDER.filter((m) => cur.includes(m) || recording!.peakMods.has(m))
        : cur;
      const synth = {
        code: e.code,
        key: e.key,
        ctrlKey: used.includes("Ctrl"),
        altKey: used.includes("Alt"),
        shiftKey: used.includes("Shift"),
        metaKey: used.includes("Super"),
      };
      const s = step(synth, MAC);
      if (s.kind === "commit") void commit(s.accel);
    }
  },
  true,
);

window.addEventListener("blur", () => {
  if (recording) void stopRecording();
});

window.addEventListener("pagehide", () => {
  if (recording) {
    recording = null;
    void invoke("pause_hotkeys", { paused: false }).catch(() => {});
  }
  stopMicMeter();
});

buttons.forEach((b) => b.addEventListener("click", () => startRecording(b)));

$("reset-hotkeys").addEventListener("click", async () => {
  showError("");
  showBanner("");
  try {
    render(await invoke<SettingsView>("reset_hotkeys"));
  } catch (err) {
    showError(String(err));
  }
});

// ---------------------------------------------------------------- recording

type RecordCaps = {
  supported: boolean;
  encoder: string;
  hardware: boolean;
  max: [number, number];
  screen: [number, number, number];
  heights: number[];
  fps: number[];
  plan: [number, number, number, number] | null;
  dir: string;
};

type MicDevice = { id: string; name: string; isDefault: boolean };
type MicLevel = { rmsDb: number; peakDb: number; clipping: boolean };

/** Recording: Windows and Linux. On macOS the row, key and page say so or hide. */
const CAN_RECORD = /Windows|Linux/.test(navigator.userAgent);
$("record-row").hidden = !CAN_RECORD;
$("record-key").hidden = !CAN_RECORD;
$("rec-dir-row").hidden = !CAN_RECORD;
let caps: RecordCaps | null = null;
let micDevices: MicDevice[] = [];
let activePage = "shortcuts";
let meterKey = "";
let peakHoldDb = -60;
let peakHoldAt = 0;

const micPanel = $("rec-mic-panel");
const micDeviceSelect = $<HTMLSelectElement>("rec-mic-device");
const voiceClarityRow = $("rec-voice-clarity-row");
const voiceClarityInput = $<HTMLInputElement>("rec-voice-clarity");
const meterFill = $("mic-meter-fill");
const meterPeak = $("mic-meter-peak");
const meterStatus = $("mic-meter-status");
const meterDb = $("mic-meter-db");

const dbToPct = (db: number) => Math.max(0, Math.min(100, ((db + 60) / 60) * 100));

function resetMeterUI(msg = "Speak to test your mic · aim for -12 to -6 dB") {
  peakHoldDb = -60;
  peakHoldAt = 0;
  meterFill.style.setProperty("--lvl", "0%");
  meterPeak.style.setProperty("--peak", "0%");
  meterPeak.style.setProperty("--peak-op", "0");
  meterDb.textContent = "Silent";
  meterDb.className = "mic-meter-db";
  meterStatus.textContent = msg;
}

function stopMicMeter() {
  if (!meterKey) return;
  meterKey = "";
  resetMeterUI();
  if (WINDOWS) void invoke("mic_meter_stop").catch(() => {});
}

function syncMicMeter() {
  if (!WINDOWS || activePage !== "recording" || !current?.recMic) {
    stopMicMeter();
    return;
  }
  const key = `${current.recMicDevice}|${current.recVoiceClarity ? 1 : 0}`;
  if (key === meterKey) return;
  meterKey = key;
  resetMeterUI();
  void invoke("mic_meter_start", {
    deviceId: current.recMicDevice,
    voiceClarity: current.recVoiceClarity,
  }).catch((err) => {
    meterStatus.textContent = String(err);
  });
}

void listen<MicLevel>("mic:level", ({ payload }) => {
  if (!meterKey) return;
  const now = performance.now();
  if (payload.peakDb >= peakHoldDb || now - peakHoldAt > 700) {
    peakHoldDb = payload.peakDb;
    peakHoldAt = now;
  } else {
    peakHoldDb = Math.max(-60, peakHoldDb - 0.8);
  }
  // Display RMS as the main solid bar (reflects perceived loudness) and peak as the crisp tick.
  const barDb = Math.max(payload.rmsDb, payload.peakDb - 6);
  meterFill.style.setProperty("--lvl", `${dbToPct(barDb).toFixed(1)}%`);
  meterPeak.style.setProperty("--peak", `${dbToPct(peakHoldDb).toFixed(1)}%`);
  meterPeak.style.setProperty("--peak-op", peakHoldDb > -58 ? "0.9" : "0");
  if (payload.clipping) {
    meterDb.textContent = "Clipping!";
    meterDb.className = "mic-meter-db clip";
  } else if (payload.peakDb <= -58) {
    meterDb.textContent = "Silent";
    meterDb.className = "mic-meter-db";
  } else {
    const shown = Math.round(payload.peakDb);
    meterDb.textContent = `${shown} dB`;
    meterDb.className = shown >= -4 ? "mic-meter-db hot" : shown >= -18 ? "mic-meter-db good" : "mic-meter-db";
  }
});

void listen<string>("mic:error", ({ payload }) => {
  if (!meterKey) return;
  resetMeterUI(payload);
});

void listen("mic:stopped", () => {
  if (!meterKey) return;
  meterKey = "";
  resetMeterUI("Paused while recording");
});

async function loadMics() {
  if (!WINDOWS) return;
  try {
    micDevices = await invoke<MicDevice[]>("record_mics");
    if (current) renderMicDevices(current);
  } catch {}
}

function renderMicDevices(v: SettingsView) {
  const defaultDev = micDevices.find((m) => m.isDefault);
  const options: [string, string][] = [
    ["", defaultDev ? `Default (${defaultDev.name})` : "Default microphone"],
    ...micDevices.map((m): [string, string] => [m.id, m.name]),
  ];
  micDeviceSelect.replaceChildren(...options.map(([val, label]) => new Option(label, val)));
  if (v.recMicDevice && !options.some(([val]) => val === v.recMicDevice)) {
    micDeviceSelect.add(new Option("Saved microphone (disconnected)", v.recMicDevice));
  }
  micDeviceSelect.value = v.recMicDevice;
}

/** "Intel® Quick Sync Video H.264 Encoder MFT" -> "Intel® Quick Sync Video H.264". */
const encoderName = (n: string) => n.replace(/\s*(Encoder\s*)?MFT$/i, "").replace(/\s*Encoder$/i, "");

function fillSelect(sel: HTMLSelectElement, options: [string, string][], value: string) {
  sel.replaceChildren(...options.map(([v, label]) => new Option(label, v)));
  // A value from settings.json that this PC no longer offers still shows (and still works).
  if (!options.some(([v]) => v === value)) sel.add(new Option(value === "0" ? "Auto" : value, value));
  sel.value = value;
}

function renderRecording(v: SettingsView) {
  $("rec-dir").textContent = v.recDir;
  $("rec-dir").title = v.recDir;
  $<HTMLInputElement>("rec-mic").checked = v.recMic;
  voiceClarityInput.checked = v.recVoiceClarity;
  micPanel.hidden = !WINDOWS || !v.recMic;
  voiceClarityRow.hidden = !WINDOWS || !v.recMic;
  if (WINDOWS) renderMicDevices(v);
  $<HTMLInputElement>("rec-sound").checked = v.recSystemAudio;
  $<HTMLInputElement>("rec-cursor").checked = v.recCursor;
  $<HTMLInputElement>("rec-cfr").checked = v.recConstantFps;
  $<HTMLInputElement>("rec-show-self").checked = v.recShowSelf;
  $<HTMLSelectElement>("rec-quality").value = v.recQuality;
  syncMicMeter();
  if (!caps) return;
  const [sw, sh, hz] = caps.screen;
  fillSelect(
    $<HTMLSelectElement>("rec-height"),
    caps.heights.map((h, i) => [i === 0 ? "0" : String(h), i === 0 ? `Native (${Math.round((sw * h) / sh)}×${h})` : `${h}p`]),
    String(v.recMaxHeight),
  );
  fillSelect(
    $<HTMLSelectElement>("rec-fps"),
    [["0", `Auto (${caps.hardware ? Math.min(60, hz || 60) : 30})`], ...caps.fps.map((f): [string, string] => [String(f), `${f} fps`])],
    String(v.recFps),
  );
  if (caps.plan) {
    const [w, h, fps, mbps] = caps.plan;
    const perMin = Math.round((mbps * 60) / 8);
    $("rec-plan").textContent = `Your screen records at ${w}×${h}, ${fps} fps, about ${mbps} Mbps (up to ${perMin} MB a minute while things move; less when still).`;
  }
}

async function loadCaps() {
  if (!CAN_RECORD) {
    $("rec-unsupported").hidden = false;
    $("rec-settings").hidden = true;
    return;
  }
  try {
    caps = await invoke<RecordCaps>("record_caps");
  } catch (err) {
    $("rec-device").textContent = String(err);
    return;
  }
  if (!caps.supported) {
    $("rec-device").textContent = "No video encoder found on this PC.";
    return;
  }
  const [mw, mh] = caps.max;
  $("rec-device").textContent = `${encoderName(caps.encoder)} (${caps.hardware ? "graphics chip: light on the CPU" : "on the CPU: kept to 1080p 30 fps"}), up to ${mw}×${mh}`;
  if (current) renderRecording(current);
}

async function saveRecording() {
  try {
    render(
      await invoke<SettingsView>("set_recording", {
        r: {
          fps: Number($<HTMLSelectElement>("rec-fps").value),
          quality: $<HTMLSelectElement>("rec-quality").value,
          maxHeight: Number($<HTMLSelectElement>("rec-height").value),
          mic: $<HTMLInputElement>("rec-mic").checked,
          micDevice: micDeviceSelect.value,
          voiceClarity: voiceClarityInput.checked,
          systemAudio: $<HTMLInputElement>("rec-sound").checked,
          cursor: $<HTMLInputElement>("rec-cursor").checked,
          constantFps: $<HTMLInputElement>("rec-cfr").checked,
          showSelf: $<HTMLInputElement>("rec-show-self").checked,
        },
      }),
    );
    await loadCaps(); // the summary line follows the new settings
  } catch (err) {
    showBanner(String(err));
    if (current) renderRecording(current);
  }
}
for (const id of ["rec-height", "rec-fps", "rec-quality", "rec-mic", "rec-mic-device", "rec-voice-clarity", "rec-sound", "rec-cursor", "rec-cfr", "rec-show-self"]) {
  $(id).addEventListener("change", () => void saveRecording());
}
$("open-rec-dir").addEventListener("click", () => {
  showBanner("");
  void invoke("open_rec_dir").catch((err) => showBanner(String(err)));
});
$("change-rec-dir").addEventListener("click", async () => {
  showBanner("");
  try {
    render(await invoke<SettingsView>("pick_rec_dir"));
  } catch (err) {
    showBanner(String(err));
  }
});
void loadCaps();
void loadMics();

// ---------------------------------------------------------------- saving & general

$("open-dir").addEventListener("click", () => {
  showBanner("");
  void invoke("open_save_dir").catch((err) => showBanner(String(err)));
});
$("change-dir").addEventListener("click", async () => {
  showBanner("");
  try {
    render(await invoke<SettingsView>("pick_save_dir"));
  } catch (err) {
    showBanner(String(err));
  }
});
$("reset-dir").addEventListener("click", async () => {
  showBanner("");
  try {
    render(await invoke<SettingsView>("reset_save_dir"));
  } catch (err) {
    showBanner(String(err));
  }
});

$<HTMLInputElement>("autostart").addEventListener("change", async (e) => {
  showBanner("");
  const enabled = (e.target as HTMLInputElement).checked;
  try {
    render(await invoke<SettingsView>("set_autostart", { enabled }));
  } catch (err) {
    $<HTMLInputElement>("autostart").checked = current.autostart;
    showBanner(String(err));
  }
});

// Pinning: Rust keeps it; the toolbar button and tray item change it too.
const pinning = $<HTMLInputElement>("pinning");
invoke<boolean>("get_pinning").then((on) => (pinning.checked = on), () => {});
listen<boolean>("pinning:changed", (e) => (pinning.checked = e.payload));
pinning.addEventListener("change", () => {
  showBanner("");
  void invoke("set_pinning", { enabled: pinning.checked }).catch((err) => showBanner(String(err)));
});

$<HTMLSelectElement>("history-days").addEventListener("change", async (e) => {
  showBanner("");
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
    showBanner(String(err));
  }
});

async function setAi(key?: string) {
  showBanner("");
  const provider = $<HTMLSelectElement>("ai-provider").value;
  try {
    render(await invoke<SettingsView>("set_ai", { provider, key }));
    $<HTMLInputElement>("ai-key").value = "";
  } catch (err) {
    showBanner(String(err));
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
  // Footer switch (like Silent Voice): a thumb slides to the chosen icon; roving tabindex.
  const buttons = [...document.querySelectorAll<HTMLButtonElement>("#theme button")];
  buttons.forEach((b, i) => {
    const on = b.dataset.themeChoice === t;
    b.setAttribute("aria-checked", String(on));
    b.tabIndex = on ? 0 : -1;
    if (on) $("theme").dataset.index = String(i);
  });
}

function chooseTheme(t: Theme) {
  try {
    if (t === "system") localStorage.removeItem(THEME_KEY);
    else localStorage.setItem(THEME_KEY, t);
  } catch {}
  applyTheme(t);
}
const THEMES: Theme[] = ["system", "light", "dark"];
document.querySelectorAll<HTMLButtonElement>("#theme button").forEach((b) =>
  b.addEventListener("click", () => chooseTheme(b.dataset.themeChoice as Theme)),
);
$("theme").addEventListener("keydown", (e) => {
  const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
  if (!step) return;
  e.preventDefault();
  const next = THEMES[(THEMES.indexOf(readTheme()) + step + 3) % 3];
  chooseTheme(next);
  document.querySelector<HTMLButtonElement>(`#theme [data-theme-choice="${next}"]`)?.focus();
});

// ---------------------------------------------------------------- info buttons
// The (i) next to a feature opens a short plain-English explanation under it.
document.querySelectorAll<HTMLButtonElement>("button.info").forEach((b) =>
  b.addEventListener("click", (e) => {
    e.preventDefault(); // inside a <label> row it would also flip the switch
    e.stopPropagation();
    const text = document.getElementById(b.getAttribute("aria-controls")!)!;
    const open = text.hidden;
    text.hidden = !open;
    b.setAttribute("aria-expanded", String(open));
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
  activePage = name;
  showBanner("");
  showError("");
  document.querySelectorAll<HTMLElement>("section.page").forEach((s) => (s.hidden = s.dataset.page !== name));
  navButtons.forEach((b) => (b.dataset.page === name ? b.setAttribute("aria-current", "page") : b.removeAttribute("aria-current")));
  if (name === "gallery") showGallery();
  else hideGallery();
  if (name === "recording") void loadMics();
  syncMicMeter();
}
navButtons.forEach((b) => b.addEventListener("click", () => showPage(b.dataset.page!)));
// Opens on Shortcuts, like a fresh start (owner's call: no "where you left off"), unless the
// tray or a card asked for a page (settings.html#gallery, take_settings_page, or "settings:page").
showPage(location.hash.slice(1) || "shortcuts");
void invoke<string | null>("take_settings_page")
  .then((p) => {
    if (p) showPage(p);
  })
  .catch(() => {});
void listen<string>("settings:page", (e) => showPage(e.payload));

void refresh().catch((err) => showBanner(String(err)));
// Back from Windows' keyboard/sound settings: refresh hotkey status and plugged-in mics.
window.addEventListener("focus", () => {
  if (!recording) {
    void refresh().catch((err) => showBanner(String(err)));
    if (activePage === "recording") void loadMics();
  }
});
$("use-prtsc").addEventListener("click", async () => {
  showBanner("");
  try {
    render(await invoke<SettingsView>("use_prtsc_alone"));
  } catch (err) {
    showBanner(String(err));
  }
});
$("open-prtsc-setting").addEventListener("click", () => {
  showBanner("");
  void invoke("open_prtsc_setting").catch((err) => showBanner(String(err)));
});
// Wayland binds hotkeys in the background (the desktop may ask first); show the result.
listen("hotkeys:changed", () => void refresh().catch((err) => showBanner(String(err))));

// ---------------------------------------------------------------- updates
getVersion().then((v) => ($("version").textContent = `v${v}`));

$("open-logs").addEventListener("click", () => {
  showBanner("");
  void invoke("open_logs").catch((err) => showBanner(String(err)));
});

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
  syncRail(state);
}

// The sidebar button (like Silent Voice): appears as soon as a new version is found and
// mirrors the install. Hidden while there's nothing to install; × hides it until next open.
const rail = $("rail-update");
const railBtn = $<HTMLButtonElement>("rail-update-btn");
const railLabel = railBtn.querySelector<HTMLElement>(".ru-label")!;
let railDismissed = false;
function syncRail(state: UpdState, p?: number) {
  const show = !!available && !railDismissed && ["available", "downloading", "installing", "done", "error"].includes(state);
  rail.hidden = !show;
  rail.dataset.state = state;
  railBtn.disabled = state === "downloading" || state === "installing" || state === "done";
  if (p !== undefined) rail.style.setProperty("--p", String(p));
  railLabel.textContent =
    state === "available"
      ? `Update to v${available?.version}`
      : state === "downloading"
        ? p
          ? `Updating… ${Math.round(p * 100)}%`
          : "Updating…"
        : state === "installing"
          ? "Installing…"
          : state === "done"
            ? "Restarting…"
            : "Update failed · retry";
}
railBtn.addEventListener("click", () => updateBtn.click());
$("rail-update-x").addEventListener("click", () => {
  railDismissed = true;
  rail.hidden = true;
});

const mb = (n: number) => (n / 1048576).toFixed(1);
listen<{ done: number; total: number | null }>("update:progress", ({ payload: { done, total } }) => {
  if (updateBtn.dataset.state !== "downloading") return;
  const p = total ? Math.min(done / total, 1) : 0;
  updateBtn.style.setProperty("--p", String(p));
  updateBtn.classList.toggle("unsized", !total);
  updateLabel.textContent = total ? `Downloading ${Math.round(p * 100)}%` : "Downloading…";
  updateStatus.textContent = total ? `${mb(done)} of ${mb(total)} MB` : `${mb(done)} MB`;
  syncRail("downloading", p);
});
listen("update:installing", () => setUpdate("installing", "Installing…", "Almost there. Sky Shot restarts on its own."));
listen("update:done", () => setUpdate("done", "Restarting", "Updated. Opening the new version…"));

/** At least `ms` long, so a fast answer doesn't flash the spinner. */
const atLeast = <T,>(p: Promise<T>, ms: number) => Promise.all([p, new Promise((r) => setTimeout(r, ms))]).then(([v]) => v);
let latestTimer = 0;

function showAvailable(u: { version: string; manual: boolean }) {
  available = u;
  setUpdate(
    "available",
    u.manual ? `Download ${u.version}` : `Update to ${u.version}`,
    u.manual
      ? `Version ${u.version} is available. Install it with your package manager or from the download page.`
      : `Version ${u.version} is available.`,
  );
}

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
    if (!u) {
      setUpdate("latest", "Up to date", "You have the latest version.");
      latestTimer = window.setTimeout(() => setUpdate("idle", "Check for updates"), 2600);
      return;
    }
    showAvailable(u);
  } catch (e) {
    setUpdate("error", available ? "Try again" : "Check for updates", `Couldn't update: ${e}`);
  }
});

// Look for a new version right after opening, so the sidebar button shows within a second or
// two (owner, 2026-12-06: like Silent Voice). Quiet: no spinner, nothing shown if it fails.
setTimeout(async () => {
  if (current?.storeManaged || updateBtn.dataset.state !== "idle") return; // Store-managed or user pressed Check
  try {
    const u = await invoke<{ version: string; manual: boolean } | null>("check_update");
    if (u && !current?.storeManaged && updateBtn.dataset.state === "idle") showAvailable(u);
  } catch {}
}, 400);
