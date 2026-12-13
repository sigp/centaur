import { useQuery } from "@tanstack/react-query";

export interface Run {
  run_id: string;
  root: string;
  workflow: string;
  command: string;
  title?: string | null;
  started: number;
  state: string;
  ended: boolean;
  owner: boolean;
  can_manage?: boolean;
  attachable: boolean;
  hand?: string | null;
  profile?: string | null;
  hand_state?: string | null;
  phase?: string | null;
  attention?: string | null;
  outcome?: string | null;
  model?: string | null;
  elapsed_seconds?: number | null;
  remaining_seconds?: number | null;
  last_check_seconds?: number | null;
  next_check_seconds?: number | null;
  turns?: number | null;
  max_turns?: number | null;
}

export interface Entry {
  command: string;
  mention: string;
  team?: string;
  channel?: string;
}

export interface LocalTerminalOpener {
  label: string;
  scheme: string;
}

export interface Directory {
  site: string;
  runs: Run[];
  commands: Entry[];
  opener?: LocalTerminalOpener;
}

// This entry is served by the staff gateway. No operator session or API key crosses origins.
async function request<T>(path: string, options: RequestInit): Promise<T> {
  const response = await fetch("/api/runs" + path, { ...options, redirect: "manual", cache: "no-store" });
  if (response.type === "opaqueredirect" || response.status === 401)
    throw new Error("Session expired. Reload to sign in.");
  if (!response.ok) {
    const failure = await response.json().catch(() => null);
    throw new Error(failure?.error || "Unable to reach this run. Check your channel access.");
  }
  return response.json();
}

export function useRuns() {
  return useQuery({
    queryKey: ["hands"],
    queryFn: ({ signal }) => request<Directory>("", { signal }),
    refetchInterval: 20_000,
  });
}

interface Artifact {
  id: string;
  name: string;
  size: number;
  sha256: string;
  expires: number | null;
}

export async function deleteArtifact(run: string, id: string) {
  return request<{ removed: string }>("/" + run + "/artifacts/" + encodeURIComponent(id), {
    method: "DELETE",
    headers: { "x-centaur-confirm": id },
  });
}

export function useArtifacts(run: Run) {
  return useQuery({
    queryKey: ["hands", run.run_id, "artifacts"],
    queryFn: ({ signal }) => request<Artifact[]>("/" + run.run_id + "/artifacts", { signal }),
    enabled: run.owner,
    refetchInterval: run.ended ? false : 15_000,
    gcTime: 0,
  });
}

export function useOutput(id: string, hand: string) {
  return useQuery({
    queryKey: ["hands", id, hand],
    queryFn: ({ signal }) => request<{ output: string }>(`/${id}/output/${hand}`, { signal }),
    refetchInterval: 10_000,
    gcTime: 0,
  });
}

export async function stop(id: string) {
  const result = await request<{ state: string }>(`/${id}/stop`, {
    method: "POST",
    headers: { "x-centaur-confirm": id },
  });
  if (!["cancelled", "completed", "failed"].includes(result.state))
    throw new Error("Waiting for cancellation. Check the run again.");
}

export function title(run: Run) {
  if (run.title?.trim()) return run.title.trim();
  return run.workflow.replaceAll("_", " ");
}

export function duration(seconds?: number | null) {
  if (seconds == null) return "—";
  if (seconds < 60) return seconds + "s";
  const minutes = Math.floor(seconds / 60);
  return minutes < 60 ? minutes + "m" : `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

export function stage(run: Run) {
  if (run.ended) return (run.outcome ?? run.state).replaceAll("_", " ");
  const labels: Record<string, string> = {
    STARTING: "Starting workflow",
    PROVISIONING: "Requesting Hand",
    CONTINUE: "Agent working",
    WAIT: "Background job",
    BLOCKED: "Reporting blocker",
    LIMITED: "Reporting limit",
    DONE: "Preparing report",
  };
  return labels[run.phase ?? ""] ?? run.state;
}

export function canManage(run: Run) {
  return run.owner || run.can_manage === true;
}

export function liveHand(run: Run) {
  return run.attachable && !run.ended && run.hand && /^hnd_[0-9a-f]{12}$/.test(run.hand) ? run.hand : null;
}
