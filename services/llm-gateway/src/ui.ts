export function renderAdminUiHtml(): string {
  return `<!DOCTYPE html>
<html lang="en" data-product="sigma-prime" data-theme="dark">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>LLM Gateway · Sigma Prime</title>
<script>
  try {
    var saved = localStorage.getItem('sp-theme');
    if (saved === 'light' || saved === 'dark') {
      document.documentElement.setAttribute('data-theme', saved);
    }
  } catch (e) {}
</script>
<style>
  /* General Sans by Indian Type Foundry, distributed under the Fontshare licence (https://fontshare.com/terms). */
  @font-face { font-family: 'General Sans'; font-weight: 200; font-style: normal; font-display: swap; src: url('/assets/fonts/GeneralSans-Extralight.woff2') format('woff2'); }
  @font-face { font-family: 'General Sans'; font-weight: 400; font-style: normal; font-display: swap; src: url('/assets/fonts/GeneralSans-Regular.woff2') format('woff2'); }
  @font-face { font-family: 'General Sans'; font-weight: 500; font-style: normal; font-display: swap; src: url('/assets/fonts/GeneralSans-Medium.woff2') format('woff2'); }
  @font-face { font-family: 'General Sans'; font-weight: 700; font-style: normal; font-display: swap; src: url('/assets/fonts/GeneralSans-Bold.woff2') format('woff2'); }

  /* @sigp/design-tokens@1.1.1 — sigma-prime monochrome foundation */
  :root {
    --sp-font-sans: 'General Sans', -apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif;
    --sp-font-mono: ui-monospace, 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace;
    --sp-text-xs: 12px;
    --sp-text-sm: 13px;
    --sp-text-md: 14px;
    --sp-text-base: 16px;
    --sp-text-lg: 18px;
    --sp-text-xl: 20px;
    --sp-text-3xl: 26px;
    --sp-leading-tight: 1;
    --sp-leading-snug: 1.3;
    --sp-leading-normal: 1.45;
    --sp-tracking-tight: -0.02em;
    --sp-tracking-caps: 0.05em;
    --sp-weight-regular: 400;
    --sp-weight-medium: 500;
    --sp-weight-bold: 700;
    --sp-space-1: 4px;
    --sp-space-2: 8px;
    --sp-space-3: 12px;
    --sp-space-4: 16px;
    --sp-space-5: 20px;
    --sp-space-6: 24px;
    --sp-radius-xs: 2px;
    --sp-radius-sm: 3px;
    --sp-radius-md: 4px;
    --sp-radius-xl: 6px;
    --sp-control-sm: 30px;
    --sp-control-md: 36px;
    --sp-header: 60px;
    --sp-content-xl: 1440px;
    --sp-duration-fast: 150ms;
    --sp-ease: cubic-bezier(.2, .7, .2, 1);
  }
  :root, [data-theme="dark"] {
    --sp-page: #0c0c0c;
    --sp-canvas: #080808;
    --sp-surface: #161616;
    --sp-surface-raised: #202020;
    --sp-surface-overlay: #292929;
    --sp-surface-input: #080808;
    --sp-surface-inset: #080808;
    --sp-surface-hover: #292929;
    --sp-surface-selected: rgba(255, 255, 255, 0.1);
    --sp-text: #ededed;
    --sp-text-secondary: #c4c4c4;
    --sp-text-muted: #a3a3a3;
    --sp-text-disabled: #737373;
    --sp-border: #333333;
    --sp-border-strong: #737373;
    --sp-border-interactive: #a3a3a3;
    --sp-accent: #ffffff;
    --sp-accent-hover: #e5e5e5;
    --sp-accent-tint: rgba(255, 255, 255, 0.12);
    --sp-accent-border: rgba(255, 255, 255, 0.45);
    --sp-on-accent: #000000;
    --sp-focus: #ffffff;
    --sp-brand-ink: #ffffff;
    --sp-chart-grid: #333333;
    --sp-chart-axis: #a3a3a3;
    --sp-shadow-2: 0 6px 20px rgba(0,0,0,.55);
    --sp-shadow-3: 0 18px 48px rgba(0,0,0,.65);
    --sp-success: #61cb7c;
    --sp-success-tint: rgba(97, 203, 124, 0.14);
    --sp-success-border: rgba(97, 203, 124, 0.45);
    --sp-warning: #f0b135;
    --sp-warning-tint: rgba(240, 177, 53, 0.14);
    --sp-warning-border: rgba(240, 177, 53, 0.45);
    --sp-danger: #fa6863;
    --sp-danger-tint: rgba(250, 104, 99, 0.14);
    --sp-danger-border: rgba(250, 104, 99, 0.45);
    --sp-info: #8faed0;
    --sp-info-tint: rgba(143, 174, 208, 0.14);
    --sp-info-border: rgba(143, 174, 208, 0.45);
    --sp-series-1: #3b9eff;
    --sp-series-2: #f79133;
    --sp-series-3: #00d4aa;
    --sp-series-4: #deba42;
    --sp-series-5: #cd52ad;
    --sp-series-6: #61cb7c;
    --sp-series-7: #c2bdfc;
    --sp-series-8: #fa6863;
  }
  [data-theme="light"] {
    --sp-page: #fafafa;
    --sp-canvas: #eeeeee;
    --sp-surface: #ffffff;
    --sp-surface-raised: #f5f5f5;
    --sp-surface-overlay: #f5f5f5;
    --sp-surface-input: #f5f5f5;
    --sp-surface-inset: #eeeeee;
    --sp-surface-hover: #e5e5e5;
    --sp-surface-selected: rgba(0, 0, 0, 0.06);
    --sp-text: #1a1a1a;
    --sp-text-secondary: #525252;
    --sp-text-muted: #666666;
    --sp-text-disabled: #a3a3a3;
    --sp-border: #d4d4d4;
    --sp-border-strong: #737373;
    --sp-border-interactive: #737373;
    --sp-accent: #000000;
    --sp-accent-hover: #333333;
    --sp-accent-tint: rgba(0, 0, 0, 0.08);
    --sp-accent-border: rgba(0, 0, 0, 0.45);
    --sp-on-accent: #ffffff;
    --sp-focus: #000000;
    --sp-brand-ink: #000000;
    --sp-chart-grid: #d4d4d4;
    --sp-chart-axis: #737373;
    --sp-shadow-2: 0 3px 6px rgba(0,0,0,.12), 0 3px 6px rgba(0,0,0,.16);
    --sp-shadow-3: 0 10px 20px rgba(0,0,0,.16), 0 6px 6px rgba(0,0,0,.18);
    --sp-success: #007f35;
    --sp-success-tint: rgba(0, 127, 53, 0.1);
    --sp-success-border: rgba(0, 127, 53, 0.45);
    --sp-warning: #986200;
    --sp-warning-tint: rgba(152, 98, 0, 0.1);
    --sp-warning-border: rgba(152, 98, 0, 0.45);
    --sp-danger: #cc272e;
    --sp-danger-tint: rgba(204, 39, 46, 0.1);
    --sp-danger-border: rgba(204, 39, 46, 0.45);
    --sp-info: #516f8e;
    --sp-info-tint: rgba(81, 111, 142, 0.1);
    --sp-info-border: rgba(81, 111, 142, 0.45);
    --sp-series-1: #0e6fcf;
    --sp-series-2: #c46200;
    --sp-series-3: #00838f;
    --sp-series-4: #8a6d00;
    --sp-series-5: #a83fb8;
    --sp-series-6: #05893e;
    --sp-series-7: #5a3ecb;
    --sp-series-8: #cc272e;
  }

  * { box-sizing: border-box; }
  html, body {
    margin: 0;
    background: var(--sp-page);
    color: var(--sp-text);
    font-family: var(--sp-font-sans);
    font-size: var(--sp-text-md);
    line-height: var(--sp-leading-normal);
    -webkit-font-smoothing: antialiased;
  }
  a { color: var(--sp-text); text-decoration: underline; text-underline-offset: 2px; }
  button, input, select {
    font-family: inherit;
    font-size: var(--sp-text-sm);
    color: var(--sp-text);
  }
  :focus-visible {
    outline: 2px solid var(--sp-focus);
    outline-offset: 2px;
  }

  /* Suite header chrome (60px height, monochrome brand mark) */
  .topbar {
    position: sticky;
    top: 0;
    z-index: 20;
    min-height: var(--sp-header);
    background: var(--sp-canvas);
    border-bottom: 1px solid var(--sp-border);
    padding: 10px var(--sp-space-6);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-space-4);
    flex-wrap: wrap;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    font-weight: var(--sp-weight-medium);
    font-size: 15px;
    letter-spacing: var(--sp-tracking-tight);
  }
  .brand-mark {
    width: 22px;
    height: 20px;
    color: var(--sp-brand-ink);
    flex-shrink: 0;
  }
  .brand-sep { color: var(--sp-border-strong); font-weight: 400; }

  .badge {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 7px;
    border-radius: var(--sp-radius-sm);
    font-size: 11px;
    font-weight: var(--sp-weight-medium);
    letter-spacing: 0.02em;
    border: 1px solid var(--sp-border);
    background: var(--sp-surface-raised);
    color: var(--sp-text-secondary);
    text-transform: uppercase;
  }
  .badge.admin { color: var(--sp-text); border-color: var(--sp-accent-border); background: var(--sp-accent-tint); }
  .badge.ok { color: var(--sp-success); border-color: var(--sp-success-border); background: var(--sp-success-tint); }
  .badge.warn { color: var(--sp-warning); border-color: var(--sp-warning-border); background: var(--sp-warning-tint); }
  .badge.err { color: var(--sp-danger); border-color: var(--sp-danger-border); background: var(--sp-danger-tint); }

  .nav {
    display: flex;
    gap: 2px;
    background: var(--sp-surface);
    padding: 3px;
    border-radius: var(--sp-radius-md);
    border: 1px solid var(--sp-border);
  }
  .nav button {
    background: transparent;
    border: 1px solid transparent;
    padding: 5px 12px;
    border-radius: var(--sp-radius-sm);
    cursor: pointer;
    color: var(--sp-text-muted);
    font-weight: var(--sp-weight-medium);
    transition: background var(--sp-duration-fast) var(--sp-ease), color var(--sp-duration-fast) var(--sp-ease);
  }
  .nav button:hover { color: var(--sp-text); }
  .nav button.active {
    background: var(--sp-surface-raised);
    color: var(--sp-text);
    border-color: var(--sp-border);
  }

  .controls { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }

  /* Buttons (@sigp/ui sharp 4px corners, high-contrast monochrome primary) */
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: var(--sp-control-md);
    padding: 0 12px;
    background: var(--sp-surface-raised);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-md);
    cursor: pointer;
    font-weight: var(--sp-weight-medium);
    transition: background var(--sp-duration-fast) var(--sp-ease), border-color var(--sp-duration-fast) var(--sp-ease);
  }
  .btn:hover:not(:disabled) { background: var(--sp-surface-hover); border-color: var(--sp-border-interactive); }
  .btn.primary { background: var(--sp-accent); border-color: var(--sp-accent); color: var(--sp-on-accent); }
  .btn.primary:hover:not(:disabled) { background: var(--sp-accent-hover); border-color: var(--sp-accent-hover); }
  .btn.danger { color: var(--sp-danger); border-color: var(--sp-danger-border); background: var(--sp-danger-tint); }
  .btn.danger:hover:not(:disabled) { border-color: var(--sp-danger); }
  .btn.sm { height: var(--sp-control-sm); padding: 0 10px; font-size: var(--sp-text-xs); }
  .btn:disabled { opacity: 0.45; cursor: not-allowed; }

  select, input[type="text"], input[type="number"] {
    height: var(--sp-control-sm);
    background: var(--sp-surface-input);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-md);
    padding: 0 9px;
  }
  select:hover:not(:disabled), input:hover:not(:disabled) { border-color: var(--sp-border-interactive); }
  input[type="number"] { width: 108px; font-family: var(--sp-font-mono); }
  input:disabled, select:disabled { opacity: 0.5; cursor: not-allowed; }
  input[type="checkbox"] { accent-color: var(--sp-accent); width: 14px; height: 14px; cursor: pointer; }

  .container { max-width: var(--sp-content-xl); margin: 0 auto; padding: var(--sp-space-6) var(--sp-space-6) 56px; }
  .grid-4 { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: var(--sp-space-4); margin-bottom: var(--sp-space-4); }
  .grid-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--sp-space-4); margin-bottom: var(--sp-space-4); }
  @media (max-width: 960px) { .grid-4 { grid-template-columns: repeat(2, 1fr); } .grid-2 { grid-template-columns: 1fr; } }

  .card {
    background: var(--sp-surface);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-md);
    padding: var(--sp-space-4) var(--sp-space-5);
    margin-bottom: var(--sp-space-4);
  }
  .kpi-label {
    font-size: 11px;
    color: var(--sp-text-muted);
    text-transform: uppercase;
    letter-spacing: var(--sp-tracking-caps);
    font-weight: var(--sp-weight-medium);
  }
  .kpi-val {
    font-size: var(--sp-text-3xl);
    font-weight: var(--sp-weight-medium);
    letter-spacing: var(--sp-tracking-tight);
    font-family: var(--sp-font-mono);
    margin-top: 6px;
  }
  .kpi-sub { font-size: var(--sp-text-xs); color: var(--sp-text-muted); margin-top: 4px; }
  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: var(--sp-space-3);
    flex-wrap: wrap;
  }
  .card-title { font-size: var(--sp-text-md); font-weight: var(--sp-weight-medium); letter-spacing: var(--sp-tracking-tight); }

  table { width: 100%; border-collapse: collapse; }
  th, td {
    text-align: left;
    padding: 9px 10px;
    border-bottom: 1px solid var(--sp-border);
    vertical-align: middle;
  }
  th {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: var(--sp-tracking-caps);
    color: var(--sp-text-muted);
    font-weight: var(--sp-weight-medium);
  }
  tr:last-child td { border-bottom: none; }
  td.num, th.num { text-align: right; font-family: var(--sp-font-mono); }
  tr.clickable { cursor: pointer; }
  tr.clickable:hover { background: var(--sp-surface-selected); }
  .mono { font-family: var(--sp-font-mono); font-size: 12.5px; }
  .muted { color: var(--sp-text-muted); }

  .bar-track {
    width: 100%;
    height: 6px;
    background: var(--sp-surface-inset);
    border-radius: var(--sp-radius-xs);
    overflow: hidden;
    border: 1px solid var(--sp-border);
  }
  .bar-fill { height: 100%; transition: width 0.25s var(--sp-ease); }
  .bar-fill.green { background: var(--sp-success); }
  .bar-fill.amber { background: var(--sp-warning); }
  .bar-fill.red { background: var(--sp-danger); }

  .legend { display: flex; flex-wrap: wrap; gap: 14px; margin-top: 10px; font-size: var(--sp-text-xs); color: var(--sp-text-secondary); }
  .legend-item { display: inline-flex; align-items: center; gap: 6px; }
  .swatch { width: 10px; height: 10px; border-radius: var(--sp-radius-xs); }

  .team-card {
    background: var(--sp-surface);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-md);
    padding: var(--sp-space-4) var(--sp-space-5);
    margin-bottom: var(--sp-space-4);
  }
  .team-fields {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
    align-items: flex-end;
    padding: 12px 14px;
    background: var(--sp-surface-raised);
    border-radius: var(--sp-radius-md);
    border: 1px solid var(--sp-border);
    margin: 12px 0;
  }
  .field { display: flex; flex-direction: column; gap: 5px; }
  .field label { font-size: 11px; color: var(--sp-text-muted); text-transform: uppercase; letter-spacing: var(--sp-tracking-caps); font-weight: var(--sp-weight-medium); }
  .models-grid { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 8px; }
  .model-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 9px;
    border-radius: var(--sp-radius-sm);
    background: var(--sp-surface-input);
    border: 1px solid var(--sp-border);
    font-size: var(--sp-text-xs);
    font-family: var(--sp-font-mono);
  }
  .filters { display: flex; flex-wrap: wrap; gap: 8px; margin-bottom: 14px; align-items: center; }

  .toast {
    position: fixed;
    right: 20px;
    bottom: 20px;
    background: var(--sp-surface-overlay);
    border: 1px solid var(--sp-border-strong);
    padding: 10px 14px;
    border-radius: var(--sp-radius-md);
    box-shadow: var(--sp-shadow-2);
    z-index: 70;
    font-size: var(--sp-text-sm);
    display: none;
  }
  .toast.ok { border-color: var(--sp-success); }
  .toast.err { border-color: var(--sp-danger); }

  .modal-bg {
    position: fixed;
    inset: 0;
    background: rgba(0,0,0,0.68);
    display: none;
    align-items: center;
    justify-content: center;
    z-index: 60;
    padding: 20px;
  }
  .modal {
    background: var(--sp-surface);
    border: 1px solid var(--sp-border-strong);
    border-radius: var(--sp-radius-md);
    box-shadow: var(--sp-shadow-3);
    max-width: 820px;
    width: 100%;
    max-height: 85vh;
    overflow: auto;
    padding: 18px 20px;
  }
  pre {
    background: var(--sp-surface-inset);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-sm);
    padding: 10px;
    overflow: auto;
    max-height: 280px;
    font-family: var(--sp-font-mono);
    font-size: var(--sp-text-xs);
    white-space: pre-wrap;
    word-break: break-word;
  }
  .empty { text-align: center; padding: 28px; color: var(--sp-text-muted); }
  .pill-toggle { display: inline-flex; border: 1px solid var(--sp-border); border-radius: var(--sp-radius-md); overflow: hidden; background: var(--sp-surface-input); }
  .pill-toggle button { border: none; background: transparent; padding: 4px 10px; cursor: pointer; color: var(--sp-text-muted); font-size: var(--sp-text-xs); font-weight: var(--sp-weight-medium); }
  .pill-toggle button.active { background: var(--sp-accent); color: var(--sp-on-accent); }

  /* Slider controls (@sigp/ui monochrome geometry) */
  .pool-card {
    background: var(--sp-surface);
    border: 1px solid var(--sp-border);
    border-left: 3px solid var(--sp-accent);
    border-radius: var(--sp-radius-md);
    padding: var(--sp-space-4) var(--sp-space-5);
    margin-bottom: var(--sp-space-5);
  }
  .slider-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 14px;
    margin: 12px 0;
  }
  .slider-grid.cols-4 { grid-template-columns: repeat(4, minmax(0, 1fr)); }
  @media (max-width: 1120px) { .slider-grid.cols-4 { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
  @media (max-width: 720px) { .slider-grid, .slider-grid.cols-4 { grid-template-columns: 1fr; } }

  .slider-box {
    background: var(--sp-surface-raised);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-md);
    padding: 11px 13px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .slider-box.is-null .sp-range { opacity: 0.35; }
  .slider-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .slider-head label {
    font-size: 11px;
    color: var(--sp-text-muted);
    text-transform: uppercase;
    letter-spacing: var(--sp-tracking-caps);
    font-weight: var(--sp-weight-medium);
  }
  .num-wrap {
    display: inline-flex;
    align-items: center;
    background: var(--sp-surface-input);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-sm);
    padding: 0 6px;
    height: 28px;
  }
  .num-wrap:focus-within { border-color: var(--sp-border-interactive); }
  .num-prefix { color: var(--sp-text-muted); font-family: var(--sp-font-mono); font-size: 12px; margin-right: 2px; }
  .num-wrap input[type="number"] {
    border: none;
    background: transparent;
    height: 26px;
    width: 76px;
    padding: 0 2px;
    font-size: 12.5px;
    text-align: right;
    outline: none;
  }
  .num-wrap input[type="number"]:focus-visible { outline: none; }

  input[type="range"].sp-range {
    -webkit-appearance: none;
    appearance: none;
    width: 100%;
    height: 4px;
    border-radius: var(--sp-radius-xs);
    background: linear-gradient(to right, var(--sp-accent) 0%, var(--sp-accent) var(--pct, 0%), var(--sp-border) var(--pct, 0%), var(--sp-border) 100%);
    outline: none;
    cursor: pointer;
    margin: 4px 0;
  }
  input[type="range"].sp-range:disabled { opacity: 0.4; cursor: not-allowed; }
  input[type="range"].sp-range::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 14px;
    height: 14px;
    border-radius: var(--sp-radius-sm);
    background: var(--sp-accent);
    border: 2px solid var(--sp-surface);
    box-shadow: 0 0 0 1px var(--sp-border-strong);
    cursor: pointer;
    transition: transform var(--sp-duration-fast) var(--sp-ease);
  }
  input[type="range"].sp-range::-webkit-slider-thumb:hover { transform: scale(1.12); }
  input[type="range"].sp-range::-moz-range-thumb {
    width: 14px;
    height: 14px;
    border-radius: var(--sp-radius-sm);
    background: var(--sp-accent);
    border: 2px solid var(--sp-surface);
    box-shadow: 0 0 0 1px var(--sp-border-strong);
    cursor: pointer;
  }

  .preset-row { display: flex; flex-wrap: wrap; gap: 4px; }
  .preset-chip {
    background: var(--sp-surface-input);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-sm);
    padding: 2px 7px;
    font-size: 11px;
    font-family: var(--sp-font-mono);
    color: var(--sp-text-muted);
    cursor: pointer;
    transition: background var(--sp-duration-fast) var(--sp-ease), color var(--sp-duration-fast) var(--sp-ease), border-color var(--sp-duration-fast) var(--sp-ease);
  }
  .preset-chip:hover:not(:disabled) { border-color: var(--sp-border-interactive); color: var(--sp-text); }
  .preset-chip.active { background: var(--sp-accent); color: var(--sp-on-accent); border-color: var(--sp-accent); }
  .preset-chip:disabled { opacity: 0.45; cursor: not-allowed; }

  .mini-slider { display: flex; flex-direction: column; gap: 5px; min-width: 148px; }
  .mini-slider.is-null .sp-range { opacity: 0.35; }
  .mini-top { display: flex; align-items: center; gap: 5px; }
  .mini-top .num-wrap { height: 26px; }
  .mini-top .num-wrap input[type="number"] { width: 64px; height: 24px; font-size: 12px; }
  .mini-clear {
    height: 26px;
    padding: 0 6px;
    background: transparent;
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-sm);
    color: var(--sp-text-muted);
    font-size: 11px;
    font-family: var(--sp-font-mono);
    cursor: pointer;
  }
  .mini-clear:hover:not(:disabled) { color: var(--sp-text); border-color: var(--sp-border-interactive); }
  .mini-clear:disabled { opacity: 0.4; cursor: not-allowed; }

  /* Access tab tag editors & toggle switch */
  .switch-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 14px 16px;
    background: var(--sp-surface-raised);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-md);
  }
  .switch {
    position: relative;
    display: inline-block;
    width: 42px;
    height: 24px;
    flex-shrink: 0;
  }
  .switch input { opacity: 0; width: 0; height: 0; }
  .switch-track {
    position: absolute;
    inset: 0;
    background: var(--sp-surface-input);
    border: 1px solid var(--sp-border-strong);
    border-radius: var(--sp-radius-sm);
    cursor: pointer;
    transition: background var(--sp-duration-fast) var(--sp-ease), border-color var(--sp-duration-fast) var(--sp-ease);
  }
  .switch-track::before {
    content: "";
    position: absolute;
    width: 16px;
    height: 16px;
    left: 3px;
    top: 3px;
    background: var(--sp-text-muted);
    border-radius: var(--sp-radius-xs);
    transition: transform var(--sp-duration-fast) var(--sp-ease), background var(--sp-duration-fast) var(--sp-ease);
  }
  .switch input:checked + .switch-track { background: var(--sp-accent); border-color: var(--sp-accent); }
  .switch input:checked + .switch-track::before { transform: translateX(18px); background: var(--sp-on-accent); }
  .switch input:disabled + .switch-track { opacity: 0.45; cursor: not-allowed; }

  .tag-list { display: flex; flex-wrap: wrap; gap: 6px; min-height: 32px; margin: 10px 0 12px; }
  .tag-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    background: var(--sp-surface-raised);
    border: 1px solid var(--sp-border);
    border-radius: var(--sp-radius-sm);
    font-family: var(--sp-font-mono);
    font-size: 12px;
  }
  .tag-pill button {
    background: none;
    border: none;
    color: var(--sp-text-muted);
    cursor: pointer;
    padding: 0 2px;
    font-size: 14px;
    line-height: 1;
  }
  .tag-pill button:hover { color: var(--sp-danger); }
  .tag-add-row { display: flex; gap: 8px; }
  .tag-add-row input { flex: 1; }
  .pool-row { background: var(--sp-surface-raised); }
  .pool-row td { border-bottom: 2px solid var(--sp-border-strong); }
</style>
</head>
<body>
  <header class="topbar">
    <div class="brand">
      <svg class="brand-mark" xmlns="http://www.w3.org/2000/svg" viewBox="222 228 122 112" fill="none" stroke="currentColor" preserveAspectRatio="xMidYMid meet" aria-hidden="true">
        <path d="M318.995,274.74c0,0-33.923,0-54.085,0s-27.587,15.874-27.587,27.075s10.497,27.075,27.587,27.075s27.074-14.466,27.074-27.075c0-12.609,0-25.155,0-25.155" fill="none" stroke="currentColor" stroke-width="19.6" stroke-miterlimit="10" />
        <line x1="331.41" y1="238.926" x2="331.41" y2="271.676" stroke="currentColor" stroke-width="13" />
      </svg>
      <span>Sigma Prime</span>
      <span class="brand-sep">/</span>
      <span>LLM Gateway</span>
      <span id="env-badge" class="badge">...</span>
    </div>
    <nav class="nav" aria-label="Primary">
      <button data-tab="overview" class="active">Overview</button>
      <button data-tab="teams">Teams &amp; Limits</button>
      <button data-tab="calls">Calls &amp; Denials</button>
      <button data-tab="access">Access</button>
      <button data-tab="audit">Audit Log</button>
    </nav>
    <div class="controls">
      <select id="days-select" aria-label="Time window">
        <option value="7">Last 7d</option>
        <option value="14" selected>Last 14d</option>
        <option value="30">Last 30d</option>
      </select>
      <button id="refresh-btn" class="btn sm">Refresh</button>
      <button id="theme-btn" class="btn sm" title="Toggle light/dark mode">Theme</button>
      <span id="user-badge" class="badge">...</span>
    </div>
  </header>

  <main class="container">
    <div id="tab-overview"></div>
    <div id="tab-teams" style="display:none"></div>
    <div id="tab-calls" style="display:none"></div>
    <div id="tab-access" style="display:none"></div>
    <div id="tab-audit" style="display:none"></div>
  </main>

  <div id="modal-bg" class="modal-bg">
    <div class="modal" role="dialog" aria-modal="true">
      <div class="card-head">
        <span class="card-title" id="modal-title">Call Detail</span>
        <button id="modal-close" class="btn sm">Close</button>
      </div>
      <div id="modal-body"></div>
    </div>
  </div>

  <div id="toast" class="toast" role="status"></div>

<script>
(() => {
  const SERIES_VARS = ['--sp-series-1','--sp-series-2','--sp-series-3','--sp-series-4','--sp-series-5','--sp-series-6','--sp-series-7','--sp-series-8'];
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
    accessDraft: null,
  };

  function switchTab(tab) {
    state.tab = tab;
    document.querySelectorAll('.nav button').forEach((b) => b.classList.toggle('active', b.getAttribute('data-tab') === tab));
    ['overview', 'teams', 'calls', 'access', 'audit'].forEach((t) => {
      document.getElementById('tab-' + t).style.display = t === tab ? 'block' : 'none';
    });
    if (tab === 'calls' && !state.callsData) loadCalls();
  }

  function sliderBoxHtml(opts) {
    const isNull = opts.value === null || opts.value === undefined || opts.value === '';
    const numVal = isNull ? 0 : Number(opts.value);
    const maxVal = Math.max(opts.max, isNull ? opts.max : Math.ceil(numVal / opts.step) * opts.step);
    const fillPct = isNull || maxVal <= 0 ? 0 : Math.min(100, (numVal / maxVal) * 100);
    const dis = opts.disabled ? 'disabled' : '';
    const prefix = opts.prefix !== undefined ? opts.prefix : '$';
    const placeholder = opts.placeholder || (opts.nullable ? 'uncapped' : '0');
    const presetsHtml = (opts.presets || []).map((p) => {
      const pVal = p.value === null ? '' : String(p.value);
      const active = (p.value === null && isNull) || (p.value !== null && !isNull && Math.abs(numVal - p.value) < 0.001);
      return '<button type="button" class="preset-chip' + (active ? ' active' : '') + '" data-val="' + esc(pVal) + '" ' + dis + '>' + esc(p.label) + '</button>';
    }).join('');
    return '<div class="slider-box' + (isNull ? ' is-null' : '') + '" data-default-max="' + esc(opts.max) + '" data-step="' + esc(opts.step) + '" data-nullable="' + (opts.nullable ? '1' : '0') + '">'
      + '  <div class="slider-head">'
      + '    <label>' + esc(opts.label) + '</label>'
      + '    <div class="num-wrap">'
      + (prefix ? '<span class="num-prefix">' + esc(prefix) + '</span>' : '')
      + '      <input type="number" step="' + esc(opts.numStep || '0.01') + '" min="' + esc(opts.min || 0) + '" placeholder="' + esc(placeholder) + '" class="s-num ' + esc(opts.cls) + '" value="' + (isNull ? '' : esc(opts.value)) + '" ' + dis + '/>'
      + '    </div>'
      + '  </div>'
      + '  <input type="range" class="sp-range s-range" min="' + esc(opts.min || 0) + '" max="' + esc(maxVal) + '" step="' + esc(opts.step) + '" value="' + esc(numVal) + '" style="--pct:' + fillPct.toFixed(1) + '%" ' + dis + '/>'
      + (presetsHtml ? '  <div class="preset-row">' + presetsHtml + '</div>' : '')
      + '</div>';
  }

  function miniSliderHtml(opts) {
    const isNull = opts.value === null || opts.value === undefined || opts.value === '';
    const numVal = isNull ? (opts.min || 0) : Number(opts.value);
    const maxVal = Math.max(opts.max, isNull ? opts.max : Math.ceil(numVal / opts.step) * opts.step);
    const fillPct = isNull || maxVal <= 0 ? 0 : Math.min(100, (numVal / maxVal) * 100);
    const dis = opts.disabled ? 'disabled' : '';
    const prefix = opts.prefix !== undefined ? opts.prefix : '$';
    return '<div class="mini-slider' + (isNull ? ' is-null' : '') + '" data-default-max="' + esc(opts.max) + '" data-step="' + esc(opts.step) + '" data-nullable="1">'
      + '  <div class="mini-top">'
      + '    <div class="num-wrap">'
      + (prefix ? '<span class="num-prefix">' + esc(prefix) + '</span>' : '')
      + '      <input type="number" step="' + esc(opts.numStep || '0.01') + '" min="' + esc(opts.min || 0) + '" placeholder="' + esc(opts.placeholder || 'inherit') + '" class="s-num ' + esc(opts.cls) + '" value="' + (isNull ? '' : esc(opts.value)) + '" ' + dis + '/>'
      + '    </div>'
      + '    <button type="button" class="mini-clear" title="Clear cap (' + esc(opts.placeholder || 'uncapped') + ')" ' + dis + '>∞</button>'
      + '  </div>'
      + '  <input type="range" class="sp-range s-range" min="' + esc(opts.min || 0) + '" max="' + esc(maxVal) + '" step="' + esc(opts.step) + '" value="' + esc(numVal) + '" style="--pct:' + fillPct.toFixed(1) + '%" ' + dis + '/>'
      + '</div>';
  }

  function bindSliders(root) {
    root.querySelectorAll('.slider-box, .mini-slider').forEach((box) => {
      const numEl = box.querySelector('.s-num');
      const rangeEl = box.querySelector('.s-range');
      if (!numEl || !rangeEl) return;
      const defaultMax = Number(box.getAttribute('data-default-max') || rangeEl.max || 100);
      const step = Number(box.getAttribute('data-step') || 1);
      const nullable = box.getAttribute('data-nullable') === '1';

      const syncVisual = () => {
        const raw = numEl.value.trim();
        const isNull = raw === '' && nullable;
        box.classList.toggle('is-null', isNull);
        if (isNull) {
          rangeEl.max = String(defaultMax);
          rangeEl.value = rangeEl.min || '0';
          rangeEl.style.setProperty('--pct', '0%');
        } else {
          const v = Math.max(Number(rangeEl.min || 0), Number(raw) || 0);
          const neededMax = v > defaultMax ? Math.ceil((v * 1.25) / step) * step : defaultMax;
          rangeEl.max = String(neededMax);
          rangeEl.value = String(v);
          const minN = Number(rangeEl.min || 0);
          const pctVal = neededMax > minN ? Math.min(100, ((v - minN) / (neededMax - minN)) * 100) : 0;
          rangeEl.style.setProperty('--pct', pctVal.toFixed(1) + '%');
        }
        box.querySelectorAll('.preset-chip').forEach((chip) => {
          const cv = chip.getAttribute('data-val');
          const match = (cv === '' && isNull) || (cv !== '' && !isNull && Math.abs(Number(raw) - Number(cv)) < 0.001);
          chip.classList.toggle('active', match);
        });
      };

      rangeEl.oninput = () => {
        numEl.value = rangeEl.value;
        syncVisual();
      };
      numEl.oninput = () => syncVisual();
      box.querySelectorAll('.preset-chip').forEach((chip) => {
        chip.onclick = () => {
          numEl.value = chip.getAttribute('data-val');
          syncVisual();
        };
      });
      const clearBtn = box.querySelector('.mini-clear');
      if (clearBtn) {
        clearBtn.onclick = () => {
          numEl.value = '';
          syncVisual();
        };
      }
      syncVisual();
    });
  }

  function cssVar(name) {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || '#888';
  }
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
    const palette = SERIES_VARS.map(cssVar);
    const gridColor = cssVar('--sp-chart-grid');
    const axisColor = cssVar('--sp-chart-axis');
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
    const W = 900, H = 210, padL = 56, padR = 12, padT = 14, padB = 28;
    const plotW = W - padL - padR, plotH = H - padT - padB;
    const slot = plotW / dayKeys.length;
    const barW = Math.max(6, Math.min(34, slot * 0.68));
    let svg = '<svg viewBox="0 0 ' + W + ' ' + H + '" style="width:100%;height:auto;display:block">';
    for (let i = 0; i <= 4; i++) {
      const y = padT + (plotH * i) / 4;
      const val = maxDay * (1 - i / 4);
      svg += '<line x1="' + padL + '" y1="' + y + '" x2="' + (W - padR) + '" y2="' + y + '" stroke="' + esc(gridColor) + '" stroke-width="1"/>';
      svg += '<text x="' + (padL - 8) + '" y="' + (y + 4) + '" text-anchor="end" fill="' + esc(axisColor) + '" font-size="10" font-family="monospace">' + esc(usd(val)) + '</text>';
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
          const col = palette[si % palette.length];
          svg += '<rect x="' + x.toFixed(1) + '" y="' + y.toFixed(1) + '" width="' + barW.toFixed(1) + '" height="' + Math.max(1, h).toFixed(1) + '" rx="2" fill="' + esc(col) + '"><title>' + esc(day + ' · ' + s + ': ' + usd(v)) + '</title></rect>';
        });
      }
      const step = days > 20 ? 3 : days > 10 ? 2 : 1;
      if (idx % step === 0 || idx === dayKeys.length - 1) {
        svg += '<text x="' + (x + barW / 2).toFixed(1) + '" y="' + (H - 8) + '" text-anchor="middle" fill="' + esc(axisColor) + '" font-size="10" font-family="monospace">' + esc(day.slice(5)) + '</text>';
      }
    });
    svg += '</svg>';
    const legend = series.length
      ? '<div class="legend">' + series.map((s, si) => '<span class="legend-item"><span class="swatch" style="background:' + esc(palette[si % palette.length]) + '"></span>' + esc(s) + ' (' + usd(seriesTotals.get(s)) + ')</span>').join('') + '</div>'
      : '<div class="empty">No spend recorded in this window yet.</div>';
    return svg + legend;
  }

  function renderOverview() {
    const d = state.overview;
    const el = document.getElementById('tab-overview');
    if (!d) { el.innerHTML = '<div class="empty">Loading...</div>'; return; }
    const cacheRate = d.rangeInputTokens > 0 ? ((d.rangeCacheReadTokens / d.rangeInputTokens) * 100).toFixed(1) : '0.0';
    const chartRows = state.chartGroup === 'team' ? d.dailyByTeam : d.dailyByProvider;
    const gs = d.settings || {};
    const gDailyCap = gs.globalDailyBudgetUsd;
    const gMonthCap = gs.globalMonthlyBudgetUsd;
    const gDailyPct = gDailyCap !== null && gDailyCap !== undefined ? pct(d.todayUsd, gDailyCap) : 0;
    const gMonthPct = gMonthCap !== null && gMonthCap !== undefined ? pct(d.monthUsd, gMonthCap) : 0;

    el.innerHTML = ''
      + '<div class="grid-4">'
      + '  <div class="card"><div class="kpi-label">Spend Today (UTC)</div><div class="kpi-val">' + usd(d.todayUsd) + '</div><div class="kpi-sub">' + (gDailyCap !== null && gDailyCap !== undefined ? ('of ' + usd(gDailyCap) + ' global daily cap') : 'Across all gateway teams') + '</div></div>'
      + '  <div class="card"><div class="kpi-label">Month-to-Date Spend</div><div class="kpi-val">' + usd(d.monthUsd) + '</div><div class="kpi-sub">' + (gMonthCap !== null && gMonthCap !== undefined ? ('of ' + usd(gMonthCap) + ' global monthly cap · ' + gMonthPct.toFixed(1) + '%') : ('Last ' + d.days + 'd: ' + usd(d.rangeUsd))) + '</div></div>'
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
      + '  <div class="card-head"><span class="card-title">Budget Burn</span><button id="go-limits-btn" class="btn sm">Adjust Sliders &amp; Caps →</button></div>'
      + '  <table><thead><tr><th>Scope / Team</th><th>Status</th><th>Daily Burn</th><th class="num">Today / Cap</th><th>Monthly Burn</th><th class="num">MTD / Cap</th></tr></thead><tbody>'
      + '    <tr class="pool-row">'
      + '      <td style="font-weight:600">All Teams (Global Pool)</td>'
      + '      <td><span class="badge admin">Shared Cap</span></td>'
      + '      <td style="width:18%">' + (gDailyCap !== null && gDailyCap !== undefined ? '<div class="bar-track"><div class="bar-fill ' + burnClass(gDailyPct) + '" style="width:' + gDailyPct.toFixed(1) + '%"></div></div>' : '<span class="muted" style="font-size:12px">Uncapped</span>') + '</td>'
      + '      <td class="num">' + usd(d.todayUsd) + ' <span class="muted">/ ' + (gDailyCap !== null && gDailyCap !== undefined ? usd(gDailyCap) : '∞') + '</span></td>'
      + '      <td style="width:18%">' + (gMonthCap !== null && gMonthCap !== undefined ? '<div class="bar-track"><div class="bar-fill ' + burnClass(gMonthPct) + '" style="width:' + gMonthPct.toFixed(1) + '%"></div></div>' : '<span class="muted" style="font-size:12px">Uncapped</span>') + '</td>'
      + '      <td class="num">' + usd(d.monthUsd) + ' <span class="muted">/ ' + (gMonthCap !== null && gMonthCap !== undefined ? usd(gMonthCap) : '∞') + '</span></td>'
      + '    </tr>'
      + d.teamBurn.map((t) => {
          const dp = pct(t.todayUsd, t.dailyBudgetUsd);
          const mp = pct(t.monthUsd, t.monthlyBudgetUsd);
          return '<tr>'
            + '<td class="mono" style="font-weight:500">' + esc(t.team) + '</td>'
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
    document.getElementById('go-limits-btn').onclick = () => switchTab('teams');
  }

  function renderTeams() {
    const data = state.teamsData;
    const el = document.getElementById('tab-teams');
    if (!data) { el.innerHTML = '<div class="empty">Loading...</div>'; return; }
    const isAdmin = state.me?.role === 'admin';
    const dis = isAdmin ? '' : 'disabled';
    const gs = data.settings || {};
    const gSpend = data.globalSpend || { todayUsd: 0, monthUsd: 0 };
    const sumTeamMonthly = data.teams.filter((t) => t.enabled).reduce((s, t) => s + Number(t.monthlyBudgetUsd || 0), 0);
    const gMonthPct = gs.globalMonthlyBudgetUsd ? pct(gSpend.monthUsd, gs.globalMonthlyBudgetUsd) : 0;

    const poolCardHtml = ''
      + '<div class="pool-card" id="global-pool-card">'
      + '  <div class="card-head">'
      + '    <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">'
      + '      <span style="font-size:16px;font-weight:500">Global Pooled Budget</span>'
      + '      <span class="badge admin">All Teams Combined</span>'
      + '      <span class="muted mono" style="font-size:12px">Today ' + usd(gSpend.todayUsd) + ' · MTD ' + usd(gSpend.monthUsd) + (gs.globalMonthlyBudgetUsd !== null && gs.globalMonthlyBudgetUsd !== undefined ? ' / ' + usd(gs.globalMonthlyBudgetUsd) : ' (uncapped)') + '</span>'
      + '    </div>'
      + '    <div style="display:flex;align-items:center;gap:10px">'
      + '      <span class="muted" style="font-size:12px">Enforced live in Postgres (≤5s) · Updated by ' + esc(gs.updatedBy || 'config') + '</span>'
      + (isAdmin ? '      <button id="save-global-btn" class="btn primary sm">Save Global Caps</button>' : '')
      + '    </div>'
      + '  </div>'
      + (gs.globalMonthlyBudgetUsd !== null && gs.globalMonthlyBudgetUsd !== undefined
          ? '<div style="margin-bottom:10px"><div class="bar-track" style="height:8px"><div class="bar-fill ' + burnClass(gMonthPct) + '" style="width:' + gMonthPct.toFixed(1) + '%"></div></div></div>'
          : '')
      + '  <div class="slider-grid">'
      + sliderBoxHtml({
          cls: 'g-monthly',
          label: 'Global Monthly Pool Cap (USD)',
          value: gs.globalMonthlyBudgetUsd,
          min: 0,
          max: 15000,
          step: 100,
          nullable: true,
          disabled: !isAdmin,
          presets: [
            { label: '$1k', value: 1000 },
            { label: '$2.5k', value: 2500 },
            { label: '$5k', value: 5000 },
            { label: '$7.5k', value: 7500 },
            { label: '$10k', value: 10000 },
            { label: 'Uncapped', value: null },
          ],
        })
      + sliderBoxHtml({
          cls: 'g-daily',
          label: 'Global Daily Pool Cap (USD)',
          value: gs.globalDailyBudgetUsd,
          min: 0,
          max: 1000,
          step: 25,
          nullable: true,
          disabled: !isAdmin,
          presets: [
            { label: '$100', value: 100 },
            { label: '$250', value: 250 },
            { label: '$500', value: 500 },
            { label: '$1k', value: 1000 },
            { label: 'Uncapped', value: null },
          ],
        })
      + '  </div>'
      + '  <div class="muted" style="font-size:12px">'
      + '    Hard stop fires when <strong>either</strong> this global pool cap <strong>or</strong> an individual team/provider cap is reached first. '
      + '    Active team monthly caps currently sum to <span class="mono" style="color:var(--sp-text)">' + usd(sumTeamMonthly) + '</span>.'
      + '  </div>'
      + '</div>';

    el.innerHTML = (!isAdmin ? '<div class="card"><span class="muted">You have read-only viewer access. Contact a gateway admin to modify budgets or provider limits.</span></div>' : '')
      + poolCardHtml
      + data.teams.map((t) => {
          const allModelsChecked = t.allowedModels === null;
          const allowedSet = new Set(t.allowedModels || []);
          return '<div class="team-card" data-team="' + esc(t.team) + '">'
            + '<div class="card-head">'
            + '  <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">'
            + '    <span style="font-size:16px;font-weight:500" class="mono">' + esc(t.team) + '</span>'
            + (t.enabled ? '<span class="badge ok">Active</span>' : '<span class="badge err">Disabled</span>')
            + (t.requireZdr ? '<span class="badge">ZDR Locked</span>' : '')
            + '    <span class="muted mono" style="font-size:12px">Today ' + usd(t.spend.todayUsd) + ' · MTD ' + usd(t.spend.monthUsd) + ' (' + num(t.spend.monthCalls) + ' calls)</span>'
            + '  </div>'
            + '  <div style="display:flex;align-items:center;gap:12px;flex-wrap:wrap">'
            + '    <label style="display:inline-flex;align-items:center;gap:6px;font-size:13px"><input type="checkbox" class="t-enabled" ' + (t.enabled ? 'checked' : '') + ' ' + dis + '/> Enabled</label>'
            + '    <span class="muted" style="font-size:12px">Updated by ' + esc(t.updatedBy) + '</span>'
            + (isAdmin ? '    <button class="btn primary sm save-team-btn">Save Team Policy</button>' : '')
            + '  </div>'
            + '</div>'

            + '<div class="slider-grid cols-4">'
            + sliderBoxHtml({
                cls: 't-daily',
                label: 'Team Daily Cap',
                value: t.dailyBudgetUsd,
                min: 0,
                max: 500,
                step: 5,
                nullable: false,
                disabled: !isAdmin,
                presets: [
                  { label: '$25', value: 25 },
                  { label: '$50', value: 50 },
                  { label: '$100', value: 100 },
                  { label: '$250', value: 250 },
                ],
              })
            + sliderBoxHtml({
                cls: 't-monthly',
                label: 'Team Monthly Cap',
                value: t.monthlyBudgetUsd,
                min: 0,
                max: 5000,
                step: 25,
                nullable: false,
                disabled: !isAdmin,
                presets: [
                  { label: '$250', value: 250 },
                  { label: '$500', value: 500 },
                  { label: '$1k', value: 1000 },
                  { label: '$2.5k', value: 2500 },
                ],
              })
            + sliderBoxHtml({
                cls: 't-udaily',
                label: 'Per-User Daily Cap',
                value: t.userDailyBudgetUsd,
                min: 0,
                max: 200,
                step: 5,
                nullable: true,
                disabled: !isAdmin,
                presets: [
                  { label: '$20', value: 20 },
                  { label: '$50', value: 50 },
                  { label: '$100', value: 100 },
                  { label: 'Uncapped', value: null },
                ],
              })
            + sliderBoxHtml({
                cls: 't-umonthly',
                label: 'Per-User Monthly Cap',
                value: t.userMonthlyBudgetUsd,
                min: 0,
                max: 1500,
                step: 25,
                nullable: true,
                disabled: !isAdmin,
                presets: [
                  { label: '$100', value: 100 },
                  { label: '$250', value: 250 },
                  { label: '$500', value: 500 },
                  { label: 'Uncapped', value: null },
                ],
              })
            + '</div>'

            + '<div style="margin:10px 0 14px">'
            + '  <label style="font-size:12px;color:var(--sp-text-muted);display:inline-flex;align-items:center;gap:6px">'
            + '    <input type="checkbox" class="t-all-models" ' + (allModelsChecked ? 'checked' : '') + ' ' + dis + '/> Allow all approved catalog models'
            + '  </label>'
            + '  <div class="models-grid t-models-box" style="' + (allModelsChecked ? 'display:none' : '') + '">'
            + data.models.map((m) => '<label class="model-chip"><input type="checkbox" class="t-model-cb" value="' + esc(m.alias) + '" ' + (allModelsChecked || allowedSet.has(m.alias) ? 'checked' : '') + ' ' + dis + '/>' + esc(m.alias) + '</label>').join('')
            + '  </div>'
            + '</div>'

            + '<div style="font-size:11px;font-weight:500;color:var(--sp-text-muted);text-transform:uppercase;letter-spacing:0.05em;margin-bottom:6px">Per-Provider Limits</div>'
            + '<table><thead><tr><th>Provider</th><th class="num">Today / MTD</th><th>Enabled</th><th>Daily Cap ($)</th><th>Monthly Cap ($)</th><th>RPM Limit</th>' + (isAdmin ? '<th></th>' : '') + '</tr></thead><tbody>'
            + t.providerLimits.map((pl) => '<tr data-provider="' + esc(pl.provider) + '">'
                + '<td><div style="font-weight:500">' + esc(pl.providerName) + '</div><div class="mono muted" style="font-size:11px">' + esc(pl.provider) + '</div></td>'
                + '<td class="num">' + usd(pl.todayUsd) + ' <span class="muted">/ ' + usd(pl.monthUsd) + '</span></td>'
                + '<td><input type="checkbox" class="p-enabled" ' + (pl.enabled ? 'checked' : '') + ' ' + dis + '/></td>'
                + '<td>' + miniSliderHtml({ cls: 'p-daily', value: pl.dailyBudgetUsd, min: 0, max: 500, step: 5, placeholder: 'inherit', disabled: !isAdmin }) + '</td>'
                + '<td>' + miniSliderHtml({ cls: 'p-monthly', value: pl.monthlyBudgetUsd, min: 0, max: 3000, step: 25, placeholder: 'inherit', disabled: !isAdmin }) + '</td>'
                + '<td>' + miniSliderHtml({ cls: 'p-rpm', value: pl.rpmLimit, min: 1, max: 120, step: 5, numStep: '1', prefix: '', placeholder: 'none', disabled: !isAdmin }) + '</td>'
                + (isAdmin ? '<td style="white-space:nowrap;text-align:right"><button class="btn primary sm save-prov-btn">Save</button> ' + (pl.configured ? '<button class="btn danger sm reset-prov-btn">Reset</button>' : '') + '</td>' : '')
                + '</tr>').join('')
            + '</tbody></table>'
            + '</div>';
        }).join('');

    bindSliders(el);

    const saveGlobalBtn = document.getElementById('save-global-btn');
    if (saveGlobalBtn) {
      saveGlobalBtn.onclick = async () => {
        const poolCard = document.getElementById('global-pool-card');
        const optNum = (sel) => {
          const v = poolCard.querySelector(sel).value.trim();
          return v === '' ? null : Number(v);
        };
        try {
          saveGlobalBtn.disabled = true;
          await api('/api/admin/settings', {
            method: 'PUT',
            body: JSON.stringify({
              globalMonthlyBudgetUsd: optNum('.g-monthly'),
              globalDailyBudgetUsd: optNum('.g-daily'),
            }),
          });
          toast('Saved global pooled budget — live across all pods within 5s');
          await loadAll();
        } catch (err) {
          toast(err.message, 'err');
        } finally {
          saveGlobalBtn.disabled = false;
        }
      };
    }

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
            toast('Saved policy for ' + team + ' — live within 5s');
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
              toast('Saved ' + provider + ' limit for ' + team + ' — live within 5s');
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

  function renderAccess() {
    const el = document.getElementById('tab-access');
    const s = state.teamsData?.settings;
    const me = state.me;
    if (!s || !me) { el.innerHTML = '<div class="empty">Loading...</div>'; return; }
    if (!state.accessDraft) {
      state.accessDraft = {
        allowOrgViewers: Boolean(s.allowOrgViewers),
        adminEmails: [...(s.adminEmails || [])],
        adminGithubTeams: [...(s.adminGithubTeams || [])],
      };
    }
    const draft = state.accessDraft;
    const isAdmin = me.role === 'admin';
    const dis = isAdmin ? '' : 'disabled';

    el.innerHTML = ''
      + '<div class="card">'
      + '  <div class="card-head">'
      + '    <div>'
      + '      <div class="card-title">Console Access &amp; Permissions</div>'
      + '      <div class="muted" style="font-size:12.5px;margin-top:3px">Sign-in is handled by Cloudflare Access (GitHub <span class="mono">sigp</span> org). Role rules below are saved directly in Postgres and take effect within 5 seconds — no PR or redeploy needed.</div>'
      + '    </div>'
      + (isAdmin ? '    <button id="save-access-btn" class="btn primary sm">Save Access Settings</button>' : '')
      + '  </div>'

      + '  <div class="switch-row" style="margin-bottom:16px">'
      + '    <div>'
      + '      <div style="font-weight:500">Allow all <span class="mono">sigp</span> GitHub org members read-only Viewer access</div>'
      + '      <div class="muted" style="font-size:12.5px;margin-top:2px">When enabled, anyone in the <span class="mono">sigp</span> GitHub org can view spend dashboards and call logs, while only Admins below can edit limits or access. When disabled, non-admins see a 403 Access Restricted page.</div>'
      + '    </div>'
      + '    <label class="switch"><input type="checkbox" id="acc-org-viewers" ' + (draft.allowOrgViewers ? 'checked' : '') + ' ' + dis + '/><span class="switch-track"></span></label>'
      + '  </div>'

      + '  <div class="grid-2" style="margin-bottom:0">'
      + '    <div style="border:1px solid var(--sp-border);border-radius:var(--sp-radius-md);padding:14px">'
      + '      <div style="font-weight:500">Admin GitHub Teams (<span class="mono">sigp</span> org)</div>'
      + '      <div class="muted" style="font-size:12px;margin-top:2px">Members of any listed team automatically receive Admin access.</div>'
      + '      <div class="tag-list" id="acc-teams-list">'
      + (draft.adminGithubTeams.length
          ? draft.adminGithubTeams.map((t, i) => '<span class="tag-pill">' + esc(t) + (isAdmin ? '<button type="button" data-rm-team="' + i + '" title="Remove">×</button>' : '') + '</span>').join('')
          : '<span class="muted" style="font-size:12px">No admin GitHub teams configured</span>')
      + '      </div>'
      + (isAdmin ? '<div class="tag-add-row"><input id="acc-team-input" type="text" placeholder="e.g. devops, executive-directors"/><button type="button" id="acc-team-add" class="btn sm">Add Team</button></div>' : '')
      + '    </div>'

      + '    <div style="border:1px solid var(--sp-border);border-radius:var(--sp-radius-md);padding:14px">'
      + '      <div style="font-weight:500">Admin Emails</div>'
      + '      <div class="muted" style="font-size:12px;margin-top:2px">Specific email addresses granted Admin access regardless of GitHub team.</div>'
      + '      <div class="tag-list" id="acc-emails-list">'
      + (draft.adminEmails.length
          ? draft.adminEmails.map((em, i) => '<span class="tag-pill">' + esc(em) + (isAdmin ? '<button type="button" data-rm-email="' + i + '" title="Remove">×</button>' : '') + '</span>').join('')
          : '<span class="muted" style="font-size:12px">No individual admin emails configured</span>')
      + '      </div>'
      + (isAdmin ? '<div class="tag-add-row"><input id="acc-email-input" type="text" placeholder="e.g. person@sigmaprime.io"/><button type="button" id="acc-email-add" class="btn sm">Add Email</button></div>' : '')
      + '    </div>'
      + '  </div>'
      + '</div>'

      + '<div class="card">'
      + '  <div class="card-head"><span class="card-title">Your Current Session</span><span class="badge ' + (isAdmin ? 'admin' : '') + '">' + esc(me.role) + '</span></div>'
      + '  <table><tbody>'
      + '    <tr><th style="width:180px">Email</th><td class="mono">' + esc(me.email) + '</td></tr>'
      + '    <tr><th>GitHub Login</th><td class="mono">' + esc(me.githubLogin || '—') + '</td></tr>'
      + '    <tr><th>Detected sigp Teams</th><td class="mono">' + (me.githubTeams && me.githubTeams.length ? me.githubTeams.map(esc).join(', ') : '<span class="muted">none detected</span>') + '</td></tr>'
      + '    <tr><th>Last Settings Update</th><td class="mono muted">' + esc(s.updatedBy || 'config') + ' · ' + esc((s.updatedAt || '').replace('T', ' ').slice(0, 19)) + ' UTC</td></tr>'
      + '  </tbody></table>'
      + '</div>';

    if (!isAdmin) return;

    document.getElementById('acc-org-viewers').onchange = (e) => {
      draft.allowOrgViewers = e.target.checked;
    };
    el.querySelectorAll('[data-rm-team]').forEach((btn) => {
      btn.onclick = () => {
        draft.adminGithubTeams.splice(Number(btn.getAttribute('data-rm-team')), 1);
        renderAccess();
      };
    });
    el.querySelectorAll('[data-rm-email]').forEach((btn) => {
      btn.onclick = () => {
        draft.adminEmails.splice(Number(btn.getAttribute('data-rm-email')), 1);
        renderAccess();
      };
    });

    const addTeam = () => {
      const inp = document.getElementById('acc-team-input');
      const v = inp.value.trim().toLowerCase();
      if (!v) return;
      if (!draft.adminGithubTeams.includes(v)) draft.adminGithubTeams.push(v);
      inp.value = '';
      renderAccess();
    };
    const addEmail = () => {
      const inp = document.getElementById('acc-email-input');
      const v = inp.value.trim().toLowerCase();
      if (!v) return;
      if (!draft.adminEmails.includes(v)) draft.adminEmails.push(v);
      inp.value = '';
      renderAccess();
    };
    document.getElementById('acc-team-add').onclick = addTeam;
    document.getElementById('acc-team-input').onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); addTeam(); } };
    document.getElementById('acc-email-add').onclick = addEmail;
    document.getElementById('acc-email-input').onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); addEmail(); } };

    const saveBtn = document.getElementById('save-access-btn');
    saveBtn.onclick = async () => {
      try {
        saveBtn.disabled = true;
        await api('/api/admin/settings', {
          method: 'PUT',
          body: JSON.stringify({
            allowOrgViewers: draft.allowOrgViewers,
            adminEmails: draft.adminEmails,
            adminGithubTeams: draft.adminGithubTeams,
          }),
        });
        state.accessDraft = null;
        toast('Saved access settings — live across all pods within 5s');
        await loadAll();
      } catch (err) {
        toast(err.message, 'err');
      } finally {
        saveBtn.disabled = false;
      }
    };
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

  function updateThemeButton() {
    const cur = document.documentElement.getAttribute('data-theme') || 'dark';
    document.getElementById('theme-btn').textContent = cur === 'dark' ? 'Light' : 'Dark';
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
      state.accessDraft = null;
      document.getElementById('env-badge').textContent = me.environment || 'production';
      const ub = document.getElementById('user-badge');
      ub.textContent = (me.githubLogin || me.email) + ' · ' + me.role;
      ub.className = 'badge ' + (me.role === 'admin' ? 'admin' : '');
      renderOverview();
      renderTeams();
      renderAccess();
      renderAudit();
      if (state.tab === 'calls') await loadCalls();
    } catch (err) {
      toast(err.message, 'err');
    }
  }

  document.querySelectorAll('.nav button').forEach((btn) => {
    btn.onclick = () => switchTab(btn.getAttribute('data-tab'));
  });
  document.getElementById('days-select').onchange = (e) => { state.days = Number(e.target.value); loadAll(); };
  document.getElementById('refresh-btn').onclick = () => loadAll();
  document.getElementById('theme-btn').onclick = () => {
    const cur = document.documentElement.getAttribute('data-theme') || 'dark';
    const next = cur === 'dark' ? 'light' : 'dark';
    document.documentElement.setAttribute('data-theme', next);
    try { localStorage.setItem('sp-theme', next); } catch (e) {}
    updateThemeButton();
    if (state.overview) renderOverview();
  };
  document.getElementById('modal-close').onclick = () => { document.getElementById('modal-bg').style.display = 'none'; };
  document.getElementById('modal-bg').onclick = (e) => { if (e.target.id === 'modal-bg') e.target.style.display = 'none'; };

  updateThemeButton();
  loadAll();
})();
</script>
</body>
</html>`;
}
