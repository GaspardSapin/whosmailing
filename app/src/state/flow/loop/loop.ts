// The data loop (spec 02-ui section 8.3): turns view-state changes into level and detail queries, with
// latest-wins coalescing, the selection policy and the error behaviors of section 5.1.
import { toBackendError, type Backend } from "@/backend/backend";
import type { BackendError, LevelResult, NodeDetail, Query } from "@/backend/types";
import type { StoreApi } from "zustand/vanilla";
import type { BackendState } from "../../stores/backend";
import { isBootError } from "../../stores/backend";
import type { LevelState } from "../../stores/level";
import { buildQuery, limitFor } from "../query";
import { resolveSelection, sameSelection } from "../selection";
import { createLatestWins, SUPERSEDED } from "../scheduler";
import { toastStore } from "../../stores/toasts";
import type { ViewStore } from "../../stores/view";

export const DETAIL_DEBOUNCE_MS = 60;

export interface LoopDeps {
  backend: Backend;
  view: StoreApi<ViewStore>;
  level: StoreApi<LevelState>;
  backendState: StoreApi<BackendState>;
  now?: () => number;
  detailDebounceMs?: number;
  /** Where error toasts go (default: the application's toast store). */
  pushToast?: (error: BackendError) => void;
}

/** Starts the loop; returns the function that stops it. The first query fires once the backend is ready. */
export function startDataLoop(deps: LoopDeps): () => void {
  const { backend, view, level, backendState } = deps;
  const now = deps.now ?? (() => performance.now());
  const detailDebounce = deps.detailDebounceMs ?? DETAIL_DEBOUNCE_MS;
  const pushToast = deps.pushToast ?? ((e: BackendError) => toastStore.getState().push(e));

  const levelJobs = createLatestWins<LevelResult>();
  const detailJobs = createLatestWins<NodeDetail>();
  let stopped = false;
  let lastKey: string | null = null;
  let detailKey: string | null = null;
  let detailTimer: ReturnType<typeof setTimeout> | null = null;
  let revision = backendState.getState().revision;
  let detailRevision = backendState.getState().detailRevision;

  const clearDetailTimer = (): void => {
    if (detailTimer !== null) clearTimeout(detailTimer);
    detailTimer = null;
  };

  function onLevelError(e: unknown, query: Query, retried: boolean): void {
    const error = toBackendError(e);
    if (error.code === "staleGeneration" && !retried) {
      submitLevel(query, true); // silent: one automatic refetch with `generation: null`
      return;
    }
    lastKey = null; // let the next view change retry the same query
    level.setState({ levelStatus: "error", levelError: error });
    if (isBootError(error.code)) {
      backendState.getState().fail(error);
      return;
    }
    pushToast(error);
    if (error.code === "unknownKey") view.getState().goTo(0);
  }

  function submitLevel(query: Query, retried: boolean): void {
    const inputAt = now();
    level.setState({ levelStatus: "loading" });
    levelJobs
      .submit(() => backend.queryLevel(query))
      .then(
        (result) => {
          if (stopped || result === SUPERSEDED) return;
          const queryMs = now() - inputAt;
          level.setState({
            level: result,
            levelQuery: query,
            levelStatus: "ready",
            levelError: null,
          });
          level.getState().pushTiming({
            kind: "level",
            queryMs,
            layoutMs: 0,
            paintMs: 0,
            totalMs: queryMs,
            elapsedUs: result.elapsedUs,
          });
          const current = view.getState().selected;
          const next = resolveSelection(current, result);
          if (!sameSelection(current, next)) view.getState().select(next);
          syncDetail();
        },
        (e: unknown) => {
          if (!stopped) onLevelError(e, query, retried);
        },
      );
  }

  function evaluate(): void {
    if (stopped || backendState.getState().status !== "ready") return;
    const v = view.getState();
    const query = buildQuery(v, limitFor(v.view), null);
    const key = JSON.stringify(query);
    if (key === lastKey) return;
    lastKey = key;
    submitLevel(query, false);
  }

  function submitDetail(levelResult: LevelResult, levelQuery: Query, key: number): void {
    const inputAt = now();
    const query: Query = { ...levelQuery, generation: levelResult.generation };
    detailJobs
      .submit(() => backend.nodeDetail(query, { axis: levelResult.axis, key }))
      .then(
        (detail) => {
          if (stopped || detail === SUPERSEDED) return;
          const selected = view.getState().selected;
          const stale =
            level.getState().level !== levelResult ||
            selected?.kind !== "node" ||
            selected.key !== key;
          if (stale) return; // the level or the selection changed since: drop
          level.setState({ detail, detailStatus: "ready", detailError: null });
          const queryMs = now() - inputAt;
          level.getState().pushTiming({
            kind: "detail",
            queryMs,
            layoutMs: 0,
            paintMs: 0,
            totalMs: queryMs,
            elapsedUs: 0,
          });
        },
        (e: unknown) => {
          if (stopped) return;
          const error = toBackendError(e);
          detailKey = null;
          level.setState({ detailStatus: "error", detailError: error });
          if (error.code !== "staleGeneration") pushToast(error); // stale: the level refreshes on its own
        },
      );
  }

  function syncDetail(): void {
    if (stopped) return;
    const { level: current, levelQuery } = level.getState();
    if (current === null || levelQuery === null) return;
    const selected = view.getState().selected;
    if (selected?.kind !== "node") {
      clearDetailTimer();
      detailKey = null;
      const s = level.getState();
      if (s.detail !== null || s.detailStatus !== "idle") {
        level.setState({ detail: null, detailStatus: "idle", detailError: null });
      }
      return;
    }
    const key = JSON.stringify([levelQuery, current.generation, selected.key]);
    if (key === detailKey) return;
    detailKey = key;
    clearDetailTimer();
    level.setState({ detailStatus: "loading" }); // the panel keeps its previous content, dimmed
    detailTimer = setTimeout(() => {
      detailTimer = null;
      submitDetail(current, levelQuery, selected.key);
    }, detailDebounce);
  }

  /**
   * The detail of the selected node again, in place: no `loading` state (the panel does not dim) and no new level.
   * The same staleness check as any detail applies, so a node or a level that changed meanwhile drops the answer.
   */
  function refreshDetailInPlace(): void {
    if (stopped) return;
    const { level: current, levelQuery } = level.getState();
    const selected = view.getState().selected;
    if (current === null || levelQuery === null || selected?.kind !== "node") return;
    submitDetail(current, levelQuery, selected.key);
  }

  const onChange = (): void => {
    evaluate();
    syncDetail();
  };
  const unsubView = view.subscribe(onChange);
  const unsubBackend = backendState.subscribe(() => {
    const { status, revision: current, detailRevision: currentDetail } = backendState.getState();
    if (currentDetail !== detailRevision) {
      detailRevision = currentDetail;
      refreshDetailInPlace();
    }
    if (current !== revision) {
      // The data was reloaded in place (a scan appended rows): ask again even for an identical query.
      revision = current;
      lastKey = null;
      detailKey = null;
    }
    if (status !== "ready") {
      // The data is reloading (retry): the next level must be queried even with an identical query.
      lastKey = null;
      detailKey = null;
    }
    evaluate();
  });
  evaluate();

  return () => {
    stopped = true;
    clearDetailTimer();
    unsubView();
    unsubBackend();
  };
}
