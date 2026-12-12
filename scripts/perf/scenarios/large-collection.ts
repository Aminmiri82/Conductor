import type { Scenario } from "../runtime.ts";

export default {
  description:
    "Imports 2,000 requests, opens 20 tabs, receives a 10 MB JSON response and closes every tab.",
  fixtures: ["largeCollection"],
  async run(ctx) {
    const { path, largeResponseName } = ctx.fixture("largeCollection");
    await ctx.idle("idle");
    await ctx.step("import", () => ctx.import(path));
    await ctx.step("open-20-tabs", async () => {
      for (let i = 0; i < 20; i++) await ctx.open(`Request 0.${i}`);
    });
    await ctx.open(largeResponseName);
    await ctx.step("large-response", ctx.send);
    await ctx.step("close-tabs", async () => {
      for (let i = 0; i < 21; i++) await ctx.command("close");
      await ctx.until((s) => s.tabs === 0);
    });
    await ctx.idle("idle-after");
  },
} satisfies Scenario;
