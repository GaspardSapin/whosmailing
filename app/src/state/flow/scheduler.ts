// Latest wins, one in flight, one pending (spec 02-ui section 8.3). No cancellation inside the backend:
// the backlog is bounded to two jobs whatever the click rate.

/** What a superseded or stale job resolves to; the caller drops it. */
export const SUPERSEDED: unique symbol = Symbol("superseded");
export type Superseded = typeof SUPERSEDED;

export interface LatestWins<T> {
  /**
   * Runs `job` at once when idle; otherwise it replaces any pending job (the replaced job's promise resolves
   * {@link SUPERSEDED}). A job that finishes after a newer one was submitted also resolves {@link SUPERSEDED}
   * (result and error dropped). The newest job's result or error is delivered as is.
   */
  submit(job: () => Promise<T>): Promise<T | Superseded>;
  /** `true` while a job is running or pending. */
  busy(): boolean;
}

interface Pending<T> {
  seq: number;
  job: () => Promise<T>;
  resolve(v: T | Superseded): void;
  reject(e: unknown): void;
}

export function createLatestWins<T>(): LatestWins<T> {
  let seq = 0;
  let running = false;
  let pending: Pending<T> | null = null;

  const run = (item: Pending<T>): void => {
    running = true;
    const settle = (deliver: () => void): void => {
      running = false;
      if (item.seq === seq) deliver();
      else item.resolve(SUPERSEDED);
      const next = pending;
      pending = null;
      if (next) run(next);
    };
    let promise: Promise<T>;
    try {
      promise = item.job();
    } catch (e) {
      promise = Promise.reject(e instanceof Error ? e : new Error(String(e)));
    }
    promise.then(
      (value) => settle(() => item.resolve(value)),
      (error: unknown) => settle(() => item.reject(error)),
    );
  };

  return {
    submit(job) {
      seq += 1;
      return new Promise<T | Superseded>((resolve, reject) => {
        const item: Pending<T> = { seq, job, resolve, reject };
        if (!running) {
          run(item);
          return;
        }
        pending?.resolve(SUPERSEDED);
        pending = item;
      });
    },
    busy: () => running || pending !== null,
  };
}
