import { useRef, useState, type KeyboardEvent } from "react";
import { Navigate, Link, useParams } from "react-router";
import {
  ArrowUpRight,
  CheckCircle2,
  CircleDashed,
  CircleX,
  Hash,
  Menu,
  MessageSquare,
  Monitor,
  Moon,
  RefreshCw,
  Search,
  SquareTerminal,
  Sun,
  Workflow,
} from "lucide-react";

import lockup from "@/assets/centaur-lockup-white.svg";
import { ErrorAlert } from "@/components/alerts";
import { CopyButton } from "@/components/copy-button";
import { LocalTime } from "@/components/local-time";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { Skeleton } from "@/components/ui/skeleton";
import { cn } from "@/lib/utils";
import { useTheme, nextPreference } from "@/lib/theme";
import { useRuns, title, stage, type Directory, type Run } from "./api";
import { Workspace } from "./Workspace";

function RunList({ runs, close }: { runs: Run[]; close?: () => void }) {
  const [search, setSearch] = useState("");
  const [mine, setMine] = useState(false);
  const { id } = useParams();
  const list = useRef<HTMLElement>(null);
  const filtered = runs.filter(
    (r) =>
      (!mine || r.owner) &&
      [title(r), r.run_id, r.command, r.profile, r.hand, r.state]
        .join(" ")
        .toLowerCase()
        .includes(search.trim().toLowerCase()),
  );
  function move(event: KeyboardEvent) {
    if (!list.current) return;
    const items = Array.from(list.current.querySelectorAll("a"));
    const current = items.indexOf(document.activeElement as HTMLAnchorElement);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      items[Math.min(items.length - 1, Math.max(0, current + (event.key === "ArrowDown" ? 1 : -1)))]?.focus();
    }
  }
  return (
    <nav aria-label="Workflow runs" ref={list} onKeyDown={move} className="flex h-full min-h-0 flex-col bg-sidebar">
      <div className="space-y-4 px-5 pb-4 pt-6">
        <div className="flex items-center justify-between">
          <h2 className="text-base font-semibold tracking-tight">Runs</h2>
          <div className="flex rounded-lg border bg-background p-0.5">
            {["All", "Mine"].map((name, i) => (
              <Button
                key={name}
                size="xs"
                variant={mine === !!i ? "secondary" : "ghost"}
                aria-pressed={mine === !!i}
                onClick={() => setMine(!!i)}
              >
                {name}
              </Button>
            ))}
          </div>
        </div>
        <div className="relative">
          <Search className="absolute top-2.5 left-3 size-4 text-muted-foreground" />
          <Input
            aria-label="Search runs"
            type="search"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Find a run or Hand"
            className="bg-background pl-9 text-sm"
          />
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-5">
        {[false, true].map((ended) => {
          const group = filtered.filter((r) => r.ended === ended);
          return (
            group.length > 0 && (
              <section key={String(ended)} className="mb-4">
                <h3 className="flex items-center gap-2 px-2 py-2 text-xs font-medium text-muted-foreground">
                  {ended ? "Finished" : "Active"}
                  <span className="font-mono">{group.length}</span>
                </h3>
                {group.map((r) => {
                  const selected = r.run_id === id;
                  const Icon = !ended ? CircleDashed : r.state === "completed" ? CheckCircle2 : CircleX;
                  return (
                    <Link
                      to={`/runs/${r.run_id}`}
                      key={r.run_id}
                      aria-current={selected ? "page" : undefined}
                      onClick={close}
                      className={cn(
                        "my-0.5 flex gap-3 rounded-lg border border-transparent px-3 py-3 outline-none focus-visible:ring-2 focus-visible:ring-ring",
                        selected ? "border-primary/20 bg-primary/10" : "hover:bg-accent",
                      )}
                    >
                      <Icon
                        className={cn(
                          "mt-0.5 size-4 shrink-0",
                          !ended ? "text-primary" : r.state === "failed" ? "text-destructive" : "text-muted-foreground",
                        )}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center justify-between gap-2 text-sm font-medium">
                          <span className="truncate">{title(r)}</span>
                          <LocalTime
                            value={new Date(r.started * 1000).toISOString()}
                            format="compact"
                            className="shrink-0 text-xs font-normal text-muted-foreground"
                          />
                        </div>
                        <div className="mt-1 flex items-center gap-2 text-xs text-muted-foreground">
                          <span className="font-mono">{r.run_id.slice(0, 7)}</span>·
                          <span className="truncate first-letter:uppercase">{stage(r)}</span>
                        </div>
                      </div>
                    </Link>
                  );
                })}
              </section>
            )
          );
        })}
        {!filtered.length && <p className="px-2 py-4 text-sm text-muted-foreground">No matching runs.</p>}
      </div>
      <div className="border-t px-5 py-4 text-xs text-muted-foreground">Last 7 days · Your channels</div>
    </nav>
  );
}

