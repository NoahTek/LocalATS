export interface FloatingPositionOptions {
  align?: "left" | "right";
  gap?: number;
  padding?: number;
  preferredHeight?: number;
  minWidth?: number;
}

export interface FloatingPosition {
  left: number;
  top: number;
  minWidth: number;
  maxHeight?: number;
  openUpward: boolean;
}

/**
 * Computes viewport-clamped `position: fixed` coordinates for a dropdown or
 * popover anchored to `anchorRect`, flipping above when space below is tight.
 */
export function computeFloatingPosition(
  anchorRect: DOMRect,
  viewport: { width: number; height: number },
  options: FloatingPositionOptions = {}
): FloatingPosition {
  const {
    align = "left",
    gap = 4,
    padding = 8,
    preferredHeight = 240,
    minWidth = anchorRect.width,
  } = options;

  const spaceBelow = Math.max(0, viewport.height - anchorRect.bottom - gap - padding);
  const spaceAbove = Math.max(0, anchorRect.top - gap - padding);
  const openUpward = spaceBelow < preferredHeight && spaceAbove > spaceBelow;

  const resolvedMinWidth = Math.min(Math.max(anchorRect.width, minWidth), Math.max(0, viewport.width - padding * 2));
  const rawLeft = align === "right" ? anchorRect.right - resolvedMinWidth : anchorRect.left;
  const maxLeft = Math.max(padding, viewport.width - resolvedMinWidth - padding);
  const left = Math.min(Math.max(padding, rawLeft), maxLeft);

  const availableHeight = openUpward ? spaceAbove : spaceBelow;
  const top = openUpward
    ? Math.max(padding, anchorRect.top - gap - Math.min(preferredHeight, availableHeight))
    : Math.min(viewport.height - padding, anchorRect.bottom + gap);

  return {
    left,
    top,
    minWidth: resolvedMinWidth,
    maxHeight: availableHeight > 0 ? availableHeight : undefined,
    openUpward,
  };
}
