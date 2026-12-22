export class OperationPreviewTimeoutError extends Error {
  constructor() {
    super("Preparing the exact preview took too long. Atlas cancelled the request where possible; no file operation was performed. Retry after the affected folder is available.");
    this.name = "OperationPreviewTimeoutError";
  }
}

export function withOperationPreviewTimeout<T>(
  operation: Promise<T>,
  timeoutMs: number,
  onTimeout: () => void,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => {
      try { onTimeout(); } catch { /* the timeout still needs to settle the UI */ }
      reject(new OperationPreviewTimeoutError());
    }, timeoutMs);
    operation.then(
      (value) => { clearTimeout(timer); resolve(value); },
      (error: unknown) => { clearTimeout(timer); reject(error); },
    );
  });
}
