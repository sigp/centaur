import unittest

from configure_llm_gateway_omp import build_gateway_aliases, render_omp_files


SAMPLE_CATALOG = {
    "providers": {
        "fireworks": {
            "id": "fireworks",
            "name": "Fireworks",
            "format": "openai",
            "zdr": True,
            "key_env": "FIREWORKS_API_KEY",
            "key_header": "X-Fireworks-Api-Key",
        },
        "bedrock_claude": {
            "id": "bedrock_claude",
            "name": "AWS Bedrock (Claude)",
            "format": "anthropic",
            "zdr": True,
            "key_env": "BEDROCK_API_KEY",
            "key_header": "X-Bedrock-Api-Key",
        },
        "bedrock_openai": {
            "id": "bedrock_openai",
            "name": "AWS Bedrock (OpenAI)",
            "format": "openai",
            "omp_api": "openai-responses",
            "zdr": True,
            "key_env": "BEDROCK_API_KEY",
            "key_header": "X-Bedrock-Api-Key",
        },
    },
    "models": [
        {
            "alias": "deepseek-v4p1-flash-1017",
            "provider": "fireworks",
            "name": "DeepSeek V4.1 Flash",
            "price": {"input": 0.3, "output": 1.2, "cached_input": 0.006},
            "omp": {"reasoning": True, "supportsReasoningEffort": True},
        },
        {
            "alias": "claude-sonnet-5-5",
            "provider": "bedrock_claude",
            "name": "Claude Sonnet 5.5",
            "price": {"input": 2.0, "output": 10.0, "cached_input": 0.1},
            "omp": {"reasoning": True, "contextWindow": 1000000, "maxTokens": 64000},
        },
        {
            "alias": "gpt-6.2-sol",
            "provider": "bedrock_openai",
            "name": "GPT-6.2 Sol",
            "price": {"input": 2.0, "output": 10.0, "cached_input": 0.1},
            "omp": {"reasoning": True, "contextWindow": 1000000, "maxTokens": 128000, "supportsReasoningEffort": True},
        },
    ],
    "default_model": "deepseek-v4p1-flash-1017",
    "roles": {"smol": "deepseek-v4p1-flash-1017"},
    "retired": {
        "sonnet": "claude-sonnet-5-5",
        "sol": "gpt-6.2-sol",
    },
}


class ConfigureLlmGatewayOmpTest(unittest.TestCase):
    def test_omp_api_override_and_compat_scoping(self):
        models_doc, _ = render_omp_files("https://llm-gateway.local", SAMPLE_CATALOG, ["openai", "anthropic"])
        providers = models_doc["providers"]

        self.assertEqual(providers["sigp-fireworks"]["api"], "openai-completions")
        self.assertIn("compat", providers["sigp-fireworks"]["models"][0])

        self.assertEqual(providers["sigp-bedrock_claude"]["api"], "anthropic-messages")
        self.assertNotIn("compat", providers["sigp-bedrock_claude"]["models"][0])

        self.assertEqual(providers["sigp-bedrock_openai"]["api"], "openai-responses")
        self.assertEqual(providers["sigp-bedrock_openai"]["baseUrl"], "https://llm-gateway.local/v1/openai")
        self.assertNotIn("compat", providers["sigp-bedrock_openai"]["models"][0])

    def test_gateway_aliases_include_models_and_retired_shortcuts(self):
        aliases = build_gateway_aliases(SAMPLE_CATALOG)
        self.assertEqual(aliases["deepseek-v4p1-flash-1017"], "sigp-fireworks/deepseek-v4p1-flash-1017")
        self.assertEqual(aliases["claude-sonnet-5-5"], "sigp-bedrock_claude/claude-sonnet-5-5")
        self.assertEqual(aliases["sonnet"], "sigp-bedrock_claude/claude-sonnet-5-5")
        self.assertEqual(aliases["gpt-6.2-sol"], "sigp-bedrock_openai/gpt-6.2-sol")
        self.assertEqual(aliases["sol"], "sigp-bedrock_openai/gpt-6.2-sol")


if __name__ == "__main__":
    unittest.main()
