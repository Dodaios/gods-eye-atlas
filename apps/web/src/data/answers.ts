import { ApiError } from "./api";
import type { Answer, Ask, Event } from "./schema";

/** Splits a stream of server-sent events into its messages. */
export function events(onEvent: (name: string, data: string) => void) {
  let rest = "";
  return (chunk: string) => {
    rest += chunk;
    let end = rest.indexOf("\n\n");
    while (end >= 0) {
      const lines = rest.slice(0, end).split("\n");
      rest = rest.slice(end + 2);
      const value = (key: string) => lines.filter((l) => l.startsWith(`${key}:`)).map((l) => l.slice(key.length + 1).trimStart());
      const data = value("data").join("\n");
      if (data) onEvent(value("event")[0] ?? "message", data);
      end = rest.indexOf("\n\n");
    }
  };
}

/** Asks a model and reports what it does. Its hidden reasoning is not part of that. */
export async function ask(question: Ask, onProgress: (p: Event) => void, signal: AbortSignal): Promise<Answer> {
  const response = await fetch("/api/v1/ai/answers", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(question),
    signal,
  });
  if (!response.ok || !response.body) {
    const problem = (await response.json().catch(() => undefined)) as { detail?: string } | undefined;
    throw new ApiError(problem?.detail ?? `The server answered ${response.status}`, response.status);
  }
  let answer: Answer | undefined;
  let problem: string | undefined;
  const feed = events((name, data) => {
    if (name === "progress") onProgress(JSON.parse(data) as Event);
    if (name === "answer") answer = JSON.parse(data) as Answer;
    if (name === "problem") problem = (JSON.parse(data) as { detail: string }).detail;
  });
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  for (let part = await reader.read(); !part.done; part = await reader.read()) feed(part.value);
  if (problem) throw new ApiError(problem, 500);
  if (!answer) throw new ApiError("The connection ended before the answer was complete", 0);
  return answer;
}
