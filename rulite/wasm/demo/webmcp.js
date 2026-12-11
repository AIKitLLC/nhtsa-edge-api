// webmcp.js — WebMCP surface for the rulite × NHTSA VIN decoder demo.
//
// WebMCP lets a web page register tools that an AI agent browsing in
// the same browser can discover and call directly — the page becomes
// an MCP-style tool surface without any server. The spec is still
// moving: the current surface is `document.modelContext`, while
// earlier Chrome builds exposed `navigator.modelContext`. This module
// feature-detects BOTH and registers on every surface that exists.
//
// Design rules (same as prompt-ai.js):
//  1. Progressive enhancement only. No modelContext → nothing is
//     registered, nothing changes, the decoder works exactly as
//     before. A surface that throws on one tool never blocks the
//     others or the page.
//  2. No forked logic: the registered tools come from the same
//     createTools() in prompt-ai.js that builds the Chrome Prompt
//     API tools — and the page passes the Prompt API's own tool
//     array in (createPromptAI(engine).tools), so the registered
//     definitions carry the exact same execute() handler references
//     calling the same WASM engine. The only addition at this layer
//     is MCP annotation hints (BP-7): every tool here is read-only;
//     compare_with_live is the one open-world tool (it fetches live
//     data when called).
//
// The pure parts (detectWebMCP, registerWebMCPTools against an
// injected host object) are unit-tested in Node with mock
// modelContext surfaces that record registrations.

"use strict";

import { createTools } from "./prompt-ai.js";

// Which modelContext surfaces does this host expose? `host` is
// injectable for tests; in the browser it is globalThis.
export function detectWebMCP(host = globalThis) {
  const doc = typeof host?.document?.modelContext?.registerTool === "function";
  const nav = typeof host?.navigator?.modelContext?.registerTool === "function";
  return { document: doc, navigator: nav, available: doc || nav };
}

function annotationsFor(tool) {
  return {
    readOnlyHint: true,
    // compare_with_live is the only tool that leaves the page: it
    // fetches the live NHTSA source to diff against the snapshot.
    openWorldHint: tool.name === "compare_with_live",
  };
}

// Register the demo's tools on every WebMCP surface the host
// provides. `tools` may carry a pre-built tool array (the page
// passes the Prompt API's own, so both agent surfaces share the
// identical handler objects); without it, the tools are built from
// `engine` via the same createTools() factory. Returns a status
// report the page renders next to the Prompt API card:
//   { available, toolNames,
//     surfaces: [{ surface, registered: [names], failed: [{name, error}] }] }
// Never throws: a broken surface is reported, not fatal.
export async function registerWebMCPTools(engine, { host = globalThis, tools = null } = {}) {
  const toolList = tools ?? createTools(engine);
  const candidates = [
    ["document", host?.document?.modelContext],
    ["navigator", host?.navigator?.modelContext],
  ];
  const surfaces = [];
  for (const [label, ctx] of candidates) {
    if (typeof ctx?.registerTool !== "function") continue;
    const registered = [];
    const failed = [];
    for (const tool of toolList) {
      try {
        // Spread keeps the SAME execute() handler reference — the
        // WebMCP registration adds annotations, never new logic.
        await ctx.registerTool({ ...tool, annotations: annotationsFor(tool) });
        registered.push(tool.name);
      } catch (e) {
        failed.push({ name: tool.name, error: String(e && e.message ? e.message : e) });
      }
    }
    surfaces.push({ surface: label, registered, failed });
  }
  return {
    available: surfaces.length > 0,
    toolNames: toolList.map((t) => t.name),
    surfaces,
  };
}
