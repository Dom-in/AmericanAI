/** Empty table row standing in for rows a windowed table does not render (see lib/useWindowedList). */
export function GapRow({ size, span }: { size: number; span: number }) {
  return (
    <tr className="row-gap" aria-hidden="true" style={{ height: size }}>
      <td colSpan={span} />
    </tr>
  );
}
