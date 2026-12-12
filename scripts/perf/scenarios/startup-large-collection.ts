import type { Scenario } from "../runtime.ts";

export default {
  description: "Starts with 2,000 requests already imported, then stays idle.",
  fixtures: ["largeCollection"],
  async prepare(ctx) {
    await ctx.import(ctx.fixture("largeCollection").path);
  },
  async run(ctx) {
    const data = await ctx.command<{ requests: number }>("perf_repository");
    if (data.requests !== 2001) throw Error("Incomplete collection at startup");
    await ctx.idle("idle");
  },
} satisfies Scenario;
