import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { useSubmit } from "@/lib/use-submit";
import {
  ArrowLeft,
  ArrowUpRight,
  ArrowDownToLine,
  Clock3,
  Cpu,
  FileText,
  Laptop,
  LockKeyhole,
  Maximize2,
  Minimize2,
  MessageSquare,
  PlugZap,
  Power,
  ScrollText,
  Square,
  SquareTerminal,
  Timer,
  Waypoints,
} from "lucide-react";

import { ErrorAlert, WarningAlert } from "@/components/alerts";
import { CopyButton } from "@/components/copy-button";
import { WorkflowStatusPill } from "@/features/automation/sections/workflow-cells";
import { Button } from "@/components/ui/button";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { cn } from "@/lib/utils";
import {
  stage,
  duration,
  title,
  stop,
  deleteArtifact,
  useArtifacts,
  useArtifactPreview,
  useOutput,
  liveHand,
  canManage,
  ARTIFACT_PREVIEW_BYTES,
  type Artifact,
  type LocalTerminalOpener,
  type Run,
} from "./api";

const Terminal = lazy(() => import("./Terminal"));
const warnings: Record<string, string> = {
  stalled: "A scheduled check is over 20 minutes late.",
  expired: "The workflow is past its time or lease limit.",
  worker_missing: "The original Hand disappeared. It can’t be replaced from here.",
  cleanup: "The workflow ended but its worker is still registered.",
};

function formatArtifactText(name: string, text: string, pretty: boolean): { content: string; canPretty: boolean } {
  if (!name.toLowerCase().endsWith(".json")) {
    return { content: text, canPretty: false };
  }
  try {
    const parsed = JSON.parse(text);
    return {
      content: pretty ? JSON.stringify(parsed, null, 2) : text,
      canPretty: true,
    };
  } catch {
    return { content: text, canPretty: false };
  }
}

function ArtifactViewer({
  runId,
  file,
  onBack,
}: {
  runId: string;
  file: Artifact;
  onBack: () => void;
}) {
  const preview = useArtifactPreview(runId, file.id);
  const [pretty, setPretty] = useState(true);
  const downloadHref = "/api/runs/" + runId + "/artifacts/" + encodeURIComponent(file.id);
  const formatted =
    preview.data && !preview.data.binary
      ? formatArtifactText(file.name, preview.data.text, pretty)
      : null;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b bg-muted/30 px-4 py-2.5">
        <div className="flex min-w-0 items-center gap-2">
          <Button type="button" size="sm" variant="ghost" onClick={onBack}>
            <ArrowLeft className="size-4" />
            Files
          </Button>
          <span className="truncate text-sm font-medium">{file.name}</span>
          <span className="text-xs text-muted-foreground">{file.size.toLocaleString()} bytes</span>
        </div>
        <div className="flex items-center gap-2">
          {formatted?.canPretty && (
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => setPretty((current) => !current)}
            >
              {pretty ? "Raw" : "Pretty"}
            </Button>
          )}
          {formatted && <CopyButton value={formatted.content} label="Copy" className="h-8 px-2.5" />}
          <a
            className="text-sm font-medium text-primary underline underline-offset-4"
            download={file.name}
            href={downloadHref}
          >
            Download
          </a>
        </div>
      </div>

      {preview.isPending ? (
        <p className="p-6 text-sm text-muted-foreground">Loading {file.name}…</p>
      ) : preview.isError ? (
        <div className="space-y-3 p-6">
          <p className="text-sm text-destructive" role="alert">
            {preview.error instanceof Error ? preview.error.message : "Could not load this file."}
          </p>
          <Button type="button" size="sm" variant="secondary" onClick={() => void preview.refetch()}>
            Try again
          </Button>
        </div>
      ) : preview.data.binary ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
          <FileText className="size-6 text-muted-foreground" />
          <p className="text-sm text-muted-foreground">
            Binary file cannot be previewed inline. Use Download to inspect it locally.
          </p>
          <Button asChild size="sm" variant="outline">
            <a download={file.name} href={downloadHref}>
              Download {file.name}
            </a>
          </Button>
        </div>
      ) : (
        <>
          {preview.data.truncated && (
            <div className="border-b bg-amber-500/10 px-4 py-2 text-xs text-amber-200" role="status">
              Showing first {Math.round(ARTIFACT_PREVIEW_BYTES / (1024 * 1024))} MiB of{" "}
              {file.size.toLocaleString()} bytes. Download for the full file.
            </div>
          )}
          <pre
            tabIndex={0}
            aria-label={`Contents of ${file.name}`}
            className="min-h-0 flex-1 overflow-auto bg-zinc-950 p-4 font-mono text-[13px] leading-6 break-words whitespace-pre-wrap text-zinc-100 selection:bg-primary/30"
          >
            {formatted?.content ?? ""}
          </pre>
        </>
      )}
    </div>
  );
}

