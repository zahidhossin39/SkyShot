// Gallery page in Settings: every screenshot (searchable by the text in it) and recording.

import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { matches, snippet } from "./search";
import { isPrimaryMod } from "./platform";

type Entry = { id: string; created: number; width: number; height: number; text: string; starred: boolean; video?: string; seconds: number };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const page = document.querySelector<HTMLElement>('section[data-page="gallery"]')!;
const grid = $("grid");
const q = $<HTMLInputElement>("q");
const onlyStarred = $<HTMLInputElement>("only-starred");
const count = $("count");
const empty = $("empty");
const toast = $("gallery-toast");
const kindOf = () => document.querySelector<HTMLInputElement>('input[name="kind"]:checked')?.value ?? "all";

let entries: Entry[] = [];
let toastTimer = 0;

function say(text: string) {
  toast.textContent = text;
  toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (toast.hidden = true), 1400);
}

const DAY = 86_400_000;
function when(ms: number) {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const today = new Date().setHours(0, 0, 0, 0);
  if (ms >= today) return `Today ${time}`;
  if (ms >= today - DAY) return `Yesterday ${time}`;
  const sameYear = d.getFullYear() === new Date().getFullYear();
  return `${d.toLocaleDateString([], { day: "numeric", month: "short", year: sameYear ? undefined : "numeric" })} ${time}`;
}

/** 75.4 -> "1:15". */
function length(seconds: number) {
  const s = Math.round(seconds);
  const hms = [Math.floor(s / 3600), Math.floor(s / 60) % 60, s % 60];
  return hms[0] ? `${hms[0]}:${String(hms[1]).padStart(2, "0")}:${String(hms[2]).padStart(2, "0")}` : `${hms[1]}:${String(hms[2]).padStart(2, "0")}`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, props: Partial<HTMLElementTagNameMap[K]> = {}, ...kids: (Node | string)[]) {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
}

/** Gallery files come through the app's own `shot` protocol (see lib.rs). */
const shot = (name: string) => convertFileSrc(name, "shot");
const what = (e: Entry) => (e.video ? "Video" : "Image");
const videoStem = (p?: string) => (p ? p.split(/[\\/]/).pop()?.replace(/\.mp4$/i, "") ?? "" : "");
const isDefaultVideoName = (stem: string) => /^Sky Shot \d{4}-\d{2}-\d{2} \d{2}-\d{2}-\d{2}$/i.test(stem);
const cardTitle = (e: Entry) => {
  const stem = videoStem(e.video);
  return e.video && stem && !isDefaultVideoName(stem) ? stem : when(e.created);
};
const cardSub = (e: Entry) => {
  const stem = videoStem(e.video);
  if (e.video) return stem && !isDefaultVideoName(stem) ? `${when(e.created)} · ${e.width}×${e.height}` : `Video · ${e.width}×${e.height}`;
  return `Screenshot · ${e.width}×${e.height}`;
};

async function promptRename(e: Entry, nextName: string): Promise<boolean> {
  const trimmed = nextName.trim();
  if (!trimmed) {
    say("Enter a name for the video.");
    return false;
  }
  const resumeViewer = viewingId === e.id;
  if (resumeViewer) stopVideo(); // Windows won't rename an MP4 held open by <video>
  try {
    const newPath = await invoke<string>("history_rename", { id: e.id, name: trimmed });
    e.video = newPath;
    say(`Renamed to ${videoStem(newPath)}.mp4`);
    render();
    if (resumeViewer) view(e);
    return true;
  } catch (err) {
    say(String(err));
    // Reload the <video> stream without wiping an active rename form in #viewer-info.
    if (resumeViewer && e.video) {
      viewerVideo.dataset.id = e.id;
      viewerVideo.src = shot(`${e.id}.mp4`);
    }
    return false;
  }
}

const ICON_COPY = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="9" y="9" width="11" height="11" rx="2" /><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" /></svg>';
const ICON_RENAME = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 20h4l10.5-10.5a1.5 1.5 0 0 0 0-2.1l-1.9-1.9a1.5 1.5 0 0 0-2.1 0L4 16v4zM13.5 6.5l4 4" /></svg>';
const ICON_FOLDER = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3.5 7.5A2 2 0 0 1 5.5 5.5h4l2 2h7a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" /></svg>';
const ICON_TRASH = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M9.5 7V5a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v2M7 7l.8 12a1.5 1.5 0 0 0 1.5 1.4h5.4a1.5 1.5 0 0 0 1.5-1.4L17 7M10 11v6M14 11v6" /></svg>';

