import { useMutation, useQuery } from "@tanstack/react-query";
import { client, ok } from "./api";
import { queryClient } from "./queries";
import type {
  AiSettings,
  BoardPatch,
  BoardView,
  ExportFormat,
  LoadLimits,
  Meta,
  MissionDraft,
  NewApiKey,
  NewUser,
  ResearchSettings,
} from "./schema";

/** Everything only the private program does. The public website never loads this file. */

export const useCaller = () => useQuery({ queryKey: ["meta"], queryFn: () => ok(client.GET("/api/v1/meta")) as Promise<Meta> });

/** Whether the signed-in person may do something; the server checks it again in any case. */
export function useMay(permission: string): boolean {
  return useCaller().data?.caller?.permissions.includes(permission) ?? false;
}

/** A change on the server, after which the named lists are loaded again. */
export function useChange<I = void, O = unknown>(change: (input: I) => Promise<O>, ...stale: string[]) {
  return useMutation({
    mutationFn: change,
    networkMode: "always",
    onSettled: () => Promise.all(stale.map((key) => queryClient.invalidateQueries({ queryKey: [key] }))),
  });
}

const path = <T extends object>(p: T) => ({ params: { path: p } });

export const boards = {
  list: () => ok(client.GET("/api/v1/boards")),
  get: (id: string) => ok(client.GET("/api/v1/boards/{id}", path({ id }))) as Promise<BoardView>,
  create: (title: string, description = "") => ok(client.POST("/api/v1/boards", { body: { title, description } })),
  rename: (id: string, title: string, description: string) =>
    ok(client.PUT("/api/v1/boards/{id}", { ...path({ id }), body: { title, description } })),
  remove: (id: string) => ok(client.DELETE("/api/v1/boards/{id}", path({ id }))),
  change: (id: string, body: BoardPatch) =>
    ok(client.POST("/api/v1/boards/{id}/changes", { ...path({ id }), body })) as Promise<BoardView>,
  pin: (id: string, record_id: string, x: number, y: number) =>
    ok(client.POST("/api/v1/boards/{id}/records", { ...path({ id }), body: { record_id, x, y } })),
  compare: (id: string, left: string, right: string, field: string) =>
    ok(client.POST("/api/v1/boards/{id}/comparisons", { ...path({ id }), body: { left, right, field } })),
  pinAnswer: (id: string, answer_id: string, x: number, y: number) =>
    ok(client.POST("/api/v1/boards/{id}/answers", { ...path({ id }), body: { answer_id, x, y } })),
  noteWeather: (id: string, record_id: string, x: number, y: number) =>
    ok(client.POST("/api/v1/boards/{id}/weather-hypotheses", { ...path({ id }), body: { record_id, x, y } })),
  exportAddress: (id: string, format: ExportFormat) => `/api/v1/boards/${encodeURIComponent(id)}/export?format=${format}`,
};

export const useBoards = () => useQuery({ queryKey: ["boards"], queryFn: boards.list });
export const useBoard = (id: string | undefined) =>
  useQuery({ queryKey: ["board", id], queryFn: () => boards.get(id as string), enabled: Boolean(id) });

export const weatherBeside = (id: string) => ok(client.GET("/api/v1/records/{id}/weather", path({ id })));

export const missions = {
  list: () => ok(client.GET("/api/v1/missions")),
  get: (id: string) => ok(client.GET("/api/v1/missions/{id}", path({ id }))),
  create: (body: MissionDraft) => ok(client.POST("/api/v1/missions", { body })),
  pause: (id: string) => ok(client.POST("/api/v1/missions/{id}/pause", path({ id }))),
  resume: (id: string) => ok(client.POST("/api/v1/missions/{id}/resume", path({ id }))),
  cancel: (id: string) => ok(client.POST("/api/v1/missions/{id}/cancel", path({ id }))),
};

export const ai = {
  get: () => ok(client.GET("/api/v1/ai")),
  set: (body: AiSettings) => ok(client.PUT("/api/v1/ai", { body })),
  credential: (id: string, value: string | null) =>
    ok(client.PUT("/api/v1/ai/providers/{id}/credential", { ...path({ id }), body: { value } })),
};
export const useAi = () => useQuery({ queryKey: ["ai"], queryFn: ai.get, enabled: useMay("UseAi") });

