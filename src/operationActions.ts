export type OperationKind = "move" | "rename" | "delete";

export function operationChoices(selectedCount: number): OperationKind[] {
  return selectedCount > 1 ? ["move", "delete"] : ["move", "rename", "delete"];
}

export function canReviewUndo(kind: string, state: string, reconciliationState: string): boolean {
  return (kind === "move" || kind === "rename") && state === "completed" && reconciliationState === "completed";
}

export function hasIndexedActionTarget(entryId: unknown, rootId: unknown, rootPath: unknown): boolean {
  return Number.isSafeInteger(entryId) && Number(entryId) > 0
    && Number.isSafeInteger(rootId) && Number(rootId) > 0
    && typeof rootPath === "string" && rootPath.length > 0;
}
