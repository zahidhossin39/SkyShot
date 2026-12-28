// Sky Shot's notification card. Rust (toast.rs) shows the window and sends a "toast" event;
// this page fills the card, animates it, and hides itself after a while (paused on hover).
// Progress cards (scrolling capture) stay up until replaced. The recording bar shows for a few
// seconds (at the start, and when the tray icon is clicked) so nothing sits on screen.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Toast = {
  kind: "progress" | "done" | "info" | "error" | "recording";
  title: string;
  body: string;
  stoppable: boolean;
  thumb: string | null;
  /** Recording bar: paused (the button says Resume). */
  paused: boolean;
  /** Done card: show a Copy button (copies the screenshot or video file). */
  canCopy: boolean;
  /** Done card: show a Save button (saves the screenshot to the Screenshots folder). */
  canSave: boolean;
  /** Done card for a video: enables the Rename button and copies as a video file. */
  isVideo: boolean;
  /** Done card for a video: current filename without `.mp4`, enabling the Rename button. */
  videoName?: string;
  /** Done card for a video: open the name box right away (stays up until saved or dismissed). */
  askName?: boolean;
  /** Monotonic id stamped by Rust; sent back on toast_hide so stale hides are ignored. */
  id?: number;
  /** Timer tick: update a card that's showing, never bring one back. */
  refresh: boolean;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const card = $("card");
const title = $("title");
const body = $("body");
const thumb = $<HTMLImageElement>("thumb");
const actions = $("actions");
const stop = $<HTMLButtonElement>("stop");
const open = $<HTMLButtonElement>("open");
const copyBtn = $<HTMLButtonElement>("copy");
const saveBtn = $<HTMLButtonElement>("save");
const pause = $<HTMLButtonElement>("pause");
const renameBtn = $<HTMLButtonElement>("rename");
const renameSave = $<HTMLButtonElement>("rename-save");
const renameForm = $<HTMLFormElement>("rename-form");
const renameInput = $<HTMLInputElement>("rename-input");
const renameErr = $("rename-err");

/** How long each kind stays up, ms. */
const STAY_MS: Record<Toast["kind"], number> = { progress: 0, recording: 3500, done: 6000, info: 4500, error: 8000 };

let timer = 0;
let copyResetTimer = 0;
let hovered = false;
let renaming = false;
let toastGen = 0;
let currentToastId: number | null = null;
let kind: Toast["kind"] = "info";
let canCopy = false;
let canSave = false;
let isVideo = false;
let videoName = "";

function syncTheme() {
  let t: string | null = null;
  try {
    t = localStorage.getItem("shutter-theme");
  } catch {}
  if (t === "light" || t === "dark") document.documentElement.dataset.theme = t;
  else delete document.documentElement.dataset.theme;
}
window.addEventListener("storage", (e) => {
  if (e.key === "shutter-theme" || e.key === null) syncTheme();
});

function schedule() {
  clearTimeout(timer);
  const ms = STAY_MS[kind];
  if (ms && !hovered && !renaming) timer = window.setTimeout(leave, ms);
}

function syncActionBar() {
  const showActions = !renaming && (!pause.hidden || !stop.hidden || !copyBtn.hidden || !saveBtn.hidden || !renameBtn.hidden || !open.hidden);
  actions.hidden = !showActions;
}

function exitRename() {
  if (!renaming) return;
  renaming = false;
  card.classList.remove("renaming");
  renameForm.hidden = true;
  renameErr.hidden = true;
  renameErr.textContent = "";
  body.hidden = false;
  copyBtn.hidden = !(kind === "done" && canCopy);
  saveBtn.hidden = !(kind === "done" && canSave);
  open.hidden = kind !== "done";
  renameBtn.hidden = !(kind === "done" && isVideo && videoName);
  syncActionBar();
  void invoke("toast_set_focusable", { focusable: false }).catch(() => {});
  schedule();
}

function startRename() {
  if (!videoName || renaming) return;
  renaming = true;
  clearTimeout(timer);
  card.classList.add("renaming");
  body.hidden = true;
  actions.hidden = true;
  renameForm.hidden = false;
  renameErr.hidden = true;
  renameInput.value = videoName;
  void invoke("toast_set_focusable", { focusable: true })
    .catch(() => {})
    .finally(() => {
      renameInput.focus();
      renameInput.select();
    });
}

async function submitRename() {
  const next = renameInput.value.trim();
  if (!next) {
    renameErr.textContent = "Enter a name for the video.";
    renameErr.hidden = false;
    renameInput.focus();
    return;
  }
  if (next === videoName) {
    title.textContent = `Saved as ${videoName}.mp4`;
    exitRename();
    return;
  }
  const gen = toastGen;
  renameSave.disabled = true;
  try {
    const saved = await invoke<string>("record_rename", { name: next });
    if (gen !== toastGen) return; // a newer toast took over while renaming
    videoName = saved;
    title.textContent = `Saved as ${saved}.mp4`;
    exitRename();
  } catch (err) {
    if (gen !== toastGen) return;
    renameErr.textContent = String(err);
    renameErr.hidden = false;
    renameInput.focus();
  } finally {
    if (gen === toastGen) renameSave.disabled = false;
  }
}

