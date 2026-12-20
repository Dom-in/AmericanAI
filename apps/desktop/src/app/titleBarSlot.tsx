/** The free middle of the title bar, which the open screen may fill (the chat puts its tabs there). */
import { createContext, useContext, type ReactNode } from "react";
import { createPortal } from "react-dom";

export const TitleBarSlotContext = createContext<HTMLElement | null>(null);

/** Renders its children in the title bar while mounted. The search box shrinks to a button meanwhile. */
export function TitleBarSlot({ children }: { children: ReactNode }) {
  const slot = useContext(TitleBarSlotContext);
  return slot ? createPortal(children, slot) : null;
}
