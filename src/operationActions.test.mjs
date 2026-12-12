import test from "node:test";
import assert from "node:assert/strict";
import { canReviewUndo, hasIndexedActionTarget, operationChoices } from "./operationActions.ts";

test("bulk action chooser offers only operations with one shared safe destination or target", () => {
  assert.deepEqual(operationChoices(1), ["move", "rename", "delete"]);
  assert.deepEqual(operationChoices(2), ["move", "delete"]);
  assert.deepEqual(operationChoices(100), ["move", "delete"]);
});

test("undo review is limited to fully reconciled move and rename history", () => {
  assert.equal(canReviewUndo("move", "completed", "completed"), true);
  assert.equal(canReviewUndo("rename", "completed", "completed"), true);
  assert.equal(canReviewUndo("delete", "completed", "completed"), false);
  assert.equal(canReviewUndo("move", "partial", "completed"), false);
  assert.equal(canReviewUndo("move", "completed", "dirty"), false);
});

test("context actions require a positive indexed id and selected-root identity", () => {
  assert.equal(hasIndexedActionTarget(12, 2, "C:\\Selected"), true);
  assert.equal(hasIndexedActionTarget(0, 2, "C:\\Selected"), false);
  assert.equal(hasIndexedActionTarget(12, 2, ""), false);
  assert.equal(hasIndexedActionTarget("12", 2, "C:\\Selected"), false);
});
