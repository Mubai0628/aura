import { useCallback, useSyncExternalStore } from 'react';
import type { AgentTurnView } from '@aura/contracts/generated';

type Phase = 'idle' | 'pending' | 'accepted';

interface Flight {
  phase: Phase;
  listeners: Set<() => void>;
}

// An inline action and the empty composer can target the same revision in one window.
// Cross-window arbitration and the successor's identity belong to Core.
const flights = new Map<string, Flight>();

function release(key: string, flight: Flight) {
  if (!flight.listeners.size && flight.phase !== 'pending') flights.delete(key);
}

export function useContinuationFlight({ turn }: AgentTurnView) {
  const key = [turn.session_id, turn.turn_task_id, turn.revision].join('/');
  const subscribe = useCallback(
    (listener: () => void) => {
      let flight = flights.get(key);
      if (!flight) {
        flight = { phase: 'idle', listeners: new Set() };
        flights.set(key, flight);
      }
      const subscribed = flight;
      subscribed.listeners.add(listener);
      return () => {
        subscribed.listeners.delete(listener);
        release(key, subscribed);
      };
    },
    [key],
  );
  const phase = useSyncExternalStore(subscribe, () => flights.get(key)?.phase ?? 'idle');

  async function run(work: () => Promise<boolean>) {
    const flight = flights.get(key);
    if (!flight || flight.phase !== 'idle') return false;
    flight.phase = 'pending';
    flight.listeners.forEach((notify) => notify());
    let accepted = false;
    try {
      accepted = await work();
      return accepted;
    } finally {
      flight.phase = accepted ? 'accepted' : 'idle';
      flight.listeners.forEach((notify) => notify());
      release(key, flight);
    }
  }
  return { key, phase, run };
}
