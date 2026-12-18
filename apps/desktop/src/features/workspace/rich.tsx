import { Fragment, type ReactNode } from "react";

/**
 * Translated text with React nodes (bold names, links) in place of `{name}` placeholders.
 * Pass the plain params to `t()` and leave these out: `t` keeps an unfilled `{name}` as is.
 */
export function rich(text: string, nodes: Record<string, ReactNode>): ReactNode[] {
  return text.split(/(\{\w+\})/).map((part, i) => {
    const name = /^\{(\w+)\}$/.exec(part)?.[1];
    return <Fragment key={i}>{name !== undefined && name in nodes ? nodes[name] : part}</Fragment>;
  });
}
