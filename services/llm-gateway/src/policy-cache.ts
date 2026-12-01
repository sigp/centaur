import type { TeamTokenPolicy } from "./auth";
import type { EffectiveTeamPolicy, GatewaySettingsDefaults, GatewaySettingsRecord, LlmStore } from "./db";

const DEFAULT_SETTINGS: GatewaySettingsDefaults = {
  globalDailyBudgetUsd: null,
  globalMonthlyBudgetUsd: null,
  adminEmails: [],
  adminGithubTeams: ["devops", "devops-leads", "sigp-devops", "executive-directors"],
  allowOrgViewers: true,
};

export class PolicyCache {
  private expiresAt = 0;
  private cached: Map<string, EffectiveTeamPolicy> | null = null;
  private inflight: Promise<Map<string, EffectiveTeamPolicy>> | null = null;

  private settingsExpiresAt = 0;
  private cachedSettings: GatewaySettingsRecord | null = null;
  private inflightSettings: Promise<GatewaySettingsRecord> | null = null;

  constructor(
    private readonly store: LlmStore,
    private readonly defaults: TeamTokenPolicy[],
    private readonly ttlMs = 5_000,
    private readonly settingsDefaults: GatewaySettingsDefaults = DEFAULT_SETTINGS,
  ) {}

  invalidate(): void {
    this.expiresAt = 0;
    this.cached = null;
    this.settingsExpiresAt = 0;
    this.cachedSettings = null;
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

  async getSettings(): Promise<GatewaySettingsRecord> {
    const now = Date.now();
    if (this.cachedSettings && now < this.settingsExpiresAt) return this.cachedSettings;
    if (this.inflightSettings) return this.inflightSettings;
    this.inflightSettings = this.store
      .getGatewaySettings(this.settingsDefaults)
      .then((settings) => {
        this.cachedSettings = settings;
        this.settingsExpiresAt = Date.now() + this.ttlMs;
        return settings;
      })
      .finally(() => {
        this.inflightSettings = null;
      });
    return this.inflightSettings;
  }
}
