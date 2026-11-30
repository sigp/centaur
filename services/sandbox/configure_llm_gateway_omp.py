#!/usr/bin/env python3
"""Render ~/.omp/agent/{models,settings}.yml from sigp-llm-gateway /v1/catalog.

Keeps every OMP model request routed strictly through the in-cluster HTTPS
llm-gateway and disables all built-in direct providers so agents cannot bypass
ZDR enforcement, budgets, or capture.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import ssl
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any


def _dump_yaml(doc: dict[str, Any]) -> str:
    try:
        import yaml  # type: ignore[import-not-found]
        return yaml.safe_dump(doc, sort_keys=False)
    except ImportError:
        # YAML 1.2 is a strict superset of JSON; Bun.YAML.parse accepts it directly.
        return json.dumps(doc, indent=2) + "\n"


def _fetch_catalog(gateway_url: str, retries: int = 8, delay_secs: float = 2.0) -> dict[str, Any]:
    url = f"{gateway_url.rstrip('/')}/v1/catalog"
    ca_file = os.environ.get("SSL_CERT_FILE") or os.environ.get("REQUESTS_CA_BUNDLE")
    context = ssl.create_default_context(cafile=ca_file) if ca_file and os.path.isfile(ca_file) else ssl.create_default_context()
    last_err: Exception | None = None
    for attempt in range(1, retries + 1):
        try:
            req = urllib.request.Request(url, headers={"Accept": "application/json"})
            with urllib.request.urlopen(req, timeout=10, context=context) as resp:
                return json.loads(resp.read().decode("utf-8"))
        except Exception as exc:
            last_err = exc
            if attempt < retries:
                time.sleep(delay_secs)
    raise RuntimeError(f"failed to fetch gateway catalog from {url} after {retries} attempts: {last_err}")


def _installed_omp_providers() -> list[str]:
    omp = shutil.which("omp")
    bun = shutil.which("bun")
    if not omp or not bun:
        return []
    script = r"""
const fs = require("fs");
const path = require("path");
const dir = path.dirname(fs.realpathSync(process.argv[1]));
const entry = fs.readdirSync(dir).find((name) => name.startsWith("rules.json"));
if (!entry) { process.stdout.write("[]"); process.exit(0); }
const raw = entry.endsWith(".zst")
  ? Buffer.from(Bun.zstdDecompressSync(fs.readFileSync(path.join(dir, entry)))).toString("utf8")
  : fs.readFileSync(path.join(dir, entry), "utf8");
const doc = JSON.parse(raw);
const prov = doc.providers;
const ids = Array.isArray(prov)
  ? prov.map((p) => (p && typeof p === "object" ? p.id : null)).filter(Boolean)
  : prov && typeof prov === "object"
    ? Object.keys(prov)
    : [];