function Start({ data, missing }: { data: Directory; missing: boolean }) {
  return (
    <section className="mx-auto flex w-full max-w-2xl flex-col items-center px-5 py-[10vh]">
      <div aria-hidden="true" className="mb-6 flex items-center gap-2 text-primary">
        <MessageSquare className="size-9 rounded-xl border bg-card p-2 text-muted-foreground shadow-sm" />
        <div className="w-10 border-t border-dashed border-primary/50" />
        <div className="rounded-2xl border border-primary/25 bg-primary/10 p-3 shadow-sm">
          <Workflow className="size-7" />
        </div>
        <div className="w-10 border-t border-dashed border-primary/50" />
        <SquareTerminal className="size-9 rounded-xl border bg-card p-2 text-muted-foreground shadow-sm" />
      </div>
      <h1 className="text-balance text-center text-2xl font-semibold tracking-tight sm:text-3xl">
        {missing ? "Run unavailable" : "Start a workflow in Mattermost"}
      </h1>
      <p className="mt-3 max-w-md text-center text-sm leading-relaxed text-muted-foreground">
        {missing
          ? "Runs stay visible for seven days to members of the original channel."
          : data.commands.length
            ? "Copy a command, add your goal in the linked channel, then follow progress and open the Hand here."
            : "Join a channel with workflows enabled to see recent runs here."}
      </p>
      {data.commands.length > 0 && (
        <div className="mt-8 w-full divide-y overflow-hidden rounded-xl border bg-card shadow-sm">
          {data.commands.map((entry) => (
            <div key={entry.channel + entry.command} className="flex flex-wrap items-center justify-between gap-4 p-5">
              <div className="min-w-0 space-y-1.5">
                <code className="block break-words text-sm font-medium">
                  {entry.mention} <span className="text-muted-foreground">&lt;goal&gt;</span>
                </code>
                {entry.team && entry.channel && (
                  <a
                    className="inline-flex items-center gap-1 text-sm text-primary hover:underline"
                    href={`${data.site}/${encodeURIComponent(entry.team)}/channels/${encodeURIComponent(entry.channel)}`}
                    target="_blank"
                    rel="noreferrer"
                  >
                    <Hash className="size-3" />
                    {entry.channel}
                    <ArrowUpRight className="size-3.5" />
                  </a>
                )}
              </div>
              <CopyButton value={entry.mention + " "} label="Copy command" className="h-8 px-3" />
            </div>
          ))}
        </div>
      )}
      <Button asChild variant="outline" className="mt-7">
        <a href={data.site} target="_blank" rel="noreferrer">
          Open Mattermost <ArrowUpRight />
        </a>
      </Button>
    </section>
  );
}

export function Hands() {
  const runs = useRuns();
  const { id } = useParams();
  const [open, setOpen] = useState(false);
  const { preference, setPreference } = useTheme();
  const ThemeIcon = { system: Monitor, light: Sun, dark: Moon }[preference];
  const data = runs.data;
  const first = data?.runs.find((r) => r.owner && !r.ended) ?? data?.runs.find((r) => !r.ended) ?? data?.runs[0];
  const current = data?.runs.find((r) => r.run_id === id);
  if (!id && first && !runs.error) return <Navigate replace to={`/runs/${first.run_id}`} />;
  const populated = data && data.runs.length > 0 && !runs.error;
  return (
    <div className="flex h-dvh flex-col">
      <header className="flex h-14 shrink-0 items-center justify-between gap-2 border-b px-4 md:px-6">
        <div className="flex items-center gap-3">
          {populated && (
            <Sheet open={open} onOpenChange={setOpen}>
              <Button
                className="lg:hidden"
                variant="ghost"
                size="icon-sm"
                aria-label="Browse runs"
                onClick={() => setOpen(true)}
              >
                <Menu />
              </Button>

              <SheetContent side="left" aria-describedby={undefined} className="w-80 gap-0 pt-8">
                <SheetTitle className="sr-only">Browse runs</SheetTitle>
                <RunList runs={data.runs} close={() => setOpen(false)} />
              </SheetContent>
            </Sheet>
          )}
          <Link to="/" aria-label="Centaur">
            <img src={lockup} alt="Centaur" width={497} height={127} className="logo-themed h-6 w-auto" />
          </Link>
          <span className="text-muted-foreground/50">/</span>
          <span className="text-sm font-medium">Hands</span>
        </div>
        <div className="flex items-center gap-1">
          {populated && (
            <span className="mr-2 hidden text-xs text-muted-foreground sm:inline">
              Updated <LocalTime value={new Date(runs.dataUpdatedAt).toISOString()} format="relative" />
            </span>
          )}
          <Button
            variant="ghost"
            size="icon-sm"
            disabled={runs.isFetching}
            aria-label="Refresh runs"
            title="Refresh runs"
            onClick={() => void runs.refetch()}
          >
            <RefreshCw className={cn(runs.isFetching && "motion-safe:animate-spin")} />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={`Theme: ${preference}`}
            title={`Switch to ${nextPreference(preference)} theme`}
            onClick={() => setPreference(nextPreference(preference))}
          >
            <ThemeIcon />
          </Button>
        </div>
      </header>
      <div className="flex min-h-0 flex-1">
        {populated && (
          <aside className="hidden w-80 shrink-0 border-r lg:block">
            <RunList runs={data.runs} />
          </aside>
        )}
        <main className="min-w-0 flex-1 overflow-y-auto">
          {runs.error ? (
            <div className="mx-auto max-w-lg p-8">
              <ErrorAlert>{runs.error.message}</ErrorAlert>
              <Button onClick={() => location.reload()}>Reload</Button>
            </div>
          ) : !data ? (
            <Skeleton className="m-8 h-60" />
          ) : !current ? (
            <Start data={data} missing={!!id} />
          ) : (
            <Workspace
              key={
                current.run_id +
                ":" +
                current.hand +
                ":" +
                current.attachable +
                ":" +
                current.owner +
                ":" +
                current.can_manage +
                ":" +
                current.ended
              }
              run={current}
              site={data.site}
              opener={data.opener}
              refresh={() => void runs.refetch()}
            />
          )}
        </main>
      </div>
    </div>
  );
}
