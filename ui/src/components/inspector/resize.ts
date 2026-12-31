export const DEFAULT_WIDTH = 384;
export const MIN_WIDTH = 320;
export const MAX_WIDTH = 720;
export const RESIZE_STEP = 16;
export const RESIZE_STEP_LARGE = 48;

export function clampWidth(width: number): number {
  return Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width));
}

export function getNextWidthFromKey(
  key: string,
  shiftKey: boolean,
  currentWidth: number
): number | null {
  const step = shiftKey ? RESIZE_STEP_LARGE : RESIZE_STEP;
  if (key === "ArrowLeft") return clampWidth(currentWidth + step);
  if (key === "ArrowRight") return clampWidth(currentWidth - step);
  if (key === "Home") return MIN_WIDTH;
  if (key === "End") return MAX_WIDTH;
  return null;
}

export function attachInspectorResize(
  e: PointerEvent,
  options: {
    currentWidth: number;
    onWidthChange: (width: number) => void;
    onResizingChange: (isResizing: boolean) => void;
    onCleanupComplete: () => void;
  }
): (() => void) | null {
  if (e.button !== 0 && e.pointerType === "mouse") return null;
  e.preventDefault();
  const handle = e.currentTarget as HTMLElement | null;
  const pointerId = e.pointerId;
  try {
    handle?.setPointerCapture?.(pointerId);
  } catch {
    // Ignore environments that do not support pointer capture
  }
  options.onResizingChange(true);
  const startX = e.clientX;
  const startWidth = options.currentWidth;

  const onMove = (moveEvent: PointerEvent) => {
    if (moveEvent.pointerId !== pointerId) return;
    const delta = startX - moveEvent.clientX;
    options.onWidthChange(clampWidth(startWidth + delta));
  };

  const stopResize = (endEvent?: PointerEvent) => {
    if (endEvent && endEvent.pointerId !== pointerId) return;
    options.onResizingChange(false);
    try {
      if (handle?.hasPointerCapture?.(pointerId)) {
        handle.releasePointerCapture(pointerId);
      }
    } catch {
      // Ignore environments that do not support pointer capture
    }
    handle?.removeEventListener("lostpointercapture", stopResize);
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", stopResize);
    window.removeEventListener("pointercancel", stopResize);
    options.onCleanupComplete();
  };

  handle?.addEventListener("lostpointercapture", stopResize);
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", stopResize);
  window.addEventListener("pointercancel", stopResize);

  return () => stopResize();
}
