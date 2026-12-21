/**
 * A connection test proves the key works but does not list models. After a
 * passing test the account's models are listed again, so the row does not
 * keep showing "0 models" until the owner refreshes by hand.
 */
export async function testThenList<R>(steps: { test: () => Promise<R>; list: () => Promise<unknown>; refresh: () => Promise<unknown> }): Promise<R> {
  const report = await steps.test();
  try {
    await steps.list();
  } catch {
    // The test passed; a list that fails now can still be refreshed by hand.
  }
  await steps.refresh();
  return report;
}
