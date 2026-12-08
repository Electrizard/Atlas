import test from "node:test";
import assert from "node:assert/strict";
import { clampContextTokens, parentDirectory, proposalSuggestions } from "./assistantModel.ts";

test("context budget is rounded and clamped to configured bounds", () => {
  assert.equal(clampContextTokens(8192), 8192);
  assert.equal(clampContextTokens(900), 2048);
  assert.equal(clampContextTokens(20000), 16384);
  assert.equal(clampContextTokens(Number.NaN), 8192);
});

test("proposal view accepts only exact source and destination rows", () => {
  const rows = proposalSuggestions({ suggestions: [
    { sourcePath: "C:\\x\\a.pdf", destinationPath: "C:\\x\\Documents\\a.pdf" },
    { sourcePath: "C:\\x\\b.pdf" },
    "untrusted"
  ] });
  assert.equal(rows.length, 1);
});

test("parent directory keeps drive root and handles either slash", () => {
  assert.equal(parentDirectory("C:\\Work\\Project\\readme.txt"), "C:\\Work\\Project");
  assert.equal(parentDirectory("C:\\readme.txt"), "C:\\");
  assert.equal(parentDirectory("/tmp/file.txt"), "/tmp");
});