process.stdout.write(JSON.stringify(ids.sort()));
"""
    try:
        out = subprocess.check_output([bun, "-e", script, omp], timeout=10, text=True)
        parsed = json.loads(out)
        if isinstance(parsed, list):
            return [p for p in parsed if isinstance(p, str)]
    except Exception as exc:
        print(f"warning: could not extract built-in omp providers: {exc}", file=sys.stderr)
    return []


def _provider_slug(provider_id: str) -> str:
    return f"sigp-{provider_id}"


def _provider_api(prov: dict[str, Any]) -> str:
    explicit = prov.get("omp_api")
    if isinstance(explicit, str) and explicit.strip():
        return explicit.strip()
    return "anthropic-messages" if prov.get("format") == "anthropic" else "openai-completions"


def build_gateway_aliases(catalog: dict[str, Any]) -> dict[str, str]:
    raw_providers = catalog.get("providers") or {}
    raw_models = catalog.get("models") or []
    alias_to_qualified: dict[str, str] = {}
    for model in raw_models:
        prov_id = model.get("provider")
        alias = model.get("alias")
        if not prov_id or not alias or prov_id not in raw_providers:
            continue
        alias_to_qualified[alias.lower()] = f"{_provider_slug(prov_id)}/{alias}"

    retired = catalog.get("retired") or {}
    if isinstance(retired, dict):
        for short_name, target in retired.items():
            if not isinstance(short_name, str) or not isinstance(target, str):
                continue
            resolved = target
            seen: set[str] = set()
            while resolved in retired and resolved not in seen:
                seen.add(resolved)
                nxt = retired[resolved]
                if not isinstance(nxt, str):
                    break
                resolved = nxt
            qualified = alias_to_qualified.get(resolved.lower())
            if qualified:
                alias_to_qualified.setdefault(short_name.lower(), qualified)
    return dict(sorted(alias_to_qualified.items()))


def render_omp_files(gateway_url: str, catalog: dict[str, Any], disabled_providers: list[str]) -> tuple[dict[str, Any], dict[str, Any]]:
    base = gateway_url.rstrip("/")
    raw_providers = catalog.get("providers") or {}
    raw_models = catalog.get("models") or []

    models_by_provider: dict[str, list[dict[str, Any]]] = {}
    alias_to_provider: dict[str, str] = {}
    for model in raw_models:
        prov_id = model["provider"]
        prov = raw_providers.get(prov_id)
        if not prov:
            continue
        alias_to_provider[model["alias"]] = prov_id
        omp = model.get("omp") or {}
        price = model.get("price") or {}
        entry: dict[str, Any] = {
            "id": model["alias"],
            "name": model.get("name") or model["alias"],
            "reasoning": bool(omp.get("reasoning", True)),
            "input": ["text"],
            "contextWindow": int(omp.get("contextWindow", 131072)),
            "maxTokens": int(omp.get("maxTokens", 32768)),
            "supportsTools": True,
            "cost": {
                "input": float(price.get("input", 0)),
                "output": float(price.get("output", 0)),
                "cacheRead": float(price.get("cached_input") if price.get("cached_input") is not None else price.get("input", 0)),
                "cacheWrite": 0,
            },
        }
        if omp.get("tokenizer"):
            entry["tokenizer"] = str(omp["tokenizer"])
        if _provider_api(prov) == "openai-completions":
            entry["compat"] = {
                "supportsStore": False,
                "supportsDeveloperRole": True,
                "supportsMultipleSystemMessages": False,
                "supportsReasoningEffort": bool(omp.get("supportsReasoningEffort", False)),
                "maxTokensField": "max_tokens",
                "alwaysSendMaxTokens": True,
            }
        models_by_provider.setdefault(prov_id, []).append(entry)

    providers_doc: dict[str, Any] = {}
    enabled_globs: list[str] = []
    for prov_id, prov_models in sorted(models_by_provider.items()):
        prov = raw_providers[prov_id]
        slug = _provider_slug(prov_id)
        enabled_globs.append(f"{slug}/*")
        is_anthropic = prov.get("format") == "anthropic"
        providers_doc[slug] = {
            "baseUrl": f"{base}/v1/anthropic" if is_anthropic else f"{base}/v1/openai",
            "api": _provider_api(prov),
            "apiKey": "LLM_GATEWAY_TOKEN",
            "auth": "apiKey",
            "headers": {
                "X-Gateway-Session": "CENTAUR_THREAD_KEY",
                prov["key_header"]: prov["key_env"],
            },
            "models": prov_models,
        }

    def qualify(alias: str | None) -> str | None:
        if not alias:
            return None
        prov_id = alias_to_provider.get(alias)
        return f"{_provider_slug(prov_id)}/{alias}" if prov_id else alias

    default_alias = catalog.get("default_model")
    roles = catalog.get("roles") or {}
    default_q = qualify(default_alias)
    model_roles: dict[str, str] = {}
    for role_name, fallback in (
        ("default", default_q),
        ("slow", qualify(roles.get("slow")) or default_q),
        ("plan", qualify(roles.get("plan")) or default_q),
        ("smol", qualify(roles.get("smol")) or default_q),
    ):
        if fallback:
            model_roles[role_name] = fallback

    gateway_slugs = set(providers_doc)
    filtered_disabled = sorted(p for p in disabled_providers if p not in gateway_slugs)
    settings_doc: dict[str, Any] = {
        "enabledModels": enabled_globs,
        "disabledProviders": filtered_disabled,
        "modelRoles": model_roles,
        "retry": {"fallbackChains": {}},
    }
    return {"providers": providers_doc}, settings_doc


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gateway-url", required=True)
    parser.add_argument("--omp-dir", required=True, type=Path)
    args = parser.parse_args()

    catalog = _fetch_catalog(args.gateway_url)
    disabled = _installed_omp_providers()
    models_doc, settings_doc = render_omp_files(args.gateway_url, catalog, disabled)
    aliases_doc = build_gateway_aliases(catalog)

    agent_dir = args.omp_dir / "agent"
    agent_dir.mkdir(parents=True, exist_ok=True)
    (agent_dir / "models.yml").write_text(_dump_yaml(models_doc), encoding="utf-8")
    (agent_dir / "settings.yml").write_text(_dump_yaml(settings_doc), encoding="utf-8")
    (agent_dir / "gateway-aliases.json").write_text(json.dumps(aliases_doc, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
