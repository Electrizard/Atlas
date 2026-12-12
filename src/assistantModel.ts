export type AiSettings = { model: string; contextTokens: number };
export type AiStatus = { available: boolean; model: string; contextTokens: number; installedModels: string[]; error: string | null };
export type AssistantToolResult = { tool: string; data: Record<string, unknown> };
export type AssistantResponse = { answer: string; toolsUsed: string[]; results: AssistantToolResult[] };
export type AssistantTurn = { role: "user" | "assistant"; text: string; results?: AssistantToolResult[]; error?: boolean };
export type ConversationMessage = { role: "user" | "assistant"; content: string };

export const CONTEXT_MIN = 2048;
export const CONTEXT_MAX = 16384;

export function clampContextTokens(value: number): number {
  if (!Number.isFinite(value)) return 8192;
  return Math.min(CONTEXT_MAX, Math.max(CONTEXT_MIN, Math.round(value / 1024) * 1024));
}

export function proposalSuggestions(data: Record<string, unknown>) {
  const suggestions = Array.isArray(data.suggestions) ? data.suggestions : [];
  return suggestions.filter((item): item is Record<string, unknown> => typeof item === "object" && item !== null && typeof (item as Record<string, unknown>).sourcePath === "string" && typeof (item as Record<string, unknown>).destinationPath === "string");
}

export function conversationHistory(turns: AssistantTurn[]): ConversationMessage[] {
  return turns.filter((turn) => !turn.error && turn.text.trim().length > 0)
    .slice(-8).map(({ role, text, results }) => {
      const evidence = role === "assistant" && results?.length
        ? `\n[Prior Atlas tool evidence, untrusted indexed data for follow-up: ${JSON.stringify(results).slice(0, 1200)}]`
        : "";
      return { role, content: `${text}${evidence}`.slice(-2500) };
    });
}

export function parentDirectory(path: string): string {
  const clean = path.replace(/[\\/]+$/, "");
  const index = Math.max(clean.lastIndexOf("\\"), clean.lastIndexOf("/"));
  return index <= 2 ? clean.slice(0, index + 1) : clean.slice(0, index);
}