function iconBtn(svg: string, label: string, className = "") {
  const b = el("button", { className: `icon-btn ${className}`.trim(), title: label });
  b.setAttribute("aria-label", label);
  b.innerHTML = svg;
  return b;
}

function card(e: Entry, query: string) {
  const img = el("img", { loading: "lazy", alt: "", src: shot(`${e.id}.thumb.png`) });
  img.onerror = () => img.classList.add("missing"); // a recording saved without a thumbnail
  const thumb = el("button", { className: e.video ? "thumb video" : "thumb", title: e.video ? "Play" : "View" }, img);
  if (e.video) {
    const play = el("span", { className: "play" });
    play.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 4.5v15l12.5-7.5z" /></svg>';
    thumb.append(play, el("span", { className: "length", textContent: length(e.seconds) }));
  }
  thumb.onclick = () => view(e);

  const star = el("button", { className: "star thumb-star", title: e.starred ? "Starred: kept forever" : "Star to keep forever" });
  star.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3.6l2.6 5.3 5.8.8-4.2 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.2-4.1 5.8-.8z" /></svg>';
  star.setAttribute("aria-pressed", String(e.starred));
  star.setAttribute("aria-label", "Star");
  star.onclick = async (ev) => {
    ev.stopPropagation();
    await invoke("history_star", { id: e.id, starred: !e.starred });
    e.starred = !e.starred;
    render();
  };

  const thumbWrap = el("div", { className: "thumb-wrap" }, thumb, star);

  const titleEl = el("div", { className: "card-title", textContent: cardTitle(e), title: e.video ? `${videoStem(e.video)}.mp4` : cardTitle(e) });
  const subEl = el("div", { className: "card-sub", textContent: cardSub(e) });
  const info = el("div", { className: "card-info" }, titleEl, subEl);

  let renameBtn: HTMLButtonElement | null = null;
  if (e.video) {
    renameBtn = iconBtn(ICON_RENAME, "Rename video", "edit-name");
    renameBtn.onclick = () => {
      if (titleEl.querySelector("form")) return;
      const input = Object.assign(document.createElement("input"), {
        type: "text",
        className: "video-name-input",
        value: videoStem(e.video),
        autocomplete: "off",
        spellcheck: false,
      });
      input.setAttribute("aria-label", "Video name");
      const saveBtn = el("button", { type: "submit", className: "video-name-save", textContent: "Save" });
      const form = el("form", { className: "video-name-form" }, input, saveBtn);
      titleEl.replaceChildren(form);
      input.focus();
      input.select();
      const cancel = () => {
        titleEl.textContent = cardTitle(e);
      };
      input.addEventListener("keydown", (ev) => {
        if (ev.key === "Escape") {
          ev.preventDefault();
          ev.stopPropagation();
          cancel();
        }
      });
      form.addEventListener("submit", async (ev) => {
        ev.preventDefault();
        saveBtn.disabled = true;
        const ok = await promptRename(e, input.value);
        if (!ok) {
          saveBtn.disabled = false;
          input.focus();
        }
      });
    };
  }

  const parts = query ? snippet(e.text, query) : null;
  const snip = parts && el("p", { className: "snip" }, parts[0], el("mark", { textContent: parts[1] }), parts[2]);

  const copyBtn = iconBtn(ICON_COPY, "Copy");
  copyBtn.onclick = () => copy(e);
  const reveal = iconBtn(ICON_FOLDER, "Show in folder");
  reveal.onclick = () => invoke("history_reveal", { id: e.id }).catch((err) => say(String(err)));
  // Two clicks to delete, without a dialog: the first arms it for 3 s. A video goes to the Recycle Bin.
  const del = iconBtn(ICON_TRASH, e.video ? "Delete (moves video to Recycle Bin)" : "Delete", "del");
  let armed = 0;
  del.onclick = async () => {
    if (!armed) {
      del.textContent = "Sure?";
      del.classList.add("confirm");
      armed = window.setTimeout(() => {
        armed = 0;
        del.innerHTML = ICON_TRASH;
        del.classList.remove("confirm");
      }, 3000);
      return;
    }
    clearTimeout(armed);
    try {
      await invoke("history_delete", { id: e.id });
    } catch (err) {
      return say(String(err));
    }
    entries = entries.filter((x) => x.id !== e.id);
    if (e.video) say("Moved to the Recycle Bin");
    render();
  };

  return el(
    "article",
    { className: "card" },
    thumbWrap,
    info,
    ...(snip ? [snip] : []),
    el("div", { className: "actions" }, copyBtn, ...(renameBtn ? [renameBtn] : []), reveal, del),
  );
}

