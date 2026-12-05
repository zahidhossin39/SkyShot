// Sky Shot's notification card. Rust (toast.rs) shows the window and sends a "toast" event;
// this page fills the card, animates it, and hides itself after a while (paused on hover).
// Progress cards (scrolling capture) stay up until replaced.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Toast = {
  kind: "progress" | "done" | "info" | "error";
  title: string;
  body: string;
  stoppable: boolean;
  thumb: string | null;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const card = $("card");
const title = $("title");
const body = $("body");
const thumb = $<HTMLImageElement>("thumb");
const stop = $<HTMLButtonElement>("stop");
const open = $<HTMLButtonElement>("open");

/** How long each kind stays up, ms. */
const STAY_MS: Record<Toast["kind"], number> = { progress: 0, done: 5000, info: 4500, error: 8000 };

let timer = 0;
let hovered = false;
let kind: Toast["kind"] = "info";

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
  if (ms && !hovered) timer = window.setTimeout(leave, ms);
}

/** Fade out, then hide the window. A timer, not animationend: that event never comes when the
 *  page isn't painting, and the window would stay up, invisible but catching clicks. */
function leave() {
  clearTimeout(timer);
  card.classList.add("leaving");
  timer = window.setTimeout(() => {
    card.hidden = true;
    card.classList.remove("leaving");
    void invoke("toast_hide");
  }, LEAVE_MS);
}
const LEAVE_MS = 200;

function show(t: Toast) {
  syncTheme();
  const fresh = card.hidden || card.classList.contains("leaving");
  card.classList.remove("leaving");
  kind = t.kind;
  card.dataset.kind = t.kind;
  title.textContent = t.title;
  body.textContent = t.body;
  body.title = t.body;
  thumb.hidden = !t.thumb;
  if (t.thumb) thumb.src = t.thumb;
  stop.hidden = !t.stoppable;
  stop.disabled = false;
  stop.textContent = "Stop";
  open.hidden = t.kind !== "done";
  if (fresh) {
    card.hidden = false;
    // Restart the entrance animation for a card that was gone.
    card.style.animation = "none";
    void card.offsetWidth;
    card.style.animation = "";
  }
  schedule();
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
  void invoke("scroll_stop");
});
const openHistory = () => {
  void invoke("open_history_window");
  leave();
};
open.addEventListener("click", (e) => {
  e.stopPropagation();
  openHistory();
});
card.addEventListener("click", () => {
  if (kind === "done") openHistory();
});

void listen<Toast>("toast", (e) => show(e.payload));
