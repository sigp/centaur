function escapeLabel(value: string): string {
  return value.replace(/\\/g, "\\\\").replace(/"/g, '\\"').replace(/\n/g, "\\n");
}

function labelKey(labels: Record<string, string>): string {
  const entries = Object.entries(labels).sort(([a], [b]) => a.localeCompare(b));
  return `{${entries.map(([k, v]) => `${k}="${escapeLabel(v)}"`).join(",")}}`;
}

const LATENCY_BUCKETS_SECS = [0.1, 0.25, 0.5, 1, 2.5, 5, 10, 30, 60, 120, 300];

interface HistogramState {
  counts: number[];
  sum: number;
  count: number;
}

export class MetricsRegistry {
  private readonly requests = new Map<string, number>();
  private readonly tokens = new Map<string, number>();
  private readonly costUsd = new Map<string, number>();
  private readonly budgetRefusals = new Map<string, number>();
  private readonly duration = new Map<string, HistogramState>();

  private inc(map: Map<string, number>, labels: Record<string, string>, delta = 1): void {
    const key = labelKey(labels);
    map.set(key, (map.get(key) ?? 0) + delta);
  }

  recordRequest(params: {
    team: string;
    model: string;
    provider: string;
    apiFormat: string;
    status: number;
    latencyMs: number;
    inputTokens: number;
    outputTokens: number;
    cacheReadTokens: number;
    costUsd: number;
    budgetRefused?: string | null;
  }): void {
    const base = {
      team: params.team,
      model: params.model,
      provider: params.provider,
      api_format: params.apiFormat,
    };
    this.inc(this.requests, { ...base, status: String(params.status) }, 1);
    if (params.inputTokens > 0) this.inc(this.tokens, { ...base, direction: "input" }, params.inputTokens);
    if (params.outputTokens > 0) this.inc(this.tokens, { ...base, direction: "output" }, params.outputTokens);
    if (params.cacheReadTokens > 0) this.inc(this.tokens, { ...base, direction: "cache_read" }, params.cacheReadTokens);
    if (params.costUsd > 0) this.inc(this.costUsd, base, params.costUsd);
    if (params.budgetRefused) {
      this.inc(this.budgetRefusals, { team: params.team, scope: params.budgetRefused }, 1);
    }

    const dKey = labelKey(base);
    let hist = this.duration.get(dKey);
    if (!hist) {
      hist = { counts: LATENCY_BUCKETS_SECS.map(() => 0), sum: 0, count: 0 };
      this.duration.set(dKey, hist);
    }
    const secs = Math.max(0, params.latencyMs / 1000);
    hist.sum += secs;
    hist.count += 1;
    for (let i = 0; i < LATENCY_BUCKETS_SECS.length; i++) {
      if (secs <= LATENCY_BUCKETS_SECS[i]!) hist.counts[i]! += 1;
    }
  }

  render(): string {
    const lines: string[] = [];

    lines.push("# HELP llm_gateway_requests_total Total LLM gateway requests processed.");
    lines.push("# TYPE llm_gateway_requests_total counter");
    for (const [k, v] of this.requests) lines.push(`llm_gateway_requests_total${k} ${v}`);

    lines.push("# HELP llm_gateway_tokens_total Total LLM tokens processed.");
    lines.push("# TYPE llm_gateway_tokens_total counter");
    for (const [k, v] of this.tokens) lines.push(`llm_gateway_tokens_total${k} ${v}`);

    lines.push("# HELP llm_gateway_cost_usd_total Cumulative LLM cost in USD.");
    lines.push("# TYPE llm_gateway_cost_usd_total counter");
    for (const [k, v] of this.costUsd) lines.push(`llm_gateway_cost_usd_total${k} ${v.toFixed(8)}`);

    lines.push("# HELP llm_gateway_budget_refusals_total Total requests refused due to USD budget limits.");
    lines.push("# TYPE llm_gateway_budget_refusals_total counter");
    for (const [k, v] of this.budgetRefusals) lines.push(`llm_gateway_budget_refusals_total${k} ${v}`);

    lines.push("# HELP llm_gateway_request_duration_seconds LLM upstream request duration in seconds.");
    lines.push("# TYPE llm_gateway_request_duration_seconds histogram");
    for (const [k, h] of this.duration) {
      const inner = k.slice(1, -1);
      for (let i = 0; i < LATENCY_BUCKETS_SECS.length; i++) {
        lines.push(`llm_gateway_request_duration_seconds_bucket{${inner},le="${LATENCY_BUCKETS_SECS[i]}"} ${h.counts[i]}`);
      }
      lines.push(`llm_gateway_request_duration_seconds_bucket{${inner},le="+Inf"} ${h.count}`);
      lines.push(`llm_gateway_request_duration_seconds_sum{${inner}} ${h.sum.toFixed(6)}`);
      lines.push(`llm_gateway_request_duration_seconds_count{${inner}} ${h.count}`);
    }

    return `${lines.join("\n")}\n`;
  }
}
