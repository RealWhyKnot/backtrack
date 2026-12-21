export function reveal(box: Element, el: Element): void {
  const rect = box.getBoundingClientRect();
  const bounds = el.getBoundingClientRect();
  if (bounds.top < rect.top) box.scrollTop -= rect.top - bounds.top;
  else if (bounds.bottom > rect.bottom) box.scrollTop += Math.min(bounds.bottom - rect.bottom, bounds.top - rect.top);
}
