import { isKey, t } from "./i18n.ts";

let csrf = "";
let onLoggedOut = () => {};

export function setCsrf(token: string): void {
  csrf = token;
}

export function whenLoggedOut(callback: () => void): void {
  onLoggedOut = callback;
}

export class ApiError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

export async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { "x-csrf-token": csrf };
  if (body !== undefined) headers["content-type"] = "application/json";
  let response: Response;
  try {
    response = await fetch(`/api${path}`, { method, headers, body: JSON.stringify(body) });
  } catch {
    throw new ApiError("network", t("error.network"));
  }
  const text = await response.text();
  if (response.ok) return (text ? JSON.parse(text) : undefined) as T;
  let error = { code: "internal", message: `${response.status} ${response.statusText}` };
  try {
    error = JSON.parse(text).error;
  } catch {
    // Not one of Rookery's own errors: the status line is all there is.
  }
  if (response.status === 401) onLoggedOut();
  throw toError(error);
}

export function toError({ code, message }: { code: string; message: string }): ApiError {
  const key = `error.${code}`;
  return new ApiError(code, isKey(key) ? t(key, { message }) : message);
}

export function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
