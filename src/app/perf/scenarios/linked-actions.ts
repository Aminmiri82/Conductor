import {
  defineScenario,
  type ScenarioContext,
  type StepMetrics,
} from "../scenario.ts";

const roots = [
  "smallCheckout",
  "secondCheckout",
  "thirdCheckout",
  "activeCheckout",
] as const;
type Ctx = ScenarioContext<(typeof roots)[number] | "replacementCheckout">;

function bytes(value: unknown) {
  return new TextEncoder().encode(JSON.stringify(value)).length;
}

// Time the actual store's awaited IPC calls. Keep the system clipboard untouched.
async function action(ctx: Ctx, kind: "send" | "curl") {
  const { api } = ctx;
  const { refreshRepository, sendRequest, requestAsCurl, resolveRequest } = api;
  const metrics: StepMetrics = {};
  async function time<T>(name: string, work: () => Promise<T>) {
    const start = performance.now();
    const result = await work();
    metrics[name] = performance.now() - start;
    return result;
  }
  let curl = "";
  const previous = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: {
      writeText: async (value: string) => {
        curl = value;
      },
    },
  });
  try {
    api.refreshRepository = (...args) =>
      time("post-refresh", () => refreshRepository(...args));
    api.sendRequest = (...args) => time("send", () => sendRequest(...args));
    api.requestAsCurl = (...args) => time("curl", () => requestAsCurl(...args));
    api.resolveRequest = (...args) =>
      time("preview", () => resolveRequest(...args));
    const start = performance.now();
    if (kind === "send") await ctx.workspace().sendActiveRequest();
    else if (
      !(await ctx.workspace().copyActiveRequestAsCurl(true)) ||
      !curl.includes(
        ctx.fixture("activeCheckout").echoUrl + "/folders/0/items/value-0",
      )
    )
      throw new Error("Unresolved cURL");
    metrics.action = performance.now() - start;
    if (!(kind in metrics) || !("post-refresh" in metrics))
      throw new Error("Missing linked action");
    return metrics;
  } finally {
    Object.assign(api, {
      refreshRepository,
      sendRequest,
      requestAsCurl,
      resolveRequest,
    });
    if (previous) Object.defineProperty(navigator, "clipboard", previous);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
}

export default defineScenario({
  description:
    "Four linked checkouts with 300 requests each. Measures scoped reads, send, resolved cURL, override, save, rename and relink.",
  fixtures: [...roots, "replacementCheckout"],
  async prepare(ctx) {
    for (const root of roots) {
      if (
        !(await ctx
          .workspace()
          .openRepository(ctx.fixture(root).path, { kind: "open" }))
      )
        throw new Error("Checkout failed");
    }
    await ctx.workspace().refreshRepositories();
  },
  async run(ctx) {
    const { api, workspace } = ctx;
    const { collections, environments } = workspace();
    const env = (root: string) => {
      const collection = workspace().collections.find((c) =>
        c.repository?.root.endsWith("/" + root),
      );
      const environment = workspace().environments.find(
        (e) => e.collectionId === collection?.id && e.name === "env-0",
      );
      if (!environment || collection?.repository?.issue)
        throw new Error("Missing environment " + root);
      return environment;
    };
    const { collectionId, id: environmentId } = env("activeCheckout");
    const small = env("smallCheckout");
    if (
      collections.length !== 4 ||
      environments.length !== 12 ||
      workspace().activeCollectionId !== collectionId ||
      ctx.requestIds().length !== 300
    )
      throw new Error("Incomplete workspace");
    await ctx.step("unchanged", async () => {
      const start = performance.now();
      await workspace().refreshRepositories();
      return { action: performance.now() - start };
    });
    await ctx.step("open", async () => {
      await workspace().selectEnvironment(collectionId, environmentId);
      await workspace().selectRequest(ctx.requestId("Request 0.0"));
    });
    const scoped = async (owner: string, id: string) => {
      const start = performance.now();
      const rows = await api.requestVariables(owner, id, ["key0", "baseUrl"]);
      const ipc = performance.now() - start;
      if (rows.environment.length !== 2 || rows.collection.length !== 1)
        throw new Error("Incorrect scoped variables");
      return { ipc, "json-bytes": bytes(rows) };
    };
    await ctx.step("scoped-small", () => scoped(small.collectionId, small.id));
    await ctx.step("scoped-large", () => scoped(collectionId, environmentId));
    const target = { scope: "environment", environmentId } as const;
    await ctx.step("full-environment", async () => {
      const start = performance.now();
      const rows = await api.listVariables(target);
      const ipc = performance.now() - start;
      if (rows.length !== 501) throw new Error("Incomplete environment");
      return { ipc, "json-bytes": bytes(rows) };
    });
    // Separate command latency from paint and from the store's follow-up work.
    const preview = async (owner: string, id: string) => {
      const tree = await api.getCollectionTree(owner);
      const folder = tree.find((n) => n.name === "Folder 0");
      const node =
        folder?.kind === "folder" &&
        folder.children.find((n) => n.name === "Request 0.0");
      if (!node || node.kind !== "request")
        throw new Error("Missing preview request");
      const request = await api.getRequest(node.requestId);
      const start = performance.now();
      const resolved = await api.resolveRequest(request, id);
      if (resolved.unresolvedVariables.length)
        throw new Error("Incomplete preview");
      return { ipc: performance.now() - start };
    };
    await ctx.step("preview-small", () =>
      preview(small.collectionId, small.id),
    );
    await ctx.step("preview-large", () => preview(collectionId, environmentId));
    await ctx.step("send", () => action(ctx, "send"));
    await ctx.step("resolved-curl", () => action(ctx, "curl"));
    const override = async (owner: string, id: string) => {
      const start = performance.now();
      await api.applyVariableChanges([
        {
          target: { scope: "environment", environmentId: id },
          deletes: [],
          upserts: [
            { key: "key0", value: "private", enabled: true, sensitive: false },
          ],
        },
      ]);
      const written = performance.now();
      await ctx.refreshAfterAction(owner);
      const refresh = performance.now() - written;
      if (
        (await api.requestVariables(owner, id, ["key0"])).environment[0]
          ?.value !== "private"
      )
        throw new Error("Override not applied");
      return { write: written - start, refresh };
    };
    await ctx.step("override-small", () =>
      override(small.collectionId, small.id),
    );
    await ctx.step("override", () => override(collectionId, environmentId));
    await ctx.step("save", async () => {
      const start = performance.now();
      workspace().updateRequest({ name: "Saved" });
      await workspace().saveActiveRequest();
      ctx.requestId("Saved");
      return { action: performance.now() - start };
    });
    await ctx.step("rename", async () => {
      const start = performance.now();
      const folder = workspace().tree.find((n) => n.name === "Folder 0");
      if (!folder) throw new Error("Missing folder");
      await workspace().renameFolder(folder.id, "Renamed");
      if (!workspace().tree.some((n) => n.name === "Renamed"))
        throw new Error("Rename failed");
      return { action: performance.now() - start };
    });
    await ctx.step("relink", async () => {
      const start = performance.now();
      const id = env("secondCheckout").collectionId;
      await workspace().relinkRepository(
        id,
        ctx.fixture("replacementCheckout").path,
      );
      if (env("replacementCheckout").collectionId !== id)
        throw new Error("Relink failed");
      return { action: performance.now() - start };
    });
  },
});
