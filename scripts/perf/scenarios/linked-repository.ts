import type { Scenario } from "../runtime.ts";

export default {
  description:
    "Starts with a linked repository of 15 folders, 300 requests and 3 environments, rescans unchanged files and saves one request.",
  fixtures: ["linkedRepository"],
  async prepare(ctx) {
    await ctx.command("perf_link", ctx.fixture("linkedRepository").path);
    await ctx.until((s) => s.collection === "Perf repository");
    await ctx.job("perf_refresh");
  },
  async run(ctx) {
    const data = await ctx.command<{ requests: number; environments: number }>("perf_repository");
    if (data.requests !== 300 || data.environments !== 3)
      throw Error("Incomplete linked repository");
    await ctx.idle("after-startup");
    await ctx.step("focus-rescan", () => ctx.job("perf_refresh"));
    await ctx.step("open-request", () => ctx.open("Request 0.0"));
    await ctx.step("save-request", () => ctx.job("perf_rename", "Updated request"));
  },
} satisfies Scenario;