function Artifacts({ run }: { run: Run }) {
  const files = useArtifacts(run);
  const [confirm, setConfirm] = useState<string | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const remove = useSubmit(deleteArtifact);

  useEffect(() => {
    setSelectedId(null);
    setConfirm(null);
  }, [run.run_id]);

  if (files.isError) return <p className="p-6" role="alert">Could not load artifacts. Check your access and try again.</p>;
  if (!files.data) return <p className="p-6">Loading artifacts…</p>;
  if (!files.data.length) return <p className="p-6 text-muted-foreground">No saved files are available for this run.</p>;

  const selected = selectedId ? files.data.find((f) => f.id === selectedId) ?? null : null;
  if (selected) {
    return <ArtifactViewer runId={run.run_id} file={selected} onBack={() => setSelectedId(null)} />;
  }

  return (
    <ul className="flex-1 divide-y overflow-auto">
      {Boolean(remove.error) && <li className="p-4 text-sm text-destructive" role="alert">Could not remove the file. Try again.</li>}
      {files.data.map((file) => (
        <li key={file.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-4">
          <div className="min-w-0 space-y-1">
            <button
              type="button"
              className="break-all text-left text-sm font-medium text-primary hover:underline underline-offset-4"
              onClick={() => setSelectedId(file.id)}
            >
              {file.name}
            </button>
            <p className="text-xs text-muted-foreground">
              {file.size.toLocaleString()} bytes
              {file.expires && " · Expires " + new Date(file.expires * 1000).toLocaleString()}
            </p>
            <code className="break-all text-xs text-muted-foreground">SHA-256 {file.sha256}</code>
          </div>
          <div className="flex items-center gap-2">
            <a
              className="text-sm font-medium text-primary underline underline-offset-4"
              download={file.name}
              href={"/api/runs/" + run.run_id + "/artifacts/" + encodeURIComponent(file.id)}
            >
              Download
            </a>
            {confirm === file.id ? (
              <>
                <Button variant="ghost" size="sm" disabled={remove.pending} onClick={() => setConfirm(null)}>
                  Cancel
                </Button>
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={remove.pending}
                  onClick={() => {
                    void remove.run(run.run_id, file.id).then(() => {
                      setConfirm(null);
                      if (selectedId === file.id) setSelectedId(null);
                      void files.refetch();
                    }).catch(() => {});
                  }}
                >
                  Delete permanently
                </Button>
              </>
            ) : (
              <Button size="sm" variant="ghost" disabled={remove.pending} onClick={() => setConfirm(file.id)}>
                Delete
              </Button>
            )}
          </div>
        </li>
      ))}
    </ul>
  );
}

function Output({ id, hand }: { id: string; hand: string }) {
  const output = useOutput(id, hand);
  const target = useRef<HTMLPreElement>(null);
  const [follow, setFollow] = useState(true);
  useEffect(() => {
    if (follow && target.current) target.current.scrollTop = target.current.scrollHeight;
  }, [follow, output.data]);
  if (output.error || !output.data?.output)
    return (
      <div className="grid h-full place-content-center justify-items-center gap-3 p-5 text-center text-sm text-zinc-400">
        <ScrollText className="size-6" />
        <p role="status">
          {output.error?.message ??
            (output.isPending ? "Loading output…" : "Waiting for background job output")}
        </p>
        {output.error && (
          <Button variant="secondary" size="sm" onClick={() => void output.refetch()}>
            Try again
          </Button>
        )}
      </div>
    );
  return (
    <>
      <pre
        ref={target}
        tabIndex={0}
        aria-label="Job output"
        onScroll={(e) => {
          const p = e.currentTarget;
          setFollow(p.scrollHeight - p.scrollTop - p.clientHeight < 24);
        }}
        className="h-full overflow-auto font-mono text-[13px] leading-6 break-words whitespace-pre-wrap selection:bg-primary/30"
      >
        {output.data.output}
      </pre>
      {!follow && (
        <Button size="sm" className="absolute right-6 bottom-4" onClick={() => setFollow(true)}>
          <ArrowDownToLine />
          Follow output
        </Button>
      )}
    </>
  );
}

const forbiddenSchemes = new Set(["http", "https", "javascript", "data", "vbscript", "file", "blob", "about"]);
function validOpener(opener?: LocalTerminalOpener): LocalTerminalOpener | undefined {
  if (!opener) return undefined;
  const label = opener.label?.trim();
  const scheme = opener.scheme?.trim().toLowerCase();
  if (!label || !scheme) return undefined;
  if (!/^[a-z][a-z0-9+.-]{1,31}$/.test(scheme) || forbiddenSchemes.has(scheme)) return undefined;
  return { label, scheme };
}

type Action = "stop" | "terminal" | "local";
export function intent(hash: string, run: Run, hasOpener = false): Action | "expired" | null {
  if (hash === "#stop") return canManage(run) && !run.ended ? "stop" : "expired";
  const match = /^#(open|rex|terminal)-(.+)$/.exec(hash);
  if (!match) return null;
  const action: Action = match[1] === "terminal" ? "terminal" : "local";
  if (action === "local" && !hasOpener) return "expired";
  return match[2] === liveHand(run) ? action : "expired";
}

function Summary({ run, thread, opener }: { run: Run; thread: string; opener?: LocalTerminalOpener }) {
  const shared = !canManage(run) && liveHand(run) !== null;
  const description = run.ended
    ? "Review the final update and results in the original Mattermost thread."
    : shared
      ? `Open a terminal here${opener ? ` or in ${opener.label}` : " or copy the CLI attach command"}. Your shell shares files and processes with the agent. Only the starter can use Job output or Stop.`
      : !canManage(run)
        ? "Follow progress in the thread. There’s no terminal available to you on this run."
        : "Output and the terminal will be available while the original Hand is leased.";
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-3 bg-muted/20 p-8 text-center">
      {run.ended ? (
        <MessageSquare className="size-6 text-muted-foreground" />
      ) : shared ? (
        <SquareTerminal className="size-6 text-muted-foreground" />
      ) : !canManage(run) ? (
        <LockKeyhole className="size-6 text-muted-foreground" />
      ) : (
        <Cpu className="size-6 text-muted-foreground" />
      )}
      <h2 className="text-lg font-semibold first-letter:uppercase">
        {run.ended
          ? `Run ${run.state}`
          : shared
            ? "Channel terminal available"
            : !canManage(run)
              ? "Channel view"
              : stage(run)}
      </h2>
      <p className="max-w-sm text-sm leading-6 text-muted-foreground">{description}</p>
      <Button asChild variant="outline" className="mt-2">
        <a href={thread} target="_blank" rel="noreferrer">
          View thread
          <ArrowUpRight />
        </a>
      </Button>
    </div>
  );
}

