import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { detectOs, isPrimaryMod, prettyAccel, primaryModLabel, rewriteTooltipKey, superModLabel } from "./platform.ts";

describe("platform helpers", () => {
  it("detects macOS, Linux, and Windows from navigator strings", () => {
    assert.equal(detectOs({ platform: "MacIntel", userAgent: "Mozilla/5.0 (Macintosh)" }), "macos");
    assert.equal(detectOs({ platform: "Linux x86_64", userAgent: "Mozilla/5.0 (X11; Linux x86_64)" }), "linux");
    assert.equal(detectOs({ platform: "Win32", userAgent: "Mozilla/5.0 (Windows NT 10.0)" }), "windows");
  });

  it("matches Cmd on macOS and Ctrl elsewhere", () => {
    assert.equal(isPrimaryMod({ ctrlKey: false, metaKey: true }, "macos"), true);
    assert.equal(isPrimaryMod({ ctrlKey: true, metaKey: false }, "macos"), false);
    assert.equal(isPrimaryMod({ ctrlKey: true, metaKey: false }, "windows"), true);
    assert.equal(isPrimaryMod({ ctrlKey: false, metaKey: true }, "linux"), false);
    assert.equal(isPrimaryMod({ ctrlKey: false, metaKey: true, altKey: true }, "macos"), false);
  });

  it("formats Super/Meta/Win/Cmd and PrtSc per OS", () => {
    assert.equal(primaryModLabel("macos"), "Cmd");
    assert.equal(primaryModLabel("windows"), "Ctrl");
    assert.equal(superModLabel("macos"), "Cmd");
    assert.equal(superModLabel("linux"), "Super");
    assert.equal(superModLabel("windows"), "Win");

    assert.equal(prettyAccel("Super+Shift+KeyS", "macos"), "Cmd + Shift + S");
    assert.equal(prettyAccel("Super+Shift+KeyS", "linux"), "Super + Shift + S");
    assert.equal(prettyAccel("Super+Shift+KeyS", "windows"), "Win + Shift + S");
    assert.equal(prettyAccel("Ctrl+PrintScreen", "windows"), "Ctrl + PrtSc");
    assert.equal(prettyAccel("Alt+KeyS", "macos"), "Alt + S");
  });

  it("rewrites Ctrl tooltips to Cmd on macOS only", () => {
    assert.equal(rewriteTooltipKey("Ctrl+Z", "macos"), "Cmd+Z");
    assert.equal(rewriteTooltipKey("Ctrl+C", "macos"), "Cmd+C");
    assert.equal(rewriteTooltipKey("Ctrl+Z", "linux"), "Ctrl+Z");
    assert.equal(rewriteTooltipKey("Enter", "macos"), "Enter");
  });
});
