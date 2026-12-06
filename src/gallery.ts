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
export function length(seconds: number) {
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

  const star = el("button", { className: "star", title: e.starred ? "Starred: kept forever" : "Star to keep forever" });
  star.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3.6l2.6 5.3 5.8.8-4.2 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.2-4.1 5.8-.8z" /></svg>';
  star.setAttribute("aria-pressed", String(e.starred));
  star.setAttribute("aria-label", "Star");
  star.onclick = async () => {
    await invoke("history_star", { id: e.id, starred: !e.starred });
    e.starred = !e.starred;
    render();
  };

  const meta = el("div", { className: "meta" }, el("time", { textContent: when(e.created) }), el("span", { className: "dims", textContent: `${e.width}×${e.height}` }), star);

  const parts = query ? snippet(e.text, query) : null;
  const snip = parts && el("p", { className: "snip" }, parts[0], el("mark", { textContent: parts[1] }), parts[2]);

  const copyBtn = el("button", { textContent: "Copy" });
  copyBtn.onclick = () => copy(e);
  const reveal = el("button", { textContent: "Show in folder" });
  reveal.onclick = () => invoke("history_reveal", { id: e.id }).catch((err) => say(String(err)));
  // Two clicks to delete, without a dialog: the first arms it for 3 s. A video goes to the Recycle Bin.
  const del = el("button", { className: "del", textContent: "Delete", title: e.video ? "Moves the video to the Recycle Bin" : "" });
  let armed = 0;
  del.onclick = async () => {
    if (!armed) {
      del.textContent = "Sure?";
      del.classList.add("confirm");
      armed = window.setTimeout(() => {
        armed = 0;
        del.textContent = "Delete";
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

  return el("article", { className: "card" }, thumb, meta, ...(snip ? [snip] : []), el("div", { className: "actions" }, copyBtn, reveal, del));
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
const viewerImg = $<HTMLImageElement>("viewer-img");
const viewerVideo = $<HTMLVideoElement>("viewer-video");
let viewingId: string | null = null;
let shown: Entry[] = [];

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
    stopVideo();
    return;
  }
  viewerImg.hidden = !!e.video;
  viewerVideo.hidden = !e.video;
  if (e.video) {
    delete viewerImg.dataset.id;
    if (viewerVideo.dataset.id !== e.id) {
      viewerVideo.dataset.id = e.id;
      viewerVideo.src = shot(`${e.id}.mp4`);
      void viewerVideo.play().catch(() => {}); // autoplay; the controls are there if it is refused
    }
  } else {
    stopVideo();
    if (viewerImg.dataset.id !== e.id) {
      viewerImg.dataset.id = e.id;
      viewerImg.src = shot(`${e.id}.png`);
    }
  }
  const i = shown.findIndex((x) => x.id === e.id);
  $("viewer-info").textContent = `${when(e.created)} · ${e.video ? length(e.seconds) : `${e.width}×${e.height}`}`;
  $<HTMLButtonElement>("viewer-prev").disabled = i <= 0;
  $<HTMLButtonElement>("viewer-next").disabled = i < 0 || i >= shown.length - 1;
}

function step(d: number) {
  const i = viewingId ? shown.findIndex((x) => x.id === viewingId) : -1;
  if (i >= 0 && shown[i + d]) view(shown[i + d]);
}

$("viewer-prev").onclick = () => step(-1);
$("viewer-next").onclick = () => step(1);
$("viewer-copy").onclick = () => {
  const cur = currentViewing();
  if (cur) void copy(cur);
};
$("viewer-close").onclick = () => view(null);
viewer.addEventListener("click", (ev) => ev.target === viewer && view(null)); // click the backdrop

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

async function load() {
  const list = await invoke<{ entries: Entry[] }>("history_list");
  entries = list.entries;
  render();
}

q.addEventListener("input", render);
onlyStarred.addEventListener("change", render);
document.querySelectorAll<HTMLInputElement>('input[name="kind"]').forEach((r) => r.addEventListener("change", render));
window.addEventListener("keydown", (e) => {
  if (page.hidden) return;
  const viewing = currentViewing();
  if (viewing) {
    if (e.key === "Escape") view(null);
    else if (e.key === "ArrowLeft" && document.activeElement !== viewerVideo) step(-1);
    else if (e.key === "ArrowRight" && document.activeElement !== viewerVideo) step(1);
    else if (isPrimaryMod(e) && e.key.toLowerCase() === "c") void copy(viewing);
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
listen("history:changed", () => !page.hidden && void load());

/** The page was shown: fresh list (shots taken while Settings sat on another page). */
export function showGallery() {
  void load().catch((err) => say(String(err)));
}

/** The page was left: stop a playing video. */
export function hideGallery() {
  view(null);
}
