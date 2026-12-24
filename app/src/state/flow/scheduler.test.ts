import { describe, expect, it } from "vitest";
import { createLatestWins, SUPERSEDED } from "./scheduler";

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("createLatestWins", () => {
  it("runs the first job at once", async () => {
    const s = createLatestWins<number>();
    let started = 0;
    const p = s.submit(() => {
      started += 1;
      return Promise.resolve(1);
    });
    expect(started).toBe(1);
    await expect(p).resolves.toBe(1);
  });

  it("keeps one in flight and one pending: the replaced job resolves SUPERSEDED", async () => {
    const s = createLatestWins<string>();
    const a = deferred<string>();
    const started: string[] = [];
    const pa = s.submit(() => (started.push("a"), a.promise));
    const pb = s.submit(() => (started.push("b"), Promise.resolve("b")));
    const pc = s.submit(() => (started.push("c"), Promise.resolve("c")));
    expect(started).toEqual(["a"]);
    await expect(pb).resolves.toBe(SUPERSEDED);
    a.resolve("a");
    // `a` is no longer the newest submission: its result is dropped too.
    await expect(pa).resolves.toBe(SUPERSEDED);
    await expect(pc).resolves.toBe("c");
    expect(started).toEqual(["a", "c"]);
    expect(s.busy()).toBe(false);
  });

  it("delivers the result of a job that is still the newest", async () => {
    const s = createLatestWins<string>();
    const a = deferred<string>();
    const pa = s.submit(() => a.promise);
    a.resolve("a");
    await expect(pa).resolves.toBe("a");
  });

  it("propagates the error of the newest job", async () => {
    const s = createLatestWins<string>();
    const p = s.submit(() => Promise.reject(new Error("boom")));
    await expect(p).rejects.toThrow("boom");
    // and the scheduler keeps working afterwards
    await expect(s.submit(() => Promise.resolve("ok"))).resolves.toBe("ok");
  });

  it("drops the error of a stale job", async () => {
    const s = createLatestWins<string>();
    const a = deferred<string>();
    const pa = s.submit(() => a.promise);
    const pb = s.submit(() => Promise.resolve("b"));
    a.reject(new Error("late"));
    await expect(pa).resolves.toBe(SUPERSEDED);
    await expect(pb).resolves.toBe("b");
  });

  it("bounds the backlog to two jobs whatever the submission rate", async () => {
    const s = createLatestWins<number>();
    const first = deferred<number>();
    let runs = 0;
    const all: Promise<unknown>[] = [s.submit(() => (runs++, first.promise))];
    for (let i = 0; i < 50; i += 1) all.push(s.submit(() => (runs++, Promise.resolve(i))));
    first.resolve(-1);
    await Promise.all(all);
    expect(runs).toBe(2);
  });

  it("turns a synchronous throw into a rejection", async () => {
    const s = createLatestWins<number>();
    await expect(
      s.submit(() => {
        throw new Error("sync");
      }),
    ).rejects.toThrow("sync");
  });
});