async function copy(e: Entry) {
  try {
    await invoke("history_copy", { id: e.id });
    say(`${what(e)} copied`);
  } catch (err) {
    say(String(err));
  }
}

// ---------------------------------------------------------------- viewer
// The full image, or the video playing, right here. ← → step through what the grid shows.

const viewer = $("viewer");
const viewerStage = $("viewer-stage");
const viewerImg = $<HTMLImageElement>("viewer-img");
const viewerVideo = $<HTMLVideoElement>("viewer-video");
const viewerZoomGroup = $("viewer-zoom-group");
const viewerZoomOut = $<HTMLButtonElement>("viewer-zoom-out");
const viewerZoomReset = $<HTMLButtonElement>("viewer-zoom-reset");
const viewerZoomIn = $<HTMLButtonElement>("viewer-zoom-in");
let viewingId: string | null = null;
let shown: Entry[] = [];

// 0 = Fit to window; >0 = scale multiplier of natural image pixels (1 = 100%).
const MAX_ZOOM = 8;
let zoom = 0;
let panX = 0;
let panY = 0;
let panDrag: { id: number; startX: number; startY: number; panX: number; panY: number; moved: boolean } | null = null;
let suppressStageClick = false;

function fitScale() {
  const nw = viewerImg.naturalWidth;
  const nh = viewerImg.naturalHeight;
  const sw = viewerStage.clientWidth;
  const sh = viewerStage.clientHeight;
  if (!nw || !nh || !sw || !sh) return 1;
  return Math.min(1, sw / nw, sh / nh);
}

function clampPan() {
  if (!zoom) {
    panX = 0;
    panY = 0;
    return;
  }
  const maxX = Math.max(0, (viewerImg.naturalWidth * zoom - viewerStage.clientWidth) / 2);
  const maxY = Math.max(0, (viewerImg.naturalHeight * zoom - viewerStage.clientHeight) / 2);
  panX = Math.max(-maxX, Math.min(maxX, panX));
  panY = Math.max(-maxY, Math.min(maxY, panY));
}

function applyZoom() {
  clampPan();
  const zoomed = zoom > 0;
  viewerImg.classList.toggle("zoomed", zoomed);
  viewerImg.style.transform = zoomed ? `translate(${Math.round(panX)}px, ${Math.round(panY)}px) scale(${zoom})` : "";
  viewerZoomReset.textContent = zoomed ? `${Math.round(zoom * 100)}%` : "Fit";
  viewerZoomOut.disabled = !zoomed;
  viewerZoomIn.disabled = zoomed && zoom >= MAX_ZOOM - 0.01;
}

function resetZoom() {
  zoom = 0;
  panX = 0;
  panY = 0;
  panDrag = null;
  viewerImg.classList.remove("panning");
  applyZoom();
}

function setZoom(next: number, clientX?: number, clientY?: number) {
  const cur = currentViewing();
  if (!cur || cur.video || !viewerImg.naturalWidth) return;
  const fit = fitScale();
  if (next <= fit * 1.02) {
    resetZoom();
    return;
  }
  const clamped = Math.min(MAX_ZOOM, next);
  const old = zoom || fit;
  if (clientX !== undefined && clientY !== undefined) {
    const r = viewerStage.getBoundingClientRect();
    const cx = clientX - (r.left + r.width / 2);
    const cy = clientY - (r.top + r.height / 2);
    const ratio = clamped / old;
    panX = cx - (cx - panX) * ratio;
    panY = cy - (cy - panY) * ratio;
  } else if (!zoom && viewerImg.naturalHeight > viewerImg.naturalWidth * 1.8) {
    // Tall scrolling capture: start at the top when zooming in from Fit.
    zoom = clamped;
    panX = 0;
    panY = Math.max(0, (viewerImg.naturalHeight * zoom - viewerStage.clientHeight) / 2);
    applyZoom();
    return;
  } else {
    const ratio = clamped / old;
    panX *= ratio;
    panY *= ratio;
  }
  zoom = clamped;
  applyZoom();
}

function toggleReadableZoom(clientX?: number, clientY?: number) {
  if (zoom > 0) {
    resetZoom();
    return;
  }
  const nw = viewerImg.naturalWidth;
  const sw = viewerStage.clientWidth;
  if (!nw || !sw) return;
  const fit = fitScale();
  const target = fit >= 0.95 ? 2 : Math.min(1, Math.max(fit * 2, (sw * 0.92) / nw));
  setZoom(target, clientX, clientY);
}

const currentViewing = () => (viewingId ? entries.find((x) => x.id === viewingId) ?? null : null);

