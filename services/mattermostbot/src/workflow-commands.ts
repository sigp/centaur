import type { MattermostbotOptions } from "./types";

export function parseWorkflowCommands(raw?: string): MattermostbotOptions["workflowCommands"] {
  if (!raw) return [];
  const rules = JSON.parse(raw);
  if (!Array.isArray(rules) || !rules.every(rule =>
    typeof rule?.channel === "string" && /^[a-z0-9]+$/.test(rule.channel) &&
    (rule.channel_name === undefined || (typeof rule.channel_name === "string" && /^[a-z0-9_-]+$/.test(rule.channel_name))) &&
    (rule.title === undefined || rule.title === null || (typeof rule.title === "string" && /^[^\r\n\t\x00-\x1f]{1,80}$/.test(rule.title.trim()) && rule.title.trim().length > 0)) &&
    (rule.channel_terminal === undefined || typeof rule.channel_terminal === "boolean") &&
    (rule.channel_controls === undefined || typeof rule.channel_controls === "boolean") &&
    (rule.command === undefined || rule.command === null || (typeof rule.command === "string" && /^[a-z][a-z0-9_-]*$/.test(rule.command))) &&
    typeof rule.workflow === "string" && /^[a-z][a-z0-9_-]*$/.test(rule.workflow)
  )) throw new Error("Invalid MATTERMOSTBOT_WORKFLOW_COMMANDS");
  return rules.map((rule) => ({
    ...rule,
    ...(rule.command == null ? { command: undefined } : {}),
  }));
}

export function parseWorkflowMention(text: string, bot: string) {
  const match = /^@([a-z0-9._-]+)\s+!([a-z][a-z0-9_-]*)(?:\s+([\s\S]*))?$/i.exec(text.trim());
  if (!match || match[1]?.toLowerCase() !== bot.replace(/^@/, "").toLowerCase()) return;
  return { command: match[2]!.toLowerCase(), goal: match[3]?.trim() ?? "" };
}

function duration(value: number): string {
  const seconds = Math.max(0, Math.floor(value));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

export function workflowWarning(reason: unknown): string | undefined {
  switch (reason) {
    case "stalled": return "The workflow missed a scheduled check by over 20 minutes.";
    case "expired": return "The workflow is still active past its time or lease limit.";
    case "worker_missing": return "The worker disappeared while the workflow was waiting for a job.";
    case "cleanup": return "The workflow ended over five minutes ago and its worker is still registered. Please ask an operator to check cleanup.";
  }
}

function safeLabel(value: unknown): string | undefined {
  return typeof value === "string" && /^[a-zA-Z0-9._:/-]{1,128}$/.test(value) ? value : undefined;
}

export function workflowStatusText(
  data: Record<string, unknown>,
  mention: string,
  stopping: boolean,
): string | undefined {
  const state = safeLabel(data.state);
  if (!state || !["pending", "running", "sleeping", "completed", "failed", "cancelled"].includes(state)) return;
  const finished = ["completed", "failed", "cancelled"].includes(state);
  const description = new Map([
    ["STARTING", "starting"], ["PROVISIONING", "waiting for a worker"],
    ["WAIT", "checking a background job"], ["CONTINUE", "working"],
    ["DONE", "reporting"], ["BLOCKED", "reporting a blocker"], ["LIMITED", "reporting a limit"],
  ]).get(String(data.phase));
  const outcome = finished ? safeLabel(data.outcome) : description;
  const lines = [`**${state}${outcome ? ` · ${outcome}` : ""}**`];
  const timing: string[] = [];
  if (typeof data.elapsed_seconds === "number") timing.push(`${duration(data.elapsed_seconds)} elapsed`);
  if (!finished && typeof data.remaining_seconds === "number") timing.push(`${duration(data.remaining_seconds)} left`);
  if (typeof data.turns === "number" && typeof data.max_turns === "number") {
    timing.push(finished ? `${data.turns}/${data.max_turns} turns used` :
      `${Math.max(0, data.max_turns - data.turns)}/${data.max_turns} turns left`);
  }
  if (timing.length) lines.push(timing.join(" · "));
  const checks: string[] = [];
  if (typeof data.last_check_seconds === "number") checks.push(`Last workflow update ${duration(data.last_check_seconds)} ago`);
  if (!finished && typeof data.next_check_seconds === "number") checks.push(`next check in ${duration(data.next_check_seconds)}`);
  if (checks.length) lines.push(checks.join(" · "));
  const hand = safeLabel(data.hand);
  const profile = safeLabel(data.profile);
  const model = safeLabel(data.model);
  const resources = [
    hand ? `Hand \`${hand}\` (${safeLabel(data.hand_state) ?? "registered"})` : "No worker attached",
    profile ? `profile \`${profile}\`` : "",
    model ? `model \`${model}\`` : "",
  ];
  lines.push(resources.filter(Boolean).join(" · "));
  if (profile && typeof data.starts_left === "number") {
    lines.push(`${data.starts_left} shared profile starts left today (UTC).`);
  }
  const warning = workflowWarning(data.attention);
  if (warning) lines.push(warning);
  if (!finished) {
    if (stopping) lines.push("Cancellation is unconfirmed. Check status again.");
    if (mention) lines.push(`Reply \`${mention} stop\` to request cancellation.`);
  }
  return lines.join("\n");
}
