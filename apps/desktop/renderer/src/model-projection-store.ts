import type { ModelProjectionChange, ModelProjectionRouteRequest } from '../../shared/aura-api';
import { modelProjectionRouteKey } from '../../shared/projection-validation';
import { useCallback, useSyncExternalStore } from 'react';
import { ownProjectionCompatibilityRoute } from './projection-compatibility-store';
import { SubscriptionRetries } from './projection-retries';

type ProjectionListener = () => void;

interface ProjectionRouteEntry {
  listeners: Set<ProjectionListener>;
  route: ModelProjectionRouteRequest;
  stopCompatibility: () => void;
}

const MAX_IN_FLIGHT_SUBSCRIPTION_OPS = 4;
const UNSUBSCRIBE_OVERLOAD_RETRY_MS = 120;

type QueuedSubscriptionOp =
  | { op: 'subscribe'; route: ModelProjectionRouteRequest; entry: ProjectionRouteEntry }
  | { op: 'unsubscribe'; route: ModelProjectionRouteRequest };

const routes = new Map<string, ProjectionRouteEntry>();
const cachedChanges = new Map<string, ModelProjectionChange>();
const cachedErrors = new Map<string, string>();
const retries = new SubscriptionRetries();
const queuedOps = new Map<string, QueuedSubscriptionOp>();
let inFlightCount = 0;
let storeEpoch = 0;
let stopListening: (() => void) | undefined;

const drainSubscriptionQueue = (): void => {
  while (inFlightCount < MAX_IN_FLIGHT_SUBSCRIPTION_OPS && queuedOps.size > 0) {
    const next = queuedOps.entries().next().value;
    if (next === undefined) break;
    const [key, item] = next;
    queuedOps.delete(key);
    if (item.op === 'subscribe') {
      if (routes.get(key) !== item.entry) continue;
      dispatchSubscribe(key, item.entry);
    } else {
      if (routes.has(key)) continue;
      dispatchUnsubscribe(key, item.route, false);
    }
  }
};

const settleOp = (epoch: number): void => {
  if (epoch !== storeEpoch) return;
  inFlightCount = Math.max(0, inFlightCount - 1);
};

const dispatchSubscribe = (key: string, entry: ProjectionRouteEntry): void => {
  const epoch = storeEpoch;
  inFlightCount += 1;
  const notify = () => {
    for (const listener of entry.listeners) listener();
  };
  const fail = (message: string) => {
    if (routes.get(key) !== entry) return;
    cachedErrors.set(key, message);
    notify();
    retries.failed(key, () => ask(key, entry));
  };
  void window.aura.v1
    .subscribeModelProjection(entry.route)
    .then((result) => {
      settleOp(epoch);
      if (epoch !== storeEpoch) return;
      if (!result.ok) {
        fail(result.error.message);
        drainSubscriptionQueue();
        return;
      }
      if (routes.get(key) !== entry) {
        drainSubscriptionQueue();
        return;
      }
      retries.settled(key);
      if (cachedErrors.delete(key)) notify();
      drainSubscriptionQueue();
    })
    .catch(() => {
      settleOp(epoch);
      if (epoch !== storeEpoch) return;
      fail('模型配置读取失败，请检查连接后重新打开会话。');
      drainSubscriptionQueue();
    });
};

const dispatchUnsubscribe = (
  key: string,
  route: ModelProjectionRouteRequest,
  retried: boolean,
): void => {
  const epoch = storeEpoch;
  inFlightCount += 1;
  void window.aura.v1
    .unsubscribeModelProjection(route)
    .then((result) => {
      settleOp(epoch);
      if (epoch !== storeEpoch) return;
      if (!result.ok) {
        if (!retried && result.error.code === 'ipc.handler_overloaded' && !routes.has(key)) {
          window.setTimeout(() => {
            if (epoch !== storeEpoch || routes.has(key)) return;
            if (inFlightCount < MAX_IN_FLIGHT_SUBSCRIPTION_OPS) {
              dispatchUnsubscribe(key, route, true);
            } else {
              queuedOps.set(key, { op: 'unsubscribe', route });
            }
          }, UNSUBSCRIBE_OVERLOAD_RETRY_MS);
        } else {
          console.error('Scoped model projection unsubscription failed', result.error.code);
        }
      }
      drainSubscriptionQueue();
    })
    .catch(() => {
      settleOp(epoch);
      if (epoch !== storeEpoch) return;
      drainSubscriptionQueue();
    });
};

/** Asks Main for an entry's route, bounding simultaneous subscribe/unsubscribe RPCs. */
const ask = (key: string, entry: ProjectionRouteEntry): void => {
  if (inFlightCount < MAX_IN_FLIGHT_SUBSCRIPTION_OPS) {
    queuedOps.delete(key);
    dispatchSubscribe(key, entry);
    return;
  }
  queuedOps.set(key, { op: 'subscribe', route: entry.route, entry });
};

const isNewerProjection = (
  current: ModelProjectionChange | undefined,
  next: ModelProjectionChange,
): boolean => {
  if (current === undefined || current.runtime_instance_id !== next.runtime_instance_id)
    return true;
  return BigInt(next.revision) > BigInt(current.revision);
};

