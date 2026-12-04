import { useEffect } from 'react';
import type { ReactNode } from 'react';

/**
 * CSP-safe stand-in for `react-remove-scroll` (aliased in vite.config.ts; Radix dialogs, selects, menus and
 * popovers import it). The original injects a nonce-less <style> element at runtime, which the production
 * CSP (`style-src 'self'`, no 'unsafe-inline') blocks. This shim keeps the part that matters, locking page
 * scroll while a modal layer is open, by toggling `data-scroll-locked` on <body>; the rule lives in index.css.
 *
 * Differences from the original (accepted): no wheel/touch interception of scrollable elements outside the
 * layer (the app shell is `overflow: hidden`; Radix already disables pointer events outside modal layers) and
 * no scrollbar-gap compensation (the page body never shows a scrollbar). See docs/csp.md.
 */
let locks = 0;

export interface RemoveScrollProps {
  children?: ReactNode;
  enabled?: boolean;
  // Accepted for API compatibility with the original, ignored.
  as?: unknown;
  allowPinchZoom?: boolean;
  shards?: unknown;
  [key: string]: unknown;
}

export function RemoveScroll({ children, enabled = true }: RemoveScrollProps) {
  useEffect(() => {
    if (!enabled) return;
    locks += 1;
    document.body.setAttribute('data-scroll-locked', String(locks));
    return () => {
      locks = Math.max(0, locks - 1);
      if (locks === 0) document.body.removeAttribute('data-scroll-locked');
      else document.body.setAttribute('data-scroll-locked', String(locks));
    };
  }, [enabled]);
  return <>{children}</>;
}

export default RemoveScroll;
