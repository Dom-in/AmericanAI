/** Reading the person's text selection inside one element. Browser only. */

/** The part of the selection inside `root`, or null. The selection must start in `root`; what runs past its edge is cut off. */
function rangeInside(root: HTMLElement): Range | null {
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || sel.rangeCount === 0 || !root.contains(sel.anchorNode)) return null;
  const range = sel.getRangeAt(0).cloneRange();
  // A triple click ends at the start of the next block, which can be outside.
  if (!root.contains(range.startContainer)) range.setStart(root, 0);
  if (!root.contains(range.endContainer)) range.setEnd(root, root.childNodes.length);
  return range.toString().trim() === "" ? null : range;
}

/** Where to put the Comment button: under the selection, inside `host`. */
export function selectionSpot(root: HTMLElement, host: HTMLElement): { top: number; left: number } | null {
  const range = rangeInside(root);
  if (!range) return null;
  const rects = range.getClientRects();
  const last = rects[rects.length - 1] ?? range.getBoundingClientRect();
  const box = host.getBoundingClientRect();
  return { top: last.bottom - box.top, left: Math.max(0, Math.min(last.left - box.left, box.width - 140)) };
}

/** The selected text inside `root`, with line breaks between blocks, and the selection cleared. */
export function takeSelection(root: HTMLElement): string | null {
  const range = rangeInside(root);
  const sel = window.getSelection();
  if (!range || !sel) return null;
  // Selection.toString() keeps the breaks between list items; Range.toString() does not.
  sel.removeAllRanges();
  sel.addRange(range);
  const text = sel.toString();
  sel.removeAllRanges();
  return text;
}
