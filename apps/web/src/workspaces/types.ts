import type { LucideIcon } from "lucide-react";
import type { ComponentType } from "react";
import type { RecordView } from "../data/schema";
import type { Key } from "../i18n";

export type Workspace = { id: string; title: Key; Icon: LucideIcon; Page: ComponentType };
export type RecordActionsProps = { record: RecordView };