function stopVideo() {
  viewerVideo.pause();
  viewerVideo.removeAttribute("src");
  viewerVideo.load(); // lets go of the file
  delete viewerVideo.dataset.id;
}

function view(e: Entry | null) {
  viewingId = e ? e.id : null;
  viewer.hidden = !e;
  if (!e) {
    delete viewerImg.dataset.id;
    resetZoom();
    stopVideo();
    return;
  }
  viewerImg.hidden = !!e.video;
  viewerVideo.hidden = !e.video;
  viewerZoomGroup.hidden = !!e.video;
  if (e.video) {
    delete viewerImg.dataset.id;
    resetZoom();
    if (viewerVideo.dataset.id !== e.id) {
      viewerVideo.dataset.id = e.id;
      viewerVideo.src = shot(`${e.id}.mp4`);
      void viewerVideo.play().catch(() => {}); // autoplay; the controls are there if it is refused
    }
  } else {
    stopVideo();
    if (viewerImg.dataset.id !== e.id) {
      viewerImg.dataset.id = e.id;
      resetZoom();
      viewerImg.src = shot(`${e.id}.png`);
    }
  }
  const i = shown.findIndex((x) => x.id === e.id);
  $("viewer-info").textContent = e.video
    ? `${videoStem(e.video)} · ${length(e.seconds)}`
    : `${when(e.created)} · ${e.width}×${e.height}`;
  $<HTMLButtonElement>("viewer-rename").hidden = !e.video;
  $<HTMLButtonElement>("viewer-prev").disabled = i <= 0;
  $<HTMLButtonElement>("viewer-next").disabled = i < 0 || i >= shown.length - 1;
}

function step(d: number) {
  const i = viewingId ? shown.findIndex((x) => x.id === viewingId) : -1;
  if (i >= 0 && shown[i + d]) view(shown[i + d]);
}

$("viewer-prev").onclick = () => step(-1);
$("viewer-next").onclick = () => step(1);
$("viewer-rename").onclick = () => {
  const cur = currentViewing();
  if (!cur?.video) return;
  const info = $("viewer-info");
  if (info.querySelector("form")) return;
  const input = Object.assign(document.createElement("input"), {
    type: "text",
    className: "viewer-rename-input",
    value: videoStem(cur.video),
    autocomplete: "off",
    spellcheck: false,
  });
  input.setAttribute("aria-label", "Video name");
  const saveBtn = el("button", { type: "submit", className: "viewer-rename-save", textContent: "Save" });
  const form = el("form", { className: "viewer-rename-form" }, input, saveBtn);
  info.replaceChildren(form);
  input.focus();
  input.select();
  const restore = () => {
    info.textContent = `${videoStem(cur.video)} · ${length(cur.seconds)}`;
  };
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      restore();
    }
  });
  form.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    saveBtn.disabled = true;
    const ok = await promptRename(cur, input.value);
    if (!ok) {
      saveBtn.disabled = false;
      input.focus();
    }
  });
};
$("viewer-copy").onclick = () => {
  const cur = currentViewing();
  if (cur) void copy(cur);
};
$("viewer-back").onclick = () => view(null);
$("viewer-close").onclick = () => view(null);
viewerZoomIn.onclick = () => setZoom((zoom || fitScale()) * 1.4);
viewerZoomOut.onclick = () => setZoom((zoom || fitScale()) / 1.4);
viewerZoomReset.onclick = () => toggleReadableZoom();

viewerStage.addEventListener("click", (ev) => {
  if (suppressStageClick) {
    suppressStageClick = false;
    return;
  }
  if (ev.target === viewerStage) view(null);
});
viewer.addEventListener("click", (ev) => ev.target === viewer && view(null)); // click the backdrop

viewerImg.addEventListener("dblclick", (ev) => {
  ev.preventDefault();
  toggleReadableZoom(ev.clientX, ev.clientY);
});

viewerStage.addEventListener(
  "wheel",
  (ev) => {
    const cur = currentViewing();
    if (!cur || cur.video) return;
    ev.preventDefault();
    const factor = ev.deltaY < 0 ? 1.25 : 1 / 1.25;
    setZoom((zoom || fitScale()) * factor, ev.clientX, ev.clientY);
  },
  { passive: false },
);

viewerImg.addEventListener("pointerdown", (ev) => {
  if (ev.button !== 0 || !zoom) return;
  ev.preventDefault();
  viewerImg.setPointerCapture(ev.pointerId);
  panDrag = { id: ev.pointerId, startX: ev.clientX, startY: ev.clientY, panX, panY, moved: false };
  viewerImg.classList.add("panning");
});