export function Workspace({
  run,
  site,
  opener: rawOpener,
  refresh,
}: {
  run: Run;
  site: string;
  opener?: LocalTerminalOpener;
  refresh: () => void;
}) {
  const { hash, pathname } = useLocation();
  const navigate = useNavigate();
  const hand = liveHand(run);
  const opener = validOpener(rawOpener);
  const [action, setAction] = useState(() => intent(hash, run, Boolean(opener)));
  const [connected, setConnected] = useState(false);
  const [files, setFiles] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const cancel = useSubmit(stop);
  const thread = site + "/_redirect/pl/" + run.root;
  const command = `centaur attach ${run.run_id} --hand ${hand}`;
  useEffect(() => {
    if (hash) void navigate(pathname, { replace: true });
  }, [hash, pathname, navigate]);
  const isStop = action === "stop";
  const isLocal = action === "local" && Boolean(opener);
  const used = run.elapsed_seconds;
  const left = run.remaining_seconds;
  const progress = used != null && left != null && used + left > 0 ? (100 * used) / (used + left) : null;
  const warning = warnings[run.attention ?? ""];
  const stats = [
    { name: "Elapsed", icon: Clock3, value: duration(used) },
    { name: "Time left", icon: Timer, value: duration(left) },
    { name: "Turns", icon: Waypoints, value: run.max_turns ? `${run.turns ?? 0} / ${run.max_turns}` : "—" },
    { name: "Hand profile", icon: Cpu, value: run.profile ?? "—" },
  ];
  return (
    <div className="mx-auto flex min-h-full max-w-[92rem] flex-col gap-5 p-4 sm:gap-6 sm:p-7 xl:p-9">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="min-w-0 space-y-2">
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="text-2xl font-semibold tracking-tight sm:text-[28px]">{title(run)}</h1>
            <WorkflowStatusPill status={run.state} />
          </div>
          <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
            <span className="font-mono" title={run.run_id}>
              {run.run_id.slice(0, 8)}
            </span>
            ·<span>{run.owner ? "You started this" : "Channel run"}</span>·
            <time dateTime={new Date(run.started * 1000).toISOString()}>
              {new Date(run.started * 1000).toLocaleString(undefined, {
                month: "short",
                day: "numeric",
                hour: "numeric",
                minute: "2-digit",
              })}
            </time>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button asChild variant="outline" size="sm">
            <a href={thread} target="_blank" rel="noreferrer">
              <MessageSquare />
              Thread
              <ArrowUpRight />
            </a>
          </Button>
          {canManage(run) && !run.ended && (
            <Button
              size="sm"
              variant="outline"
              className="text-destructive hover:text-destructive"
              onClick={() => setAction("stop")}
            >
              <Square className="size-3" />
              Stop
            </Button>
          )}
        </div>
      </div>
      {warning && <WarningAlert>{warning}</WarningAlert>}
      {action === "expired" && (
        <WarningAlert>This action is no longer available for the original Hand or your account.</WarningAlert>
      )}
      {cancel.error instanceof Error && <ErrorAlert>{cancel.error.message}</ErrorAlert>}
      <div>
        <dl className="grid grid-cols-2 gap-y-5 sm:grid-cols-4">
          {stats.map(({ name, icon: Icon, value }) => (
            <div
              key={name}
              className="min-w-0 pl-4 odd:pl-0 even:border-l sm:border-l sm:pl-5 sm:odd:pl-5 sm:first:border-0 sm:first:pl-0"
            >
              <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <Icon className="size-3.5" />
                {name}
              </dt>
              <dd className="mt-1.5 truncate pr-2 text-lg font-medium tracking-tight tabular-nums" title={value}>
                {value}
              </dd>
            </div>
          ))}
        </dl>
        {progress != null && (
          <div
            role="progressbar"
            aria-label="Time budget used"
            aria-valuenow={Math.round(progress)}
            className="mt-5 h-1 overflow-hidden rounded-full bg-muted"
          >
            <div className="h-full rounded-full bg-primary" style={{ width: progress + "%" }} />
          </div>
        )}
      </div>
      <section
        aria-label="Hand workspace"
        className={cn(
          "flex min-h-80 flex-1 flex-col overflow-hidden border bg-card shadow-sm",
          expanded ? "fixed inset-0 z-30" : "rounded-xl",
        )}
      >
        <div className="flex flex-wrap items-center justify-between gap-2 border-b px-4 py-3">
          <div className="flex min-w-0 items-center gap-2 text-sm font-medium">
            <span className={cn("size-2 rounded-full", hand ? "bg-primary" : "bg-muted-foreground")} />
            <span className="truncate first-letter:uppercase">{stage(run)}</span>
            {run.hand && (
              <span className="hidden font-mono text-xs font-normal text-muted-foreground xl:inline">/ {run.hand}</span>
            )}
          </div>
          {run.owner && !connected && (
            <div className="flex gap-1" role="group" aria-label="Run views">
              <Button size="sm" variant={files ? "ghost" : "secondary"} aria-pressed={!files} onClick={() => setFiles(false)}>
                {hand ? "Output" : "Summary"}
              </Button>
              <Button size="sm" variant={files ? "secondary" : "ghost"} aria-pressed={files} onClick={() => setFiles(true)}>
                Artifacts
              </Button>
            </div>
          )}
          {hand && !files && (
            <div className="flex items-center gap-1.5">
              {connected ? (
                <Button size="sm" variant="outline" onClick={() => setConnected(false)}>
                  <Power />
                  Detach
                </Button>
              ) : (
                <>
                  {opener ? (
                    <Button variant="ghost" size="sm" onClick={() => setAction("local")}>
                      <Laptop />
                      Open in {opener.label}
                    </Button>
                  ) : (
                    <CopyButton value={command} label="Copy CLI" className="h-8 px-3" />
                  )}
                  <Button size="sm" onClick={() => setAction("terminal")}>
                    <SquareTerminal />
                    Terminal
                  </Button>
                </>
              )}
              <Button
                size="icon-sm"
                variant="ghost"
                aria-label={expanded ? "Restore workspace" : "Expand workspace"}
                onClick={() => setExpanded(!expanded)}
              >
                {expanded ? <Minimize2 /> : <Maximize2 />}
              </Button>
            </div>
          )}
        </div>
        {files && run.owner ? <Artifacts run={run} /> : !hand || (!canManage(run) && !connected) ? (
          <Summary run={run} thread={thread} opener={opener} />
        ) : (
          <>
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800 bg-zinc-900 px-4 py-2.5 text-xs text-zinc-400">
              <div className="flex items-center gap-2 font-medium text-zinc-200">
                {connected ? <PlugZap className="size-4" /> : <ScrollText className="size-4" />}
                {connected ? "Shared shell" : "Job output"}
              </div>
              <span>{connected ? "Detaching keeps the run active" : "Latest 32 KiB · Refreshes every 10s"}</span>
            </div>
            <div className="relative min-h-64 flex-1 bg-zinc-950 text-zinc-200">
              <div className="absolute inset-3 sm:inset-5">
                {connected ? (
                  <Suspense fallback="Loading terminal…">
                    <Terminal id={run.run_id} hand={hand} />
                  </Suspense>
                ) : (
                  <Output id={run.run_id} hand={hand} />
                )}
              </div>
            </div>
          </>
        )}
        <footer className="flex flex-wrap justify-between gap-2 border-t px-4 py-3 text-xs text-muted-foreground">
          <div className="flex flex-wrap gap-3">
            {run.model && <span>{run.model}</span>}
            {run.hand_state && <span>Hand {run.hand_state}</span>}
          </div>
          <div className="flex flex-wrap gap-3">
            {run.last_check_seconds != null && <span>Last update {duration(run.last_check_seconds)} ago</span>}
            {run.next_check_seconds != null && !run.ended && (
              <span>Next check in {duration(run.next_check_seconds)}</span>
            )}
          </div>
        </footer>
      </section>
      <AlertDialog
        open={!!action && action !== "expired"}
        onOpenChange={(v) => {
          if (!v) setAction(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {isStop
                ? "Stop this workflow?"
                : isLocal && opener
                  ? `Open this Hand in ${opener.label}?`
                  : "Open a shared shell?"}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {isStop
                ? "Stopping releases the workspace. Save any results first."
                : `You’ll share the agent’s files and processes on ${hand}. Your commands can affect the run. Closing the shell leaves it running.`}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {isLocal && opener && (
            <div className="space-y-3 rounded-lg bg-muted p-3 text-sm">
              <p>Use the {opener.label} helper or paste this in a terminal.</p>
              <code className="block break-all text-xs">{command}</code>
              <CopyButton value={command} label="Copy command" />
            </div>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant={isStop ? "destructive" : "default"}
              disabled={isStop ? !canManage(run) || run.ended || cancel.pending : !hand}
              onClick={() => {
                if (isStop) void cancel.run(run.run_id).then(refresh, refresh);
                else if (hand && isLocal && opener)
                  window.location.href = `${opener.scheme}://attach/${run.run_id}/${hand}`;
                else if (hand) setConnected(true);
              }}
            >
              {isStop ? "Stop run" : isLocal && opener ? `Launch ${opener.label}` : "Connect"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
