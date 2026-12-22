import type {
  Activity,
  Attribution,
  Grid,
  GridView,
  LayerData,
  LayerView,
  LookReport,
  Place,
  RecordView,
  Revision,
  Series,
  SeriesView,
  SourceView,
  WeatherValue,
} from "./schema";

/** What every visitor may know about a source. The installation's own view has more. */
export type SourceInfo = Pick<
  SourceView,
  | "id"
  | "name"
  | "provider"
  | "provider_url"
  | "description"
  | "documentation_url"
  | "license"
  | "coverage"
  | "kinds"
  | "known_limitations"
  | "simulated"
  | "update_interval_secs"
  | "freshness"
> & {
  status: Pick<SourceView["status"], "source_id" | "state" | "enabled" | "last_success" | "data_timestamp" | "record_count"> &
    Partial<SourceView["status"]>;
};

export type Meta = {
  version: string;
  offline: boolean;
  detailed_map?: boolean;
  generated_at?: string;
  attribution?: Attribution[];
};

export type LayerQuery = { at?: string; window_hours?: number; min_value?: number; limit?: number; cell?: number; bbox?: string };

/** What the map and its panels read. One implementation asks the server, the other reads static files. */
export interface Reader {
  /** Whether past moments and other time windows can be asked for. */
  readonly hasHistory: boolean;
  /** Whether a part of the map can be asked for on its own. */
  readonly hasParts: boolean;
  meta(): Promise<Meta>;
  sources(): Promise<SourceInfo[]>;
  layers(): Promise<LayerView[]>;
  layer(id: string, query: LayerQuery): Promise<LayerData>;
  record(id: string): Promise<RecordView>;
  revisions(id: string): Promise<Revision[]>;
  /** An address the browser may load as an image, or nothing. Cameras may look in several directions. */
  preview(record: RecordView, view?: number): string | undefined;
  /** Where pieces of the detailed maps come from, if there are any. */
  readonly tiles?: string;
  /** Has the providers of a layer asked about a part of the map, where that is needed. */
  look?(layer: string, bbox: [number, number, number, number]): Promise<LookReport>;
  grids(): Promise<Grid[]>;
  grid(metric: string, at: string): Promise<GridView>;
  weather(lat: number, lon: number, at?: string): Promise<WeatherValue[]>;
  places(query: string): Promise<Place[]>;
  series(): Promise<Series[]>;
  seriesPoints(id: string, query: { from?: string; as_of?: string }): Promise<SeriesView>;
  /** Calls back for every new journal entry until the returned function is called. */
  follow(onEntry: (entry: Activity) => void, onConnection: (connected: boolean) => void): () => void;
}