const ensureProjectionListener = () => {
  if (stopListening !== undefined) return;
  stopListening = window.aura.v1.onModelProjection((change) => {
    const route = {
      projection_kind: change.projection_kind,
      projection_scope: change.projection_scope,
    } as ModelProjectionRouteRequest;
    const key = modelProjectionRouteKey(route);
    if (!isNewerProjection(cachedChanges.get(key), change)) return;
    cachedChanges.set(key, change);
    cachedErrors.delete(key);
    const entry = routes.get(key);
    if (entry === undefined) return;
    for (const listener of entry.listeners) listener();
  });
};

const stopProjectionListenerWhenIdle = () => {
  if (routes.size !== 0 || stopListening === undefined) return;
  stopListening();
  stopListening = undefined;
};

/**
 * Shares one Core route among all Renderer consumers of the same Kind + Scope.
 * Cached projections deliberately survive the final unsubscribe, allowing a
 * returning page to render its last coherent revision while Core resubscribes.
 */
export const subscribeScopedModelProjection = (
  route: ModelProjectionRouteRequest,
  listener: ProjectionListener,
): (() => void) => {
  const key = modelProjectionRouteKey(route);
  let entry = routes.get(key);
  if (entry === undefined) {
    entry = {
      listeners: new Set(),
      route,
      stopCompatibility: ownProjectionCompatibilityRoute(route),
    };
    routes.set(key, entry);
    cachedErrors.delete(key);
    entry.listeners.add(listener);
    ensureProjectionListener();
    ask(key, entry);
  }
  entry.listeners.add(listener);

  let active = true;
  return () => {
    if (!active) return;
    active = false;
    const current = routes.get(key);
    if (current === undefined) return;
    current.listeners.delete(listener);
    if (current.listeners.size !== 0) return;
    routes.delete(key);
    retries.settled(key);
    current.stopCompatibility();
    const pending = queuedOps.get(key);
    if (pending?.op === 'subscribe') {
      queuedOps.delete(key);
    } else if (inFlightCount < MAX_IN_FLIGHT_SUBSCRIPTION_OPS) {
      queuedOps.delete(key);
      dispatchUnsubscribe(key, current.route, false);
    } else {
      queuedOps.set(key, { op: 'unsubscribe', route: current.route });
    }
    stopProjectionListenerWhenIdle();
  };
};

type ModelProjectionKind = ModelProjectionChange['projection_kind'];
type ModelProjectionChangeFor<Kind extends ModelProjectionKind> = Extract<
  ModelProjectionChange,
  { projection_kind: Kind }
>;

export const useScopedModelProjection = <Kind extends ModelProjectionKind>(
  route: Extract<ModelProjectionRouteRequest, { projection_kind: Kind }>,
  disabled = false,
): ModelProjectionChangeFor<Kind> | undefined => {
  const routeKey = modelProjectionRouteKey(route);
  const subscribe = useCallback(
    (listener: ProjectionListener) =>
      disabled ? () => undefined : subscribeScopedModelProjection(route, listener),
    [disabled, route],
  );
  const getSnapshot = useCallback(
    () =>
      disabled
        ? undefined
        : (cachedChanges.get(routeKey) as ModelProjectionChangeFor<Kind> | undefined),
    [disabled, routeKey],
  );
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
};

export const resetScopedModelProjectionStoreForTests = () => {
  storeEpoch += 1;
  inFlightCount = 0;
  queuedOps.clear();
  for (const entry of routes.values()) entry.stopCompatibility();
  routes.clear();
  retries.reset();
  cachedChanges.clear();
  cachedErrors.clear();
  stopListening?.();
  stopListening = undefined;
};

export function useModelProjectionError(
  route: ModelProjectionRouteRequest,
  disabled = false,
): string | undefined {
  const key = modelProjectionRouteKey(route);
  const subscribe = useCallback(
    (listener: ProjectionListener) =>
      disabled ? () => undefined : subscribeScopedModelProjection(route, listener),
    [route, disabled],
  );
  const snapshot = useCallback(
    () => (disabled ? undefined : cachedErrors.get(key)),
    [key, disabled],
  );
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}

/** A newly materialized conversation must read the authoritative binding CAS. */
export function readSessionModelSelector(
  sessionId: string,
): Promise<ModelProjectionChangeFor<'session_model_selector'>> {
  const route = {
    projection_kind: 'session_model_selector',
    projection_scope: { type: 'session', session_id: sessionId },
  } as const;
  const key = modelProjectionRouteKey(route);
  return new Promise((resolve, reject) => {
    let stop = () => undefined as void;
    const timer = window.setTimeout(() => {
      stop();
      reject(new Error('模型配置读取超时，请检查连接后重试。'));
    }, 15_000);
    const receive = () => {
      const error = cachedErrors.get(key);
      if (error) {
        window.clearTimeout(timer);
        stop();
        reject(new Error(error));
        return;
      }
      const value = cachedChanges.get(key);
      if (value?.projection_kind !== 'session_model_selector') return;
      window.clearTimeout(timer);
      stop();
      resolve(value);
    };
    stop = subscribeScopedModelProjection(route, receive);
    receive();
  });
}
