import { spawnSync } from "node:child_process";
import { describe, expect, it } from "vitest";
import { scripts } from "../package.json";

const guard = "scripts/cloudflare/require-ci.mjs";
const workflowRef = (name: string) => `owner/repo/.github/workflows/${name}@refs/heads/main`;

describe.each([
  ["deploy", "deploy-production.yml"],
  ["deploy:dev", "vpic-data.yml"],
] as const)("%s", (script, workflow) => {
  it("checks the workflow before building assets or invoking Wrangler", () => {
    expect(scripts[script].startsWith(`node ${guard} ${workflow} && `)).toBe(true);
  });

  // Run only the guard, never the deployment commands.
  function check(actions?: string, ref?: string) {
    return spawnSync(process.execPath, [guard, workflow], {
      env: { GITHUB_ACTIONS: actions, GITHUB_WORKFLOW_REF: ref },
      encoding: "utf8",
    });
  }

  it("rejects a local invocation and non-Actions CI", () => {
    for (const result of [check(), check("false", workflowRef(workflow))]) {
      expect(result.status).toBe(1);
      expect(result.stderr).toContain(workflow);
    }
  });

  it("rejects other workflows and branches", () => {
    expect(check("true", workflowRef("ci.yml")).status).toBe(1);
    expect(check("true", workflowRef(workflow).replace("/main", "/feature")).status).toBe(1);
  });

  it("accepts the matching workflow on main", () => {
    expect(check("true", workflowRef(workflow)).status).toBe(0);
  });
});