/** Fade out, then hide the window. A timer, not animationend: that event never comes when the
 *  page isn't painting, and the window would stay up, invisible but catching clicks. */
function leave() {
  const hideId = currentToastId;
  toastGen++;
  clearTimeout(copyResetTimer);
  exitRename();
  clearTimeout(timer);
  card.classList.add("leaving");
  timer = window.setTimeout(() => {
    card.hidden = true;
    card.classList.remove("leaving");
    void invoke("toast_hide", hideId ? { id: hideId } : {});
  }, LEAVE_MS);
}
const LEAVE_MS = 200;

function show(t: Toast) {
  syncTheme();
  const fresh = card.hidden || card.classList.contains("leaving");
  if (t.refresh && (fresh || kind !== t.kind)) return;
  if (!t.refresh) {
    toastGen++;
    clearTimeout(copyResetTimer);
    exitRename();
    currentToastId = t.id ?? null;
  }
  card.classList.remove("leaving");
  const wasStopping = kind === t.kind && stop.disabled;
  kind = t.kind;
  canCopy = !!t.canCopy;
  canSave = !!t.canSave;
  isVideo = !!t.isVideo;
  if (!t.refresh) {
    videoName = t.videoName ?? "";
    copyBtn.disabled = false;
    copyBtn.textContent = "Copy";
    saveBtn.disabled = false;
    saveBtn.textContent = "Save";
  }
  card.dataset.kind = t.kind;
  card.toggleAttribute("data-paused", t.kind === "recording" && t.paused);
  title.textContent = t.title;
  body.textContent = t.body;
  body.title = t.body;
  thumb.hidden = !t.thumb;
  if (t.thumb) thumb.src = t.thumb;
  stop.hidden = !t.stoppable;
  // The recording bar updates twice a second: keep a pressed Stop pressed.
  if (!wasStopping) {
    stop.disabled = false;
    stop.textContent = "Stop";
  }
  pause.hidden = t.kind !== "recording";
  pause.textContent = t.paused ? "Resume" : "Pause";
  copyBtn.hidden = !(t.kind === "done" && canCopy) || renaming;
  saveBtn.hidden = !(t.kind === "done" && canSave) || renaming;
  open.hidden = t.kind !== "done" || renaming;
  open.textContent = "Open";
  renameBtn.hidden = !(t.kind === "done" && isVideo && videoName) || renaming;
  syncActionBar();
  if (fresh) {
    card.hidden = false;
    // Restart the entrance animation for a card that was gone.
    card.style.animation = "none";
    void card.offsetWidth;
    card.style.animation = "";
  }
  // A tick keeps the countdown going; it doesn't restart it.
  if (!t.refresh) {
    if (t.kind === "done" && t.askName && videoName) startRename();
    else schedule();
  }
}

card.addEventListener("mouseenter", () => {
  hovered = true;
  clearTimeout(timer);
});
card.addEventListener("mouseleave", () => {
  hovered = false;
  schedule();
});
$("close").addEventListener("click", (e) => {
  e.stopPropagation();
  leave();
});
stop.addEventListener("click", (e) => {
  e.stopPropagation();
  stop.disabled = true;
  stop.textContent = "Stopping…";
  void invoke(kind === "recording" ? "record_stop" : "scroll_stop");
});
pause.addEventListener("click", (e) => {
  e.stopPropagation();
  void invoke("record_pause");
});
copyBtn.addEventListener("click", async (e) => {
  e.stopPropagation();
  const gen = toastGen;
  clearTimeout(copyResetTimer);
  copyBtn.disabled = true;
  try {
    await invoke("toast_copy", { isVideo });
    if (gen !== toastGen) return;
    copyBtn.textContent = "Copied";
    copyResetTimer = window.setTimeout(() => {
      if (gen === toastGen) {
        copyBtn.textContent = "Copy";
        copyBtn.disabled = false;
      }
    }, 1600);
  } catch (err) {
    if (gen !== toastGen) return;
    body.textContent = String(err);
    body.title = body.textContent;
    copyBtn.disabled = false;
  }
});
saveBtn.addEventListener("click", async (e) => {
  e.stopPropagation();
  const gen = toastGen;
  saveBtn.disabled = true;
  saveBtn.textContent = "Saving…";
  try {
    const fileName = await invoke<string>("toast_save");
    if (gen !== toastGen) return;
    saveBtn.textContent = "Saved";
    body.textContent = `Saved as ${fileName} · in Gallery`;
    body.title = body.textContent;
  } catch (err) {
    if (gen !== toastGen) return;
    saveBtn.textContent = "Save";
    saveBtn.disabled = false;
    body.textContent = String(err);
    body.title = body.textContent;
  }
});
renameBtn.addEventListener("click", (e) => {
  e.stopPropagation();
  startRename();
});
renameForm.addEventListener("click", (e) => e.stopPropagation());
renameForm.addEventListener("submit", (e) => {
  e.preventDefault();
  void submitRename();
});
renameInput.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    e.stopPropagation();
    exitRename();
  }
});
const openGallery = () => {
  void invoke("open_gallery_window");
  leave();
};
open.addEventListener("click", (e) => {
  e.stopPropagation();
  openGallery();
});
card.addEventListener("click", () => {
  if (kind === "done" && !renaming) openGallery();
});

void listen<Toast>("toast", (e) => show(e.payload));
