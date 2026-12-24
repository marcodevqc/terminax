// In-app drags run on pointer events, not HTML5 drag and drop: the native handler that brings
// files in from the desktop (Tauri's dragDropEnabled) turns HTML5 drops off on Windows.
//
// Drop targets carry `data-drop="<value>"`; the one under the pointer gets `data-drop-over`
// while dragging, for styling. Escape cancels.

const THRESHOLD = 5;

export function pointerDrag(down: React.PointerEvent, onDrop: (value: string, target: HTMLElement) => void) {
  if (down.button !== 0) return;
  const x0 = down.clientX;
  const y0 = down.clientY;
  let dragging = false;
  let over: HTMLElement | null = null;

  const mark = (el: HTMLElement | null) => {
    if (el === over) return;
    over?.removeAttribute("data-drop-over");
    el?.setAttribute("data-drop-over", "");
    over = el;
  };
  const targetAt = (e: PointerEvent) => document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>("[data-drop]") ?? null;

  const move = (e: PointerEvent) => {
    if (!dragging && Math.hypot(e.clientX - x0, e.clientY - y0) < THRESHOLD) return;
    if (!dragging) {
      dragging = true;
      document.body.dataset.dragging = "";
    }
    mark(targetAt(e));
  };
  const up = (e: PointerEvent) => {
    const target = dragging ? targetAt(e) : null;
    const was = dragging;
    end();
    if (!was) return;
    // The click that follows the release belongs to the drag, not to whatever is under it.
    const eat = (c: MouseEvent) => (c.stopPropagation(), c.preventDefault());
    window.addEventListener("click", eat, true);
    setTimeout(() => window.removeEventListener("click", eat, true));
    if (target) onDrop(target.dataset.drop ?? "", target);
  };
  const key = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || !dragging) return;
    e.preventDefault();
    e.stopPropagation();
    end();
  };
  function end() {
    mark(null);
    dragging = false;
    delete document.body.dataset.dragging;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", end);
    window.removeEventListener("keydown", key, true);
  }
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", end);
  window.addEventListener("keydown", key, true);
}
