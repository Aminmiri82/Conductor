/**
 * When editor changes reach the database. Typing waits for a short pause
 * (`delayMs`) so a burst of keystrokes is one save, but never longer than
 * `maxWaitMs`, so steady typing still lands. `flush` saves now (a toggle, a
 * delete, leaving the editor). Saves never overlap: a change made while one
 * runs is picked up by one more run right after it.
 *
 * `run` reads the latest state itself and saves whatever differs, so a
 * skipped or merged run loses nothing.
 */
export function createAutosaver(
  run: () => Promise<boolean | void>,
  { delayMs, maxWaitMs }: { delayMs: number; maxWaitMs: number },
) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let pendingSince: number | undefined;
  let running: Promise<boolean> | undefined;
  let runAgain = false;

  function cancel() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    pendingSince = undefined;
  }

  function flush(): Promise<boolean> {
    cancel();
    if (running) {
      runAgain = true;
      return running;
    }
    running = (async () => {
      try {
        let result;
        do {
          runAgain = false;
          result = await run();
        } while (runAgain);
        return result !== false;
      } finally {
        running = undefined;
      }
    })();
    return running;
  }

  function schedule() {
    const now = Date.now();
    pendingSince ??= now;
    const wait = Math.min(delayMs, pendingSince + maxWaitMs - now);
    if (timer !== undefined) clearTimeout(timer);
    timer = setTimeout(() => void flush(), Math.max(0, wait));
  }

  return { schedule, flush, cancel };
}

/** Typing saves after this pause, and at least this often. */
export const VARIABLE_AUTOSAVE = { delayMs: 400, maxWaitMs: 2000 };

// Sending, saving and copying a request read variables from the database.
// The variable editors register their `flush` here so those can first wait
// for an edit that is still inside its typing pause.
const flushers = new Set<() => Promise<boolean>>();

/** Returns the function that takes `flush` out again. */
export function registerVariableAutosave(flush: () => Promise<boolean>) {
  flushers.add(flush);
  return () => {
    flushers.delete(flush);
  };
}

/** Saves variable edits that are still waiting. Never rejects. */
export async function flushVariableEdits() {
  const results = await Promise.all([...flushers].map((flush) => flush()));
  return results.every(Boolean);
}

// Keep a closing editor registered until its last write finishes. A Send
// immediately after switching tabs must still wait for it.
export function trackVariableAutosave(
  editor: ReturnType<typeof createAutosaver>,
) {
  const unregister = registerVariableAutosave(() => editor.flush());
  return () => {
    void editor.flush().finally(unregister);
  };
}

export async function requireVariableSave(flush: () => Promise<boolean>) {
  if (!(await flush()))
    throw new Error("Save or correct the pending variable edits first.");
}
