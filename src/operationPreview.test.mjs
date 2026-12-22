import test from "node:test";
import assert from "node:assert/strict";
import { OperationPreviewTimeoutError, withOperationPreviewTimeout } from "./operationPreview.ts";

test("preview timeout settles and requests backend cancellation", async () => {
  let cancelled = false;
  await assert.rejects(
    withOperationPreviewTimeout(new Promise(() => {}), 5, () => { cancelled = true; }),
    OperationPreviewTimeoutError,
  );
  assert.equal(cancelled, true);
});

test("preview result resolves before the timeout without cancelling", async () => {
  let cancelled = false;
  const value = await withOperationPreviewTimeout(Promise.resolve("preview"), 1000, () => { cancelled = true; });
  assert.equal(value, "preview");
  assert.equal(cancelled, false);
});
