import type { Scenario } from "../runtime.ts";

const EDIT = ',"note":"edited"';

export default {
  description:
    "10 tabs with responses up to 5 MB, edits to 150 KB bodies, sends and two long background idles.",
  fixtures: ["workingSession"],
  async run(ctx) {
    const { path, responses, bodies, small } = ctx.fixture("workingSession");
    async function sendEach(names: string[]) {
      for (const name of names) {
        await ctx.open(name);
        await ctx.send();
      }
    }
    const edit = async (name: string) => {
      await ctx.open(name);
      return ctx.type("body", EDIT);
    };
    await ctx.step("import", () => ctx.import(path));
    await ctx.step("open-tabs", async () => {
      for (const name of [...responses, ...bodies, ...small]) await ctx.open(name);
    });
    await ctx.step("send-responses", () => sendEach(responses));
    await ctx.step("send-bodies", () => sendEach(bodies));
    await ctx.step("edit-body", () => edit(bodies[0]));
    await ctx.step("send-edited", ctx.send);
    await ctx.idle("idle-open");
    await ctx.step("view-largest-response", async () => {
      await ctx.open(responses[0]);
      await ctx.until((s) => s.ready);
    });
    await ctx.background();
    await ctx.idle("idle-background", true);
    await ctx.step("return", ctx.foreground);
    await ctx.step("edit-body-again", () => edit(bodies[1]));
    await ctx.step("send-again", ctx.send);
    await ctx.background();
    await ctx.idle("idle-background-2", true);
    await ctx.step("return-2", ctx.foreground);
  },
} satisfies Scenario;
