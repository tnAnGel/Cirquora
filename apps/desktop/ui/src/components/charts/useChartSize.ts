import { useCallback, useLayoutEffect, useRef, useState } from 'react';

export interface ChartSize {
  width: number;
  height: number;
}

/**
 * Observes an element's content box with a ResizeObserver (one state write per frame at most).
 * `fallbackWidth` is used until the first measurement and in environments without layout (jsdom, SSR).
 */
export function useChartSize<T extends HTMLElement = HTMLDivElement>(fallbackWidth = 480): [(el: T | null) => void, ChartSize] {
  const [size, setSize] = useState<ChartSize>({ width: 0, height: 0 });
  const roRef = useRef<ResizeObserver | null>(null);
  const raf = useRef(0);
  const elRef = useRef<T | null>(null);

  const apply = useCallback((w: number, h: number) => {
    const rw = Math.round(w);
    const rh = Math.round(h);
    setSize((s) => (s.width === rw && s.height === rh ? s : { width: rw, height: rh }));
  }, []);

  const ref = useCallback(
    (el: T | null) => {
      roRef.current?.disconnect();
      roRef.current = null;
      elRef.current = el;
      if (!el) return;
      const r = el.getBoundingClientRect();
      apply(r.width, r.height);
      if (typeof ResizeObserver === 'undefined') return;
      const ro = new ResizeObserver((entries) => {
        const e = entries[entries.length - 1];
        if (!e) return;
        const { width, height } = e.contentRect;
        cancelAnimationFrame(raf.current);
        raf.current = requestAnimationFrame(() => apply(width, height));
      });
      ro.observe(el);
      roRef.current = ro;
    },
    [apply],
  );

  useLayoutEffect(
    () => () => {
      roRef.current?.disconnect();
      cancelAnimationFrame(raf.current);
    },
    [],
  );

  return [ref, { width: size.width > 0 ? size.width : fallbackWidth, height: size.height }];
}
