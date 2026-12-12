import type { Scenario } from "../runtime.ts";

const TEXT = '&sort=name&page=2&filter="active users"&q=x';
export default {
  description:
    "Types into the URL, a small body, and a 1 MB body, timing every keystroke until frame submission.",
  fixtures: ["typingBodies"],
  async run(ctx) {
    const { path, smallBody, largeBody } = ctx.fixture("typingBodies");
    await ctx.step("import", () => ctx.import(path));
    await ctx.step("open-request", () => ctx.open(smallBody));
    await ctx.step("type-url", () => ctx.type("url", TEXT));
    await ctx.step("open-body", () => ctx.command("focus_body"));
    await ctx.step("type-body", () => ctx.type("body", TEXT));
    await ctx.step("open-large-body", async () => {
      await ctx.open(largeBody);
      await ctx.command("focus_body");
    });
    await ctx.step("type-large-body", () => ctx.type("body", TEXT));
  },
} satisfies Scenario;
