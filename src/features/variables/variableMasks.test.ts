import { expect, it, vi } from "vite-plus/test";
import { isMasked, setMasked } from "./variableMasks";

it("keeps masking on this device separate for a global and same-named environment values", () => {
  const preferences = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => preferences.get(key) ?? null,
    setItem: (key: string, value: string) => preferences.set(key, value),
  });
  try {
    const global = { scope: "global" } as const;
    const privateEnvironment = {
      scope: "environment",
      environmentId: "personal",
    } as const;
    const otherEnvironment = {
      scope: "environment",
      environmentId: "example",
    } as const;
    expect(isMasked(global, "token", true)).toBe(true);
    setMasked(global, "token", false);
    setMasked(privateEnvironment, "token", true);
    expect(isMasked(global, "token", true)).toBe(false);
    expect(isMasked(privateEnvironment, "token", false)).toBe(true);
    expect(isMasked(otherEnvironment, "token", false)).toBe(false);
    expect(isMasked(global, "host", false)).toBe(false);
    expect([...preferences.values()].sort()).toEqual(["false", "true"]);
  } finally {
    vi.unstubAllGlobals();
  }
});
