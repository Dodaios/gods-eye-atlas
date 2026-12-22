import createClient from "openapi-fetch";
import type { paths } from "./schema";

/** A refusal in words the server chose for people. */
export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

export const client = createClient<paths>({
  baseUrl: "/",
  // Lists are written `a,b`, which is what the description of the API says.
  querySerializer: { array: { style: "form", explode: false } },
});

type Reply<T> = { data?: T; error?: unknown; response: Response };

/** Unwraps a reply or throws what the server said. */
export async function ok<T>(reply: Promise<Reply<T>>): Promise<NonNullable<T>> {
  const { data, error, response } = await reply;
  if (response.ok) return data as NonNullable<T>;
  const detail = (error as { detail?: string } | undefined)?.detail;
  throw new ApiError(detail || `The server answered ${response.status}`, response.status);
}
