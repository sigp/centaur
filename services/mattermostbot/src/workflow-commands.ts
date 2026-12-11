import type { MattermostbotOptions } from "./types";

export function parseWorkflowCommands(raw?: string): MattermostbotOptions["workflowCommands"] {
  if (!raw) return [];
  const rules = JSON.parse(raw);
  if (!Array.isArray(rules) || !rules.every(rule =>
    typeof rule?.channel === "string" && /^[a-z0-9]+$/.test(rule.channel) &&
    typeof rule.command === "string" && /^[a-z][a-z0-9_-]*$/.test(rule.command) &&
    typeof rule.workflow === "string" && /^[a-z][a-z0-9_-]*$/.test(rule.workflow)
  )) throw new Error("Invalid MATTERMOSTBOT_WORKFLOW_COMMANDS");
  return rules;
}

export function parseWorkflowMention(text: string, bot: string) {
  const match = /^@([a-z0-9._-]+)\s+!([a-z][a-z0-9_-]*)(?:\s+([\s\S]*))?$/i.exec(text.trim());
  if (!match || match[1]?.toLowerCase() !== bot.replace(/^@/, "").toLowerCase()) return;
  return { command: match[2]!.toLowerCase(), goal: match[3]?.trim() ?? "" };
}
