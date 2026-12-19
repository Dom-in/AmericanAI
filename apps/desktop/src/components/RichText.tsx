import { Fragment, type ReactNode } from "react";

/**
 * A translated sentence with React nodes (bold names, links, badges) in place of `{name}` slots.
 * Pass the plain params to `t()` and leave these out: `t` keeps an unfilled `{name}` as is, and
 * `rich` swaps it for the node. Slots without a node stay as written.
 */
export function rich(text: string, nodes: Record<string, ReactNode>): ReactNode[] {
  return text.split(/(\{\w+\})/).map((part, i) => {
    const name = /^\{(\w+)\}$/.exec(part)?.[1];
    return name !== undefined && name in nodes ? <Fragment key={i}>{nodes[name]}</Fragment> : part;
  });
}

/** `rich` as a component: `<RichText text={t("ns.key")} nodes={{ name: <strong>{name}</strong> }} />`. */
export function RichText({ text, nodes }: { text: string; nodes: Record<string, ReactNode> }) {
  return <>{rich(text, nodes)}</>;
}
