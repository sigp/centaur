export function renderAdminUiHtml(): string {
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>LLM Gateway · Sigma Prime</title>
<style>
  :root {
    --bg: #0b0e14;
    --panel: #121722;
    --panel-2: #171e2c;
    --border: #232c3d;
    --border-hi: #33415a;
    --text: #e6ecf5;
    --muted: #8a97ad;
    --accent: #60a5fa;
    --accent-dim: rgba(96, 165, 250, 0.14);
    --green: #34d399;
    --amber: #fbbf24;
    --red: #f87171;
    --purple: #a78bfa;
    --mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    --sans: -apple-system, BlinkMacSystemFont, "Inter", "Segoe UI", Roboto, sans-serif;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    background: var(--bg);
    color: var(--text);
    font-family: var(--sans);
    font-size: 14px;
    line-height: 1.45;
  }
  a { color: var(--accent); text-decoration: none; }
  button, input, select {
    font-family: inherit;
    font-size: 13px;
    color: var(--text);
  }
  .topbar {
    position: sticky;
    top: 0;
    z-index: 20;
    background: rgba(11, 14, 20, 0.92);
    backdrop-filter: blur(8px);
    border-bottom: 1px solid var(--border);
    padding: 12px 24px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    font-weight: 600;
    font-size: 15px;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--green);
    box-shadow: 0 0 8px rgba(52, 211, 153, 0.6);
  }
  .badge {
    display: inline-flex;
    align-items: center;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
    border: 1px solid var(--border-hi);
    background: var(--panel-2);
    color: var(--muted);
  }
  .badge.admin { color: var(--accent); border-color: rgba(96,165,250,0.4); background: var(--accent-dim); }
  .badge.ok { color: var(--green); border-color: rgba(52,211,153,0.35); background: rgba(52,211,153,0.1); }
  .badge.warn { color: var(--amber); border-color: rgba(251,191,36,0.35); background: rgba(251,191,36,0.1); }
  .badge.err { color: var(--red); border-color: rgba(248,113,113,0.35); background: rgba(248,113,113,0.1); }
  .nav {
    display: flex;
    gap: 4px;
    background: var(--panel);
    padding: 3px;
    border-radius: 8px;
    border: 1px solid var(--border);
  }
  .nav button {
    background: transparent;
    border: none;
    padding: 6px 14px;
    border-radius: 6px;
    cursor: pointer;
    color: var(--muted);
    font-weight: 500;
  }
  .nav button.active {
    background: var(--panel-2);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--border-hi);
  }
  .controls { display: flex; align-items: center; gap: 10px; }
  .btn {
    background: var(--panel-2);
    border: 1px solid var(--border-hi);
    border-radius: 6px;
    padding: 6px 12px;
    cursor: pointer;
    font-weight: 500;
  }
  .btn:hover:not(:disabled) { border-color: var(--accent); }
  .btn.primary { background: #2563eb; border-color: #3b82f6; color: #fff; }
  .btn.primary:hover:not(:disabled) { background: #1d4ed8; }
  .btn.danger { color: var(--red); border-color: rgba(248,113,113,0.4); }
  .btn.sm { padding: 4px 9px; font-size: 12px; }
  .btn:disabled { opacity: 0.45; cursor: not-allowed; }
  select, input[type="text"], input[type="number"] {
    background: var(--bg);
    border: 1px solid var(--border-hi);
    border-radius: 6px;
    padding: 6px 9px;
  }
  input[type="number"] { width: 105px; font-family: var(--mono); }
  input:disabled, select:disabled { opacity: 0.55; cursor: not-allowed; }
  .container { max-width: 1380px; margin: 0 auto; padding: 20px 24px 56px; }
  .grid-4 { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 14px; margin-bottom: 18px; }
  .grid-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; margin-bottom: 18px; }
  @media (max-width: 960px) { .grid-4 { grid-template-columns: repeat(2, 1fr); } .grid-2 { grid-template-columns: 1fr; } }
  .card {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 18px;
    margin-bottom: 16px;
  }
  .kpi-label { font-size: 12px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.04em; }
  .kpi-val { font-size: 26px; font-weight: 650; font-family: var(--mono); margin-top: 6px; }
  .kpi-sub { font-size: 12px; color: var(--muted); margin-top: 4px; }
  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 12px;
    flex-wrap: wrap;
  }
  .card-title { font-size: 14px; font-weight: 600; }
  table { width: 100%; border-collapse: collapse; }
  th, td {
    text-align: left;
    padding: 8px 10px;
    border-bottom: 1px solid var(--border);
    vertical-align: middle;
  }
  th { font-size: 11px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); font-weight: 600; }
  td.num, th.num { text-align: right; font-family: var(--mono); }
  tr.clickable { cursor: pointer; }
  tr.clickable:hover { background: rgba(96, 165, 250, 0.06); }
  .mono { font-family: var(--mono); font-size: 12.5px; }
  .muted { color: var(--muted); }
  .bar-track {
    width: 100%;
    height: 8px;
    background: var(--bg);
    border-radius: 999px;
    overflow: hidden;
    border: 1px solid var(--border);
  }
  .bar-fill { height: 100%; border-radius: 999px; transition: width 0.25s ease; }
  .bar-fill.green { background: var(--green); }
  .bar-fill.amber { background: var(--amber); }
  .bar-fill.red { background: var(--red); }
  .legend { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 10px; font-size: 12px; color: var(--muted); }
  .legend-item { display: inline-flex; align-items: center; gap: 6px; }
  .swatch { width: 10px; height: 10px; border-radius: 2px; }
  .team-card {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 18px;
    margin-bottom: 16px;
  }
  .team-fields {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
    align-items: flex-end;
    padding: 12px;
    background: var(--panel-2);
    border-radius: 8px;
    border: 1px solid var(--border);
    margin: 12px 0;
  }
  .field { display: flex; flex-direction: column; gap: 4px; }
  .field label { font-size: 11px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.03em; }
  .models-grid {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 8px;
  }
  .model-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 9px;
    border-radius: 6px;
    background: var(--bg);
    border: 1px solid var(--border-hi);
    font-size: 12px;
    font-family: var(--mono);
  }
  .filters { display: flex; flex-wrap: wrap; gap: 10px; margin-bottom: 14px; align-items: center; }
  .toast {
    position: fixed;
    right: 20px;
    bottom: 20px;
    background: var(--panel-2);
    border: 1px solid var(--border-hi);
    padding: 10px 14px;
    border-radius: 8px;
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.45);
    z-index: 50;
    font-size: 13px;
    display: none;
  }
  .toast.ok { border-color: var(--green); }
  .toast.err { border-color: var(--red); }
  .modal-bg {
    position: fixed;
    inset: 0;
    background: rgba(0,0,0,0.65);
    display: none;
    align-items: center;
    justify-content: center;
    z-index: 40;
    padding: 20px;
  }
  .modal {
    background: var(--panel);
    border: 1px solid var(--border-hi);
    border-radius: 10px;
    max-width: 820px;
    width: 100%;
    max-height: 85vh;
    overflow: auto;
    padding: 18px 20px;
  }
  pre {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 10px;
    overflow: auto;
    max-height: 280px;
    font-family: var(--mono);
    font-size: 12px;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .empty { text-align: center; padding: 28px; color: var(--muted); }
  .pill-toggle { display: inline-flex; border: 1px solid var(--border-hi); border-radius: 6px; overflow: hidden; }
  .pill-toggle button { border: none; background: transparent; padding: 4px 10px; cursor: pointer; color: var(--muted); font-size: 12px; }
  .pill-toggle button.active { background: var(--accent-dim); color: var(--accent); font-weight: 600; }
</style>
</head>
<body>
  <div class="topbar">
    <div class="brand">
      <span class="dot"></span>
      <span>LLM Gateway</span>
      <span id="env-badge" class="badge">...</span>
    </div>
    <div class="nav">
      <button data-tab="overview" class="active">Overview</button>
      <button data-tab="teams">Teams &amp; Limits</button>
      <button data-tab="calls">Calls &amp; Denials</button>
      <button data-tab="audit">Audit Log</button>
    </div>
    <div class="controls">
      <select id="days-select">
        <option value="7">Last 7d</option>
        <option value="14" selected>Last 14d</option>
        <option value="30">Last 30d</option>
      </select>
      <button id="refresh-btn" class="btn sm">Refresh</button>
      <span id="user-badge" class="badge">...</span>
    </div>
  </div>

  <div class="container">
    <div id="tab-overview"></div>
    <div id="tab-teams" style="display:none"></div>
    <div id="tab-calls" style="display:none"></div>
    <div id="tab-audit" style="display:none"></div>
  </div>

  <div id="modal-bg" class="modal-bg">
    <div class="modal">
      <div class="card-head">
        <span class="card-title" id="modal-title">Call Detail</span>
        <button id="modal-close" class="btn sm">Close</button>
      </div>
      <div id="modal-body"></div>
    </div>
  </div>

  <div id="toast" class="toast"></div>

<script>
(() => {
  const PALETTE = ['#60a5fa','#34d399','#a78bfa','#fbbf24','#f472b6','#38bdf8','#fb923c','#94a3b8'];
  const state = {
    me: null,
    tab: 'overview',
    days: 14,
    chartGroup: 'team',
    overview: null,
    teamsData: null,
    callsData: null,
    callsFilter: { team: '', provider: '', model: '', principal: '', status: 'all', offset: 0 },
    auditData: null,
  };

  function esc(v) {
    return String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;' }[c]));
  }
  function usd(n) {
    const v = Number(n || 0);
    if (v === 0) return '$0.00';
    if (v < 0.01) return '$' + v.toFixed(4);
    return '$' + v.toFixed(2);
  }
  function num(n) { return Number(n || 0).toLocaleString(); }
  function pct(part, total) { return total > 0 ? Math.min(100, (part / total) * 100) : 0; }
  function burnClass(p) { return p >= 90 ? 'red' : p >= 70 ? 'amber' : 'green'; }
  function toast(msg, kind = 'ok') {
    const el = document.getElementById('toast');
    el.textContent = msg;
    el.className = 'toast ' + kind;
    el.style.display = 'block';
    clearTimeout(el._t);
    el._t = setTimeout(() => { el.style.display = 'none'; }, 3500);
  }
  async function api(path, opts = {}) {
    const res = await fetch(path, {
      ...opts,
      headers: { 'content-type': 'application/json', ...(opts.headers || {}) },
    });
    const data = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(data.error || ('HTTP ' + res.status));
    return data;
  }

  function renderStackedChart(rows, days) {
    const dayKeys = [];
    const now = new Date();
    for (let i = days - 1; i >= 0; i--) {
      const d = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - i));
      dayKeys.push(d.toISOString().slice(0, 10));
    }
    const seriesTotals = new Map();
    const byDay = new Map();
    for (const r of rows) {
      seriesTotals.set(r.key, (seriesTotals.get(r.key) || 0) + r.costUsd);
      if (!byDay.has(r.day)) byDay.set(r.day, new Map());
      byDay.get(r.day).set(r.key, r.costUsd);
    }
    const series = [...seriesTotals.entries()].sort((a, b) => b[1] - a[1]).map(([k]) => k);
    const maxDay = Math.max(0.01, ...dayKeys.map((d) => {
      const m = byDay.get(d);
      if (!m) return 0;
      let s = 0; for (const v of m.values()) s += v; return s;
    }));
    const W = 900, H = 210, padL = 54, padR = 12, padT = 14, padB = 28;
    const plotW = W - padL - padR, plotH = H - padT - padB;
    const slot = plotW / dayKeys.length;
    const barW = Math.max(6, Math.min(34, slot * 0.68));
    let svg = '<svg viewBox="0 0 ' + W + ' ' + H + '" style="width:100%;height:auto;display:block">';
    for (let i = 0; i <= 4; i++) {
      const y = padT + (plotH * i) / 4;
      const val = maxDay * (1 - i / 4);
      svg += '<line x1="' + padL + '" y1="' + y + '" x2="' + (W - padR) + '" y2="' + y + '" stroke="#1e2738" stroke-width="1"/>';
      svg += '<text x="' + (padL - 8) + '" y="' + (y + 4) + '" text-anchor="end" fill="#8a97ad" font-size="10" font-family="monospace">' + esc(usd(val)) + '</text>';
    }
    dayKeys.forEach((day, idx) => {
      const x = padL + idx * slot + (slot - barW) / 2;
      const m = byDay.get(day);
      let acc = 0;
      if (m) {
        series.forEach((s, si) => {
          const v = m.get(s) || 0;
          if (v <= 0) return;
          const h = (v / maxDay) * plotH;
          const y = padT + plotH - acc - h;
          acc += h;
          const col = PALETTE[si % PALETTE.length];
          svg += '<rect x="' + x.toFixed(1) + '" y="' + y.toFixed(1) + '" width="' + barW.toFixed(1) + '" height="' + Math.max(1, h).toFixed(1) + '" rx="2" fill="' + col + '"><title>' + esc(day + ' · ' + s + ': ' + usd(v)) + '</title></rect>';
        });
      }
      const step = days > 20 ? 3 : days > 10 ? 2 : 1;
      if (idx % step === 0 || idx === dayKeys.length - 1) {
        svg += '<text x="' + (x + barW / 2).toFixed(1) + '" y="' + (H - 8) + '" text-anchor="middle" fill="#8a97ad" font-size="10" font-family="monospace">' + esc(day.slice(5)) + '</text>';
      }
    });
    svg += '</svg>';
    const legend = series.length
      ? '<div class="legend">' + series.map((s, si) => '<span class="legend-item"><span class="swatch" style="background:' + PALETTE[si % PALETTE.length] + '"></span>' + esc(s) + ' (' + usd(seriesTotals.get(s)) + ')</span>').join('') + '</div>'
      : '<div class="empty">No spend recorded in this window yet.</div>';
    return svg + legend;
  }

  function renderOverview() {
    const d = state.overview;
    const el = document.getElementById('tab-overview');
    if (!d) { el.innerHTML = '<div class="empty">Loading...</div>'; return; }
    const cacheRate = d.rangeInputTokens > 0 ? ((d.rangeCacheReadTokens / d.rangeInputTokens) * 100).toFixed(1) : '0.0';
    const chartRows = state.chartGroup === 'team' ? d.dailyByTeam : d.dailyByProvider;

    el.innerHTML = ''
      + '<div class="grid-4">'
      + '  <div class="card"><div class="kpi-label">Spend Today (UTC)</div><div class="kpi-val">' + usd(d.todayUsd) + '</div><div class="kpi-sub">Across all Centaur teams</div></div>'
      + '  <div class="card"><div class="kpi-label">Month-to-Date Spend</div><div class="kpi-val">' + usd(d.monthUsd) + '</div><div class="kpi-sub">Last ' + d.days + 'd: ' + usd(d.rangeUsd) + '</div></div>'
      + '  <div class="card"><div class="kpi-label">Calls (' + d.days + 'd)</div><div class="kpi-val">' + num(d.rangeCalls) + '</div><div class="kpi-sub">' + num(d.rangeDenied) + ' denied · ' + num(d.rangeErrors) + ' errors</div></div>'
      + '  <div class="card"><div class="kpi-label">Prompt Cache Hit</div><div class="kpi-val">' + cacheRate + '%</div><div class="kpi-sub">' + num(d.rangeCacheReadTokens) + ' cached / ' + num(d.rangeInputTokens) + ' in</div></div>'
      + '</div>'

      + '<div class="card">'
      + '  <div class="card-head">'
      + '    <span class="card-title">Daily Spend (Last ' + d.days + ' Days)</span>'
      + '    <div class="pill-toggle">'
      + '      <button id="grp-team" class="' + (state.chartGroup === 'team' ? 'active' : '') + '">By Team</button>'
      + '      <button id="grp-prov" class="' + (state.chartGroup === 'provider' ? 'active' : '') + '">By Provider</button>'
      + '    </div>'
      + '  </div>'
      + renderStackedChart(chartRows, d.days)
      + '</div>'

      + '<div class="card">'
      + '  <div class="card-head"><span class="card-title">Team Budget Burn</span><span class="muted" style="font-size:12px">Click "Teams &amp; Limits" to adjust caps</span></div>'
      + '  <table><thead><tr><th>Team</th><th>Status</th><th>Daily Burn</th><th class="num">Today / Cap</th><th>Monthly Burn</th><th class="num">MTD / Cap</th></tr></thead><tbody>'
      + d.teamBurn.map((t) => {
          const dp = pct(t.todayUsd, t.dailyBudgetUsd);
          const mp = pct(t.monthUsd, t.monthlyBudgetUsd);
          return '<tr>'
            + '<td class="mono" style="font-weight:600">' + esc(t.team) + '</td>'
            + '<td>' + (t.enabled ? '<span class="badge ok">Active</span>' : '<span class="badge err">Disabled</span>') + '</td>'
            + '<td style="width:18%"><div class="bar-track"><div class="bar-fill ' + burnClass(dp) + '" style="width:' + dp.toFixed(1) + '%"></div></div></td>'
            + '<td class="num">' + usd(t.todayUsd) + ' <span class="muted">/ ' + usd(t.dailyBudgetUsd) + '</span></td>'
            + '<td style="width:18%"><div class="bar-track"><div class="bar-fill ' + burnClass(mp) + '" style="width:' + mp.toFixed(1) + '%"></div></div></td>'
            + '<td class="num">' + usd(t.monthUsd) + ' <span class="muted">/ ' + usd(t.monthlyBudgetUsd) + '</span></td>'
            + '</tr>';
        }).join('')
      + '  </tbody></table>'
      + '</div>'

      + '<div class="grid-2">'
      + '  <div class="card">'
      + '    <div class="card-head"><span class="card-title">Spend by Provider (' + d.days + 'd)</span></div>'
      + (d.byProvider.length ? '<table><thead><tr><th>Provider</th><th class="num">Calls</th><th class="num">Errors</th><th class="num">Tokens (In/Out)</th><th class="num">Cost</th></tr></thead><tbody>'
          + d.byProvider.map((p) => '<tr><td class="mono">' + esc(p.provider) + '</td><td class="num">' + num(p.calls) + '</td><td class="num">' + num(p.errors) + '</td><td class="num">' + num(p.inputTokens) + ' / ' + num(p.outputTokens) + '</td><td class="num">' + usd(p.costUsd) + '</td></tr>').join('')
          + '</tbody></table>' : '<div class="empty">No calls yet</div>')
      + '  </div>'
      + '  <div class="card">'
      + '    <div class="card-head"><span class="card-title">Top Users (' + d.days + 'd)</span></div>'
      + (d.topUsers.length ? '<table><thead><tr><th>Team</th><th>Principal</th><th class="num">Calls</th><th class="num">Cost</th></tr></thead><tbody>'
          + d.topUsers.map((u) => '<tr><td class="mono">' + esc(u.team) + '</td><td class="mono">' + esc(u.principal) + '</td><td class="num">' + num(u.calls) + '</td><td class="num">' + usd(u.costUsd) + '</td></tr>').join('')
          + '</tbody></table>' : '<div class="empty">No calls yet</div>')
      + '  </div>'
      + '</div>'

      + '<div class="card">'
      + '  <div class="card-head"><span class="card-title">Spend by Model (' + d.days + 'd)</span></div>'
      + (d.byModel.length ? '<table><thead><tr><th>Model</th><th>Provider</th><th class="num">Calls</th><th class="num">Input</th><th class="num">Cached</th><th class="num">Output</th><th class="num">Cost</th></tr></thead><tbody>'
          + d.byModel.map((m) => '<tr><td class="mono">' + esc(m.model) + '</td><td class="mono muted">' + esc(m.provider) + '</td><td class="num">' + num(m.calls) + '</td><td class="num">' + num(m.inputTokens) + '</td><td class="num">' + num(m.cacheReadTokens) + '</td><td class="num">' + num(m.outputTokens) + '</td><td class="num">' + usd(m.costUsd) + '</td></tr>').join('')
          + '</tbody></table>' : '<div class="empty">No calls yet</div>')
      + '</div>';

    document.getElementById('grp-team').onclick = () => { state.chartGroup = 'team'; renderOverview(); };
    document.getElementById('grp-prov').onclick = () => { state.chartGroup = 'provider'; renderOverview(); };
  }

  function renderTeams() {
    const data = state.teamsData;
    const el = document.getElementById('tab-teams');
    if (!data) { el.innerHTML = '<div class="empty">Loading...</div>'; return; }
    const isAdmin = state.me?.role === 'admin';
    const dis = isAdmin ? '' : 'disabled';

    el.innerHTML = (!isAdmin ? '<div class="card"><span class="muted">You have read-only viewer access. Contact an admin to modify budgets or provider limits.</span></div>' : '')
      + data.teams.map((t) => {
          const allModelsChecked = t.allowedModels === null;
          const allowedSet = new Set(t.allowedModels || []);
          return '<div class="team-card" data-team="' + esc(t.team) + '">'
            + '<div class="card-head">'
            + '  <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">'
            + '    <span style="font-size:16px;font-weight:650" class="mono">' + esc(t.team) + '</span>'
            + (t.enabled ? '<span class="badge ok">Active</span>' : '<span class="badge err">Disabled</span>')
            + (t.requireZdr ? '<span class="badge">ZDR Locked</span>' : '')
            + '    <span class="muted mono" style="font-size:12px">Today ' + usd(t.spend.todayUsd) + ' · MTD ' + usd(t.spend.monthUsd) + ' (' + num(t.spend.monthCalls) + ' calls)</span>'
            + '  </div>'
            + '  <span class="muted" style="font-size:12px">Updated by ' + esc(t.updatedBy) + '</span>'
            + '</div>'

            + '<div class="team-fields">'
            + '  <div class="field"><label>Team Active</label><label style="display:flex;align-items:center;gap:6px;font-size:13px;color:var(--text);text-transform:none"><input type="checkbox" class="t-enabled" ' + (t.enabled ? 'checked' : '') + ' ' + dis + '/> Enabled</label></div>'
            + '  <div class="field"><label>Daily Cap ($)</label><input type="number" step="0.01" min="0" class="t-daily" value="' + esc(t.dailyBudgetUsd) + '" ' + dis + '/></div>'
            + '  <div class="field"><label>Monthly Cap ($)</label><input type="number" step="0.01" min="0" class="t-monthly" value="' + esc(t.monthlyBudgetUsd) + '" ' + dis + '/></div>'
            + '  <div class="field"><label>Per-User Daily ($)</label><input type="number" step="0.01" min="0" placeholder="none" class="t-udaily" value="' + (t.userDailyBudgetUsd ?? '') + '" ' + dis + '/></div>'
            + '  <div class="field"><label>Per-User Monthly ($)</label><input type="number" step="0.01" min="0" placeholder="none" class="t-umonthly" value="' + (t.userMonthlyBudgetUsd ?? '') + '" ' + dis + '/></div>'
            + (isAdmin ? '  <button class="btn primary save-team-btn">Save Team Policy</button>' : '')
            + '</div>'

            + '<div style="margin:10px 0 14px">'
            + '  <label style="font-size:12px;color:var(--muted);display:inline-flex;align-items:center;gap:6px">'
            + '    <input type="checkbox" class="t-all-models" ' + (allModelsChecked ? 'checked' : '') + ' ' + dis + '/> Allow all approved catalog models'
            + '  </label>'
            + '  <div class="models-grid t-models-box" style="' + (allModelsChecked ? 'display:none' : '') + '">'
            + data.models.map((m) => '<label class="model-chip"><input type="checkbox" class="t-model-cb" value="' + esc(m.alias) + '" ' + (allModelsChecked || allowedSet.has(m.alias) ? 'checked' : '') + ' ' + dis + '/>' + esc(m.alias) + '</label>').join('')
            + '  </div>'
            + '</div>'

            + '<div style="font-size:12px;font-weight:600;color:var(--muted);text-transform:uppercase;letter-spacing:0.04em;margin-bottom:6px">Per-Provider Limits</div>'
            + '<table><thead><tr><th>Provider</th><th class="num">Today / MTD</th><th>Enabled</th><th>Daily Cap ($)</th><th>Monthly Cap ($)</th><th>RPM Limit</th>' + (isAdmin ? '<th></th>' : '') + '</tr></thead><tbody>'
            + t.providerLimits.map((pl) => '<tr data-provider="' + esc(pl.provider) + '">'
                + '<td><div style="font-weight:500">' + esc(pl.providerName) + '</div><div class="mono muted" style="font-size:11px">' + esc(pl.provider) + '</div></td>'
                + '<td class="num">' + usd(pl.todayUsd) + ' <span class="muted">/ ' + usd(pl.monthUsd) + '</span></td>'
                + '<td><input type="checkbox" class="p-enabled" ' + (pl.enabled ? 'checked' : '') + ' ' + dis + '/></td>'
                + '<td><input type="number" step="0.01" min="0" placeholder="inherit" class="p-daily" value="' + (pl.dailyBudgetUsd ?? '') + '" ' + dis + '/></td>'
                + '<td><input type="number" step="0.01" min="0" placeholder="inherit" class="p-monthly" value="' + (pl.monthlyBudgetUsd ?? '') + '" ' + dis + '/></td>'
                + '<td><input type="number" step="1" min="1" placeholder="none" class="p-rpm" value="' + (pl.rpmLimit ?? '') + '" ' + dis + '/></td>'
                + (isAdmin ? '<td style="white-space:nowrap;text-align:right"><button class="btn primary sm save-prov-btn">Save</button> ' + (pl.configured ? '<button class="btn danger sm reset-prov-btn">Reset</button>' : '') + '</td>' : '')
                + '</tr>').join('')
            + '</tbody></table>'
            + '</div>';
        }).join('');

    el.querySelectorAll('.team-card').forEach((card) => {
      const team = card.getAttribute('data-team');
      const allCb = card.querySelector('.t-all-models');
      const box = card.querySelector('.t-models-box');
      allCb.onchange = () => { box.style.display = allCb.checked ? 'none' : 'flex'; };

      const saveTeamBtn = card.querySelector('.save-team-btn');
      if (saveTeamBtn) {
        saveTeamBtn.onclick = async () => {
          const optNum = (sel) => {
            const v = card.querySelector(sel).value.trim();
            return v === '' ? null : Number(v);
          };
          const payload = {
            enabled: card.querySelector('.t-enabled').checked,
            dailyBudgetUsd: Number(card.querySelector('.t-daily').value),
            monthlyBudgetUsd: Number(card.querySelector('.t-monthly').value),
            userDailyBudgetUsd: optNum('.t-udaily'),
            userMonthlyBudgetUsd: optNum('.t-umonthly'),
            allowedModels: allCb.checked ? null : [...card.querySelectorAll('.t-model-cb:checked')].map((c) => c.value),
          };
          try {
            saveTeamBtn.disabled = true;
            await api('/api/admin/teams/' + encodeURIComponent(team), { method: 'PUT', body: JSON.stringify(payload) });
            toast('Saved policy for ' + team);
            await loadAll();
          } catch (err) {
            toast(err.message, 'err');
          } finally {
            saveTeamBtn.disabled = false;
          }
        };
      }

      card.querySelectorAll('tr[data-provider]').forEach((row) => {
        const provider = row.getAttribute('data-provider');
        const saveBtn = row.querySelector('.save-prov-btn');
        if (saveBtn) {
          saveBtn.onclick = async () => {
            const optNum = (sel) => {
              const v = row.querySelector(sel).value.trim();
              return v === '' ? null : Number(v);
            };
            const payload = {
              enabled: row.querySelector('.p-enabled').checked,
              dailyBudgetUsd: optNum('.p-daily'),
              monthlyBudgetUsd: optNum('.p-monthly'),
              rpmLimit: optNum('.p-rpm'),
            };
            try {
              saveBtn.disabled = true;
              await api('/api/admin/teams/' + encodeURIComponent(team) + '/providers/' + encodeURIComponent(provider), {
                method: 'PUT',
                body: JSON.stringify(payload),
              });
              toast('Saved ' + provider + ' limit for ' + team);
              await loadAll();
            } catch (err) {
              toast(err.message, 'err');
            } finally {
              saveBtn.disabled = false;
            }
          };
        }
        const resetBtn = row.querySelector('.reset-prov-btn');
        if (resetBtn) {
          resetBtn.onclick = async () => {
            try {
              resetBtn.disabled = true;
              await api('/api/admin/teams/' + encodeURIComponent(team) + '/providers/' + encodeURIComponent(provider), {
                method: 'DELETE',
              });
              toast('Reset ' + provider + ' limit for ' + team);
              await loadAll();
            } catch (err) {
              toast(err.message, 'err');
            }
          };
        }
      });
    });
  }

  async function openCallModal(id, bodies = false) {
    try {
      const d = await api('/api/admin/calls/' + encodeURIComponent(id) + (bodies ? '?bodies=1' : ''));
      document.getElementById('modal-title').textContent = 'Call ' + d.id;
      const isAdmin = state.me?.role === 'admin';
      document.getElementById('modal-body').innerHTML = ''
        + '<table><tbody>'
        + '<tr><th>Timestamp</th><td class="mono">' + esc(d.createdAt) + '</td><th>Status</th><td class="mono">' + esc(d.httpStatus) + (d.deniedReason ? ' (' + esc(d.deniedReason) + ')' : '') + '</td></tr>'
        + '<tr><th>Team</th><td class="mono">' + esc(d.team) + '</td><th>Principal</th><td class="mono">' + esc(d.principal) + '</td></tr>'
        + '<tr><th>Provider</th><td class="mono">' + esc(d.provider) + '</td><th>Model</th><td class="mono">' + esc(d.modelAlias || d.requestedModel) + ' → ' + esc(d.upstreamModel || '-') + '</td></tr>'
        + '<tr><th>Endpoint</th><td class="mono">' + esc(d.endpoint) + ' (' + esc(d.apiFormat) + ')</td><th>Latency</th><td class="mono">' + num(d.latencyMs) + ' ms</td></tr>'
        + '<tr><th>Tokens</th><td class="mono">in=' + num(d.inputTokens) + ' out=' + num(d.outputTokens) + ' cache=' + num(d.cacheReadTokens) + '</td><th>Cost</th><td class="mono">' + usd(d.costUsd) + '</td></tr>'
        + '</tbody></table>'
        + (d.error ? '<div style="margin-top:12px"><div class="kpi-label">Error</div><pre>' + esc(d.error) + '</pre></div>' : '')
        + (isAdmin && !bodies ? '<div style="margin-top:12px"><button id="load-bodies-btn" class="btn sm">Inspect Scrubbed Request/Response Bodies (Admin)</button></div>' : '')
        + (bodies ? '<div style="margin-top:12px"><div class="kpi-label">Scrubbed Request</div><pre>' + esc(JSON.stringify(d.requestJson, null, 2)) + '</pre><div class="kpi-label" style="margin-top:10px">Scrubbed Response</div><pre>' + esc(JSON.stringify(d.responseJson, null, 2)) + '</pre></div>' : '');
      document.getElementById('modal-bg').style.display = 'flex';
      const btn = document.getElementById('load-bodies-btn');
      if (btn) btn.onclick = () => openCallModal(id, true);
    } catch (err) {
      toast(err.message, 'err');
    }
  }

  function renderCalls() {
    const el = document.getElementById('tab-calls');
    const data = state.callsData;
    const teams = state.teamsData?.teams?.map((t) => t.team) || [];
    const providers = state.teamsData?.providers?.map((p) => p.id) || [];
    const f = state.callsFilter;

    el.innerHTML = '<div class="card">'
      + '<div class="filters">'
      + '  <select id="f-team"><option value="">All teams</option>' + teams.map((t) => '<option value="' + esc(t) + '" ' + (f.team === t ? 'selected' : '') + '>' + esc(t) + '</option>').join('') + '</select>'
      + '  <select id="f-prov"><option value="">All providers</option>' + providers.map((p) => '<option value="' + esc(p) + '" ' + (f.provider === p ? 'selected' : '') + '>' + esc(p) + '</option>').join('') + '</select>'
      + '  <select id="f-status">'
      + '    <option value="all" ' + (f.status === 'all' ? 'selected' : '') + '>All statuses</option>'
      + '    <option value="ok" ' + (f.status === 'ok' ? 'selected' : '') + '>2xx OK</option>'
      + '    <option value="denied" ' + (f.status === 'denied' ? 'selected' : '') + '>Policy/Budget Denied</option>'
      + '    <option value="error" ' + (f.status === 'error' ? 'selected' : '') + '>All Errors (4xx/5xx)</option>'
      + '  </select>'
      + '  <input id="f-user" type="text" placeholder="Filter user / principal..." value="' + esc(f.principal) + '"/>'
      + '  <button id="f-apply" class="btn primary sm">Filter</button>'
      + (data ? '<span class="muted" style="margin-left:auto;font-size:12px">' + num(data.total) + ' matching calls</span>' : '')
      + '</div>'
      + (!data ? '<div class="empty">Loading...</div>' : data.items.length === 0 ? '<div class="empty">No matching calls.</div>'
        : '<table><thead><tr><th>Time (UTC)</th><th>Team</th><th>User</th><th>Provider</th><th>Model</th><th>Status</th><th class="num">Tokens (In/Cache/Out)</th><th class="num">Cost</th><th class="num">Latency</th><th>Reason</th></tr></thead><tbody>'
          + data.items.map((c) => {
              const cls = c.httpStatus >= 500 ? 'err' : c.httpStatus >= 400 ? 'warn' : 'ok';
              return '<tr class="clickable" data-call="' + esc(c.id) + '">'
                + '<td class="mono muted">' + esc(c.createdAt.replace('T', ' ').slice(0, 19)) + '</td>'
                + '<td class="mono">' + esc(c.team) + '</td>'
                + '<td class="mono">' + esc(c.principal) + '</td>'
                + '<td class="mono muted">' + esc(c.provider || '-') + '</td>'
                + '<td class="mono">' + esc(c.modelAlias || c.requestedModel) + '</td>'
                + '<td><span class="badge ' + cls + '">' + esc(c.httpStatus) + '</span></td>'
                + '<td class="num">' + num(c.inputTokens) + ' / ' + num(c.cacheReadTokens) + ' / ' + num(c.outputTokens) + '</td>'
                + '<td class="num">' + usd(c.costUsd) + '</td>'
                + '<td class="num">' + num(c.latencyMs) + 'ms</td>'
                + '<td class="mono muted" style="max-width:200px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">' + esc(c.deniedReason || c.error || '') + '</td>'
                + '</tr>';
            }).join('')
          + '</tbody></table>'
          + '<div style="display:flex;justify-content:space-between;align-items:center;margin-top:12px">'
          + '  <button id="p-prev" class="btn sm" ' + (f.offset <= 0 ? 'disabled' : '') + '>Previous</button>'
          + '  <span class="muted mono" style="font-size:12px">' + (f.offset + 1) + '–' + Math.min(data.total, f.offset + data.items.length) + ' of ' + data.total + '</span>'
          + '  <button id="p-next" class="btn sm" ' + (f.offset + data.items.length >= data.total ? 'disabled' : '') + '>Next</button>'
          + '</div>')
      + '</div>';

    const applyFilters = () => {
      state.callsFilter.team = document.getElementById('f-team').value;
      state.callsFilter.provider = document.getElementById('f-prov').value;
      state.callsFilter.status = document.getElementById('f-status').value;
      state.callsFilter.principal = document.getElementById('f-user').value.trim();
      state.callsFilter.offset = 0;
      loadCalls();
    };
    document.getElementById('f-apply').onclick = applyFilters;
    document.getElementById('f-user').onkeydown = (e) => { if (e.key === 'Enter') applyFilters(); };
    el.querySelectorAll('tr[data-call]').forEach((r) => {
      r.onclick = () => openCallModal(r.getAttribute('data-call'), false);
    });
    const prev = document.getElementById('p-prev');
    const next = document.getElementById('p-next');
    if (prev) prev.onclick = () => { state.callsFilter.offset = Math.max(0, state.callsFilter.offset - 50); loadCalls(); };
    if (next) next.onclick = () => { state.callsFilter.offset += 50; loadCalls(); };
  }

  function renderAudit() {
    const el = document.getElementById('tab-audit');
    const items = state.auditData?.items;
    if (!items) { el.innerHTML = '<div class="empty">Loading...</div>'; return; }
    el.innerHTML = '<div class="card">'
      + '<div class="card-head"><span class="card-title">Policy Change Audit Log</span><span class="muted" style="font-size:12px">Latest 100 edits</span></div>'
      + (items.length === 0 ? '<div class="empty">No policy changes recorded yet.</div>'
        : '<table><thead><tr><th>Time (UTC)</th><th>Actor</th><th>Team</th><th>Provider</th><th>Action</th><th>New Value</th></tr></thead><tbody>'
          + items.map((a) => '<tr>'
              + '<td class="mono muted">' + esc(a.createdAt.replace('T', ' ').slice(0, 19)) + '</td>'
              + '<td class="mono">' + esc(a.actorEmail) + '</td>'
              + '<td class="mono">' + esc(a.team) + '</td>'
              + '<td class="mono muted">' + esc(a.provider || 'all') + '</td>'
              + '<td><span class="badge">' + esc(a.action) + '</span></td>'
              + '<td class="mono muted" style="font-size:11.5px;max-width:420px;overflow:hidden;text-overflow:ellipsis">' + esc(JSON.stringify(a.afterJson)) + '</td>'
              + '</tr>').join('')
          + '</tbody></table>')
      + '</div>';
  }

  async function loadCalls() {
    const f = state.callsFilter;
    const qs = new URLSearchParams({ limit: '50', offset: String(f.offset), status: f.status });
    if (f.team) qs.set('team', f.team);
    if (f.provider) qs.set('provider', f.provider);
    if (f.principal) qs.set('principal', f.principal);
    state.callsData = await api('/api/admin/calls?' + qs.toString());
    renderCalls();
  }

  async function loadAll() {
    try {
      const [me, overview, teamsData, auditData] = await Promise.all([
        api('/api/admin/me'),
        api('/api/admin/overview?days=' + state.days),
        api('/api/admin/teams'),
        api('/api/admin/audit?limit=100'),
      ]);
      state.me = me;
      state.overview = overview;
      state.teamsData = teamsData;
      state.auditData = auditData;
      document.getElementById('env-badge').textContent = me.environment || 'production';
      const ub = document.getElementById('user-badge');
      ub.textContent = (me.githubLogin || me.email) + ' · ' + me.role;
      ub.className = 'badge ' + (me.role === 'admin' ? 'admin' : '');
      renderOverview();
      renderTeams();
      renderAudit();
      if (state.tab === 'calls') await loadCalls();
    } catch (err) {
      toast(err.message, 'err');
    }
  }

  document.querySelectorAll('.nav button').forEach((btn) => {
    btn.onclick = () => {
      state.tab = btn.getAttribute('data-tab');
      document.querySelectorAll('.nav button').forEach((b) => b.classList.toggle('active', b === btn));
      ['overview', 'teams', 'calls', 'audit'].forEach((t) => {
        document.getElementById('tab-' + t).style.display = t === state.tab ? 'block' : 'none';
      });
      if (state.tab === 'calls' && !state.callsData) loadCalls();
    };
  });
  document.getElementById('days-select').onchange = (e) => { state.days = Number(e.target.value); loadAll(); };
  document.getElementById('refresh-btn').onclick = () => loadAll();
  document.getElementById('modal-close').onclick = () => { document.getElementById('modal-bg').style.display = 'none'; };
  document.getElementById('modal-bg').onclick = (e) => { if (e.target.id === 'modal-bg') e.target.style.display = 'none'; };

  loadAll();
})();
</script>
</body>
</html>`;
}
