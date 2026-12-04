export type OsKind = "windows" | "linux" | "macos";

type NavLike = { platform?: string; userAgent?: string };

/** Detect runtime OS, honouring `dev/tauri-mock.ts` platform overrides in browser mocks. */
export function detectOs(nav?: NavLike): OsKind {
  const mocked = (globalThis as { __SKYSHOT_PLATFORM__?: OsKind }).__SKYSHOT_PLATFORM__;
  if (mocked === "windows" || mocked === "linux" || mocked === "macos") return mocked;
  const n = nav ?? (typeof navigator !== "undefined" ? navigator : {});
  const plat = n.platform ?? "";
  const ua = n.userAgent ?? "";
  if (/^Mac/i.test(plat) || /Macintosh|Mac OS X/i.test(ua)) return "macos";
  if (/Linux/i.test(plat) || /Linux/i.test(ua)) return "linux";
  return "windows";
}

export const primaryModLabel = (os: OsKind = detectOs()): "Cmd" | "Ctrl" => (os === "macos" ? "Cmd" : "Ctrl");

export const superModLabel = (os: OsKind = detectOs()): "Cmd" | "Super" | "Win" =>
  os === "macos" ? "Cmd" : os === "linux" ? "Super" : "Win";

/** Match Cmd on macOS and Ctrl on Windows/Linux for standard app chords (Undo/Copy/Save/Find). */
export function isPrimaryMod(
  e: { ctrlKey: boolean; metaKey: boolean; altKey?: boolean },
  os: OsKind = detectOs(),
): boolean {
  if (e.altKey) return false;
  return os === "macos" ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
}

/** Human-friendly shortcut string: `"Super+KeyS"` -> `"Win + S"` / `"Super + S"` / `"Cmd + S"`. */
export function prettyAccel(accel: string, os: OsKind = detectOs()): string {
  const sup = superModLabel(os);
  return accel
    .split("+")
    .map((p) =>
      p === "PrintScreen" ? "PrtSc"
      : p === "Super" || p === "Meta" || p === "Cmd" || p === "Win" ? sup
      : /^Key[A-Z]$/.test(p) ? p.slice(3)
      : /^Digit\d$/.test(p) ? p.slice(5)
      : p.replace(/^Arrow/, ""),
    )
    .join(" + ");
}

/** Adapt tooltip `data-key` shortcuts (`"Ctrl+Z"` -> `"Cmd+Z"` on macOS). */
export function rewriteTooltipKey(keyAttr: string, os: OsKind = detectOs()): string {
  if (os !== "macos") return keyAttr;
  return keyAttr.replace(/\bCtrl\+/g, "Cmd+");
}
