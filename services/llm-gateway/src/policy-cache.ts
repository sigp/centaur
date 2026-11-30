import type { TeamTokenPolicy } from "./auth";
import type { EffectiveTeamPolicy, LlmStore } from "./db";

export class PolicyCache {
  private expiresAt = 0;
  private cached: Map<string, EffectiveTeamPolicy> | null = null;
  private inflight: Promise<Map<string, EffectiveTeamPolicy>> | null = null;

  constructor(
    private readonly store: LlmStore,
    private readonly defaults: TeamTokenPolicy[],
    private readonly ttlMs = 5_000,
  ) {}

  invalidate(): void {
    this.expiresAt = 0;
    this.cached = null;
  }

  async getAll(): Promise<Map<string, EffectiveTeamPolicy>> {
    const now = Date.now();
    if (this.cached && now < this.expiresAt) return this.cached;
    if (this.inflight) return this.inflight;
    this.inflight = this.store
      .getEffectiveTeamPolicies(this.defaults)
      .then((policies) => {
        this.cached = policies;
        this.expiresAt = Date.now() + this.ttlMs;
        return policies;
      })
      .finally(() => {
        this.inflight = null;
      });
    return this.inflight;
  }

  async getForTeam(team: string): Promise<EffectiveTeamPolicy | null> {
    const all = await this.getAll();
    return all.get(team) ?? null;
  }
}