export const sources = {
  switch: (id: string, enabled: boolean) => ok(client.PATCH("/api/v1/sources/{id}", { ...path({ id }), body: { enabled } })),
  refresh: (id: string) => ok(client.POST("/api/v1/sources/{id}/refresh", path({ id }))),
  credential: (id: string, value: string | null) =>
    ok(client.PUT("/api/v1/sources/{id}/credential", { ...path({ id }), body: { value } })),
};

export const integrations = {
  list: () => ok(client.GET("/api/v1/integrations")),
  search: ({ address, words }: { address: string; words: string }) =>
    ok(client.POST("/api/v1/catalog/search", { body: { address, words } })),
  fileText: (catalog: string, url: string) => ok(client.POST("/api/v1/catalog/file", { body: { catalog, url } })),
  save: (manifest: unknown) => ok(client.PUT("/api/v1/integrations", { body: { manifest } })),
  preview: (manifest: unknown, sample?: string) =>
    ok(client.POST("/api/v1/integrations/preview", { body: { manifest, sample } })),
  approve: (id: string, digest: string) =>
    ok(client.POST("/api/v1/integrations/{id}/approve", { ...path({ id }), body: { digest } })),
  disable: (id: string) => ok(client.POST("/api/v1/integrations/{id}/disable", path({ id }))),
  remove: (id: string) => ok(client.DELETE("/api/v1/integrations/{id}", path({ id }))),
  upload: (id: string, file: File) =>
    ok(
      client.POST("/api/v1/integrations/{id}/file", {
        ...path({ id }),
        body: file as unknown as string,
        bodySerializer: (b: unknown) => b as Blob,
        headers: { "content-type": "application/octet-stream" },
      }),
    ),
};
export const useIntegrations = () =>
  useQuery({ queryKey: ["integrations"], queryFn: integrations.list, enabled: useMay("Administer") });

export const settings = {
  get: () => ok(client.GET("/api/v1/settings")),
  offline: (offline: boolean) => ok(client.PUT("/api/v1/settings/network", { body: { offline } })),
  map: (details: boolean) => ok(client.PUT("/api/v1/settings/map", { body: { details } })),
  research: (body: ResearchSettings) => ok(client.PUT("/api/v1/settings/research", { body })),
  load: (body: LoadLimits) => ok(client.PUT("/api/v1/settings/load", { body })),
  backup: () => ok(client.POST("/api/v1/backups")),
};

/** How busy the computer is; asked again while the page is open. */
export const useLoad = () =>
  useQuery({ queryKey: ["load"], queryFn: () => ok(client.GET("/api/v1/load")), refetchInterval: 15_000 });

export const access = {
  keys: () => ok(client.GET("/api/v1/keys")),
  createKey: (body: NewApiKey) => ok(client.POST("/api/v1/keys", { body })),
  rotateKey: (id: string) => ok(client.POST("/api/v1/keys/{id}/rotate", path({ id }))),
  revokeKey: (id: string) => ok(client.DELETE("/api/v1/keys/{id}", path({ id }))),
  requests: (id: string) => ok(client.GET("/api/v1/keys/{id}/requests", path({ id }))),
  users: () => ok(client.GET("/api/v1/users")),
  createUser: (body: NewUser) => ok(client.POST("/api/v1/users", { body })),
  removeUser: (id: string) => ok(client.DELETE("/api/v1/users/{id}", path({ id }))),
  password: (id: string, password: string) =>
    ok(client.PUT("/api/v1/users/{id}/password", { ...path({ id }), body: { password } })),
  signIn: (name: string, password: string) => ok(client.POST("/api/v1/session", { body: { name, password }, parseAs: "text" })),
  signOut: () => ok(client.DELETE("/api/v1/session", { parseAs: "text" })),
};

export const forecast = (id: string, hours: number, as_of?: string) =>
  ok(client.GET("/api/v1/series/{id}/forecast", { params: { path: { id }, query: { hours, as_of } } }));
