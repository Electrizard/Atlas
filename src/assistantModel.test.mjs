import test from "node:test";
import assert from "node:assert/strict";
import { clampContextTokens, conversationHistory, parentDirectory, proposalSuggestions } from "./assistantModel.ts";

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

test("assistant requests keep bounded recent conversation and omit error turns", () => {
  const turns = Array.from({ length: 11 }, (_, index) => ({
    role: index % 2 ? "assistant" : "user",
    text: `turn ${index}`,
    ...(index === 9 ? { error: true } : {}),
  }));
  const history = conversationHistory(turns);
  assert.equal(history.length, 8);
  assert.equal(history[0].content, "turn 2");
  assert.equal(history.at(-1).content, "turn 10");
  assert.ok(history.every((item) => "role" in item && "content" in item));
});

test("assistant follow-up history carries a bounded excerpt of prior Atlas evidence", () => {
  const history = conversationHistory([{
    role: "assistant",
    text: "I found an indexed result.",
    results: [{ tool: "search_index", data: { results: [{ canonicalPath: "C:/selected/Class of 09.txt" }] } }],
  }]);
  assert.match(history[0].content, /Prior Atlas tool evidence/);
  assert.match(history[0].content, /Class of 09\.txt/);
  assert.ok(history[0].content.length <= 2500);
});

test("parent directory keeps drive root and handles either slash", () => {
  assert.equal(parentDirectory("C:\\Work\\Project\\readme.txt"), "C:\\Work\\Project");
  assert.equal(parentDirectory("C:\\readme.txt"), "C:\\");
  assert.equal(parentDirectory("/tmp/file.txt"), "/tmp");
});

