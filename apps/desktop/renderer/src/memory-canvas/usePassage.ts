import { useLayoutEffect, useRef, useState } from 'react';
import type { CanvasHandle } from './MemoryCanvas';
import { LIGHT_UP_MS, play, setOff, type Door, type Passage } from './passage';

/** The way into a project's memories and back, played between the two canvases. */
export function usePassage(lively: boolean) {
  const canvasRef = useRef<CanvasHandle>(null);
  const layerRef = useRef<HTMLDivElement>(null);
  const door = useRef<Door | undefined>(undefined);
  const [passage, setPassage] = useState<Passage>();
  useLayoutEffect(() => {
    const host = layerRef.current?.parentElement?.querySelector<HTMLElement>('.memory-canvas-host');
    if (!passage || !layerRef.current || !host) return;
    return play(passage, layerRef.current, host, () =>
      setPassage((now) => (now === passage ? undefined : now)),
    );
  }, [passage]);
  const go = (into: boolean) =>
    setPassage(lively ? setOff(canvasRef.current, door.current, into) : undefined);
  return {
    canvasRef,
    layerRef,
    /** When the memories of the canvas that is opening may light up. */
    enterAfter: passage?.into ? passage.started + LIGHT_UP_MS : undefined,
    /** Through a project's ball, before its canvas takes the place of the one in view. */
    enterBall: (key: string) => {
      door.current = canvasRef.current?.ball(key);
      go(true);
    },
    leaveBall: () => go(false),
  };
}
