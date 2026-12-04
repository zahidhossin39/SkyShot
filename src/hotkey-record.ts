// Settings' hotkey recorder, as pure functions so it is unit-tested (hotkey-record.test.ts).
// Accelerators use KeyboardEvent.code names ("Super+Shift+Digit2"), which Rust parses.

type Keys = Pick<KeyboardEvent, "code" | "key" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;

export type Step =
  | { kind: "cancel" }
  | { kind: "wait"; text: string } // keep recording, show this on the button
  | { kind: "commit"; accel: string };

const MODIFIER = /^(Control|Shift|Alt|Meta|OS|Super)(Left|Right)?$/;
// Keys that can't be a hotkey. A Mac's fn/globe key arrives as its own key ("Fn"), so it
// used to be saved straight away, without modifiers, and refused.
const UNUSABLE = /^(Fn|FnLock|CapsLock|NumLock|ScrollLock|Unidentified)?$/;
// Fine on their own (matches hotkeys::validate in Rust).
const SOLO_OK = /^(PrintScreen|F([1-9]|1[0-2]))$/;

export function mods(e: Keys) {
  const m: string[] = [];
  if (e.ctrlKey) m.push("Ctrl");
  if (e.altKey) m.push("Alt");
  if (e.shiftKey) m.push("Shift");
  if (e.metaKey) m.push("Super");
  return m;
}

/** What one keydown means while recording. */
export function step(e: Keys, mac: boolean): Step {
  const m = mods(e);
  if (e.key === "Escape" && !m.length) return { kind: "cancel" };
  if (MODIFIER.test(e.code) || UNUSABLE.test(e.code)) {
    return { kind: "wait", text: m.length ? `${m.map((k) => pretty(k, mac)).join(" + ")} + …` : "Press keys…" };
  }
  if (!m.length && !SOLO_OK.test(e.code)) {
    return { kind: "wait", text: mac ? "Hold Cmd, Control or Option too" : "Hold Ctrl, Alt or Win too" };
  }
  return { kind: "commit", accel: [...m, e.code].join("+") };
}

/** "Ctrl+PrintScreen" -> "Ctrl + PrtSc"; on a Mac "Super+Shift+Digit2" -> "Cmd + Shift + 2". */
export function pretty(accel: string, mac: boolean): string {
  return accel
    .split("+")
    .map((p) =>
      p === "PrintScreen" ? "PrtSc"
      : p === "Super" ? (mac ? "Cmd" : "Win")
      : p === "Alt" && mac ? "Option"
      : p === "Ctrl" && mac ? "Control"
      : /^Key[A-Z]$/.test(p) ? p.slice(3)
      : /^Digit\d$/.test(p) ? p.slice(5)
      : p.replace(/^Arrow/, ""),
    )
    .join(" + ");
}