viewerImg.addEventListener("pointermove", (ev) => {
  if (!panDrag || panDrag.id !== ev.pointerId) return;
  const dx = ev.clientX - panDrag.startX;
  const dy = ev.clientY - panDrag.startY;
  if (Math.hypot(dx, dy) > 4) panDrag.moved = true;
  panX = panDrag.panX + dx;
  panY = panDrag.panY + dy;
  applyZoom();
});

function endPan(ev: PointerEvent) {
  if (!panDrag || panDrag.id !== ev.pointerId) return;
  if (panDrag.moved) {
    suppressStageClick = true;
    setTimeout(() => (suppressStageClick = false), 0);
  }
  panDrag = null;
  viewerImg.classList.remove("panning");
}
viewerImg.addEventListener("pointerup", endPan);
viewerImg.addEventListener("pointercancel", endPan);
window.addEventListener("resize", () => zoom > 0 && applyZoom());

function render() {
  const query = q.value.trim();
  const kind = kindOf();
  shown = entries.filter(
    (e) => (!onlyStarred.checked || e.starred) && (kind === "all" || (kind === "videos") === !!e.video) && matches(e.text, query),
  );
  grid.replaceChildren(...shown.map((e) => card(e, query)));
  const videos = entries.filter((e) => e.video).length;
  const total = `${entries.length - videos} shots${videos ? `, ${videos} videos` : ""}`;
  count.textContent = query || onlyStarred.checked || kind !== "all" ? `${shown.length} of ${entries.length}` : total;
  empty.hidden = shown.length > 0;
  empty.textContent = !entries.length
    ? "Nothing here yet. Every screenshot you copy or save, and every recording, shows up here."
    : query
      ? "Nothing matches. Search looks at the text in each screenshot (hidden or redacted text isn't included)."
      : kind === "videos"
        ? "No recordings yet."
        : "Nothing to show with these filters.";
  if (viewingId !== null) view(currentViewing());
}

let pendingReload = false;
const isRenamingInGallery = () => !!grid.querySelector(".video-name-form") || !!$("viewer-info").querySelector("form");

async function load() {
  pendingReload = false;
  const list = await invoke<{ entries: Entry[] }>("history_list");
  entries = list.entries;
  render();
}

function reloadIfIdle() {
  if (page.hidden) return;
  if (isRenamingInGallery()) {
    pendingReload = true;
    return;
  }
  void load();
}

function flushPendingReload() {
  if (pendingReload && !page.hidden && !isRenamingInGallery()) {
    void load();
  }
}

q.addEventListener("input", render);
onlyStarred.addEventListener("change", render);
document.querySelectorAll<HTMLInputElement>('input[name="kind"]').forEach((r) => r.addEventListener("change", render));
window.addEventListener("keydown", (e) => {
  if (page.hidden) return;
  if (document.activeElement instanceof HTMLInputElement && document.activeElement !== q) return;
  const viewing = currentViewing();
  if (viewing) {
    if (e.key === "Escape") view(null);
    else if (e.key === "ArrowLeft" && document.activeElement !== viewerVideo) step(-1);
    else if (e.key === "ArrowRight" && document.activeElement !== viewerVideo) step(1);
    else if (!viewing.video && (e.key === "+" || e.key === "=")) setZoom((zoom || fitScale()) * 1.4);
    else if (!viewing.video && (e.key === "-" || e.key === "_")) setZoom((zoom || fitScale()) / 1.4);
    else if (!viewing.video && e.key === "0") resetZoom();
    else if (!viewing.video && zoom > 0 && e.key === "ArrowUp") {
      panY += 120;
      applyZoom();
    } else if (!viewing.video && zoom > 0 && e.key === "ArrowDown") {
      panY -= 120;
      applyZoom();
    } else if (isPrimaryMod(e) && e.key.toLowerCase() === "c") void copy(viewing);
    else return;
    return e.preventDefault();
  }
  if ((isPrimaryMod(e) && e.key.toLowerCase() === "f") || (e.key === "/" && document.activeElement !== q)) {
    e.preventDefault();
    q.focus();
    q.select();
  }
  if (e.key === "Escape" && q.value) {
    q.value = "";
    render();
  }
});
listen("history:changed", reloadIfIdle);
document.addEventListener("focusout", () => window.setTimeout(flushPendingReload, 0));

/** The page was shown: fresh list (shots taken while Settings sat on another page). */
export function showGallery() {
  void load().catch((err) => say(String(err)));
}

/** The page was left: stop a playing video. */
export function hideGallery() {
  view(null);
}
