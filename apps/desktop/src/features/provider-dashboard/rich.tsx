/** A translated sentence with `{name}` slots filled by elements (bold words, links). */
import { Fragment, type ReactNode } from "react";

export function richText(template: string, parts: Record<string, ReactNode>): ReactNode[] {
  return template.split(/(\{\w+\})/).map((seg, i) => {
    const name = /^\{(\w+)\}$/.exec(seg)?.[1];
    return name !== undefined && name in parts ? <Fragment key={i}>{parts[name]}</Fragment> : seg;
  });
}
