from __future__ import annotations

import asyncio

import pytest

from workflows import console_workflow

ACTION_STEPS = ["agent_result", "post_result"]


class FakeContext:
    run_id = "run-123"
    task_id = "task-456"

    def __init__(
        self,
        result_text: str = "Daily summary",
        output_lines=None,
        slack_response_channel=None,
    ) -> None:
        self.result_text = result_text
        self.output_lines = output_lines or []
        self.slack_response_channel = slack_response_channel
        self.agent_calls = []
        self.step_calls = []
        self.step_results = {}
        self.slack_calls = []
        self.mattermost_calls = []

    async def agent_turn(self, prompt, **kwargs):
        self.agent_calls.append((prompt, kwargs))
        return {
            "result_text": self.result_text,
            "output_lines": self.output_lines,
            "execution_id": "exec-123",
        }

    async def step(self, name, fn):
        self.step_calls.append(name)
        if name not in self.step_results:
            self.step_results[name] = await fn()
        return self.step_results[name]

    async def post_to_slack(self, channel, text, **kwargs):
        self.slack_calls.append((channel, text, kwargs))
        return {
            "channel": self.slack_response_channel or channel,
            "ts": f"123.{len(self.slack_calls)}",
        }

    async def post_to_mattermost(self, channel, text, **kwargs):
        self.mattermost_calls.append((channel, text, kwargs))
        return {
            "id": f"postid0000000000000000000{len(self.mattermost_calls)}",
            "channel_id": channel,
        }


def scheduled_task_blocks(body: str, footer: str):
    blocks = []
    if body:
        blocks.append(
            {
                "type": "section",
                "text": {"type": "mrkdwn", "text": body},
            }
        )
    blocks.append(
        {
            "type": "context",
            "elements": [{"type": "mrkdwn", "text": footer}],
        }
    )
    return blocks


def slack_args(index: int, **kwargs):
    return {
        "mrkdwn": True,
        "client_msg_id": f"task-456:slack:{3 + (3 * index)}",
        **kwargs,
    }


def test_handler_runs_one_scoped_agent_turn_and_delivers_its_text():
    context = FakeContext()
    footer = "Sent by <@U0123456789>'s scheduled task"

    result = asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Summarize open incidents",
                "principal": "console-user-author",
                "channel": "C0123456789",
                "slack_user_id": "U0123456789",
                "scheduled_task_id": "tsk_123",
                "scheduled_task_name": "Incident summary",
            },
            context,
        )
    )

    assert len(context.agent_calls) == 1
    prompt, kwargs = context.agent_calls[0]
    assert prompt == (
        f"{console_workflow.SCHEDULED_TASK_EXECUTION_INSTRUCTIONS}\n\n"
        "Task to execute:\nSummarize open incidents\n\n"
        f"{console_workflow.SLACK_MRKDWN_INSTRUCTIONS}"
    )
    assert kwargs["principal"] == "console-user-author"
    assert kwargs["message_id"] == "absurd-workflow:task-456:1:user"
    assert kwargs["idempotency_key"] == (
        "absurd-workflow-agent-turn:absurd-workflow:task-456:1:user"
    )
    assert "thread_key" not in kwargs
    # An unset harness, model, or reasoning level keeps the default.
    assert "harness" not in kwargs
    assert "model" not in kwargs
    assert "reasoning" not in kwargs
    assert kwargs["metadata"] == {
        "scheduled_task_id": "tsk_123",
        "scheduled_task_name": "Incident summary",
    }
    assert context.step_calls == ACTION_STEPS
    assert context.slack_calls == [
        (
            "C0123456789",
            f"Daily summary\n\n{footer}",
            slack_args(
                0,
                blocks=scheduled_task_blocks("Daily summary", footer),
            ),
        )
    ]
    assert result["delivery"]["ts"] == "123.1"


def test_handler_requests_the_task_model_and_reasoning_level():
    context = FakeContext()

    asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Summarize open incidents",
                "principal": "console-user-author",
                "channel": "C0123456789",
                "scheduled_task_id": "tsk_123",
                "harness": "omp",
                "model": "openai/gpt-5.2",
                "reasoning": "high",
            },
            context,
        )
    )

    _, kwargs = context.agent_calls[0]
    assert kwargs["harness"] == "omp"
    assert kwargs["model"] == "openai/gpt-5.2"
    assert kwargs["reasoning"] == "high"


def test_handler_treats_recurring_language_as_an_instruction_to_execute_now():
    context = FakeContext()
    task = (
        "Each Monday, review my Google Calendar for the upcoming "
        "Monday-through-Sunday week and my recent Slack conversations."
    )

    asyncio.run(
        console_workflow.handler(
            {
                "prompt": task,
                "principal": "console-user-author",
                "channel": "C0123456789",
                "slack_user_id": "U0123456789",
                "scheduled_task_id": "tsk_123",
            },
            context,
        )
    )

    prompt, _kwargs = context.agent_calls[0]
    assert prompt.startswith(
        "This is a run of an existing scheduled task. Execute the task now.\n"
        "NEVER create or update a scheduled task"
    )
    assert f"Task to execute:\n{task}\n\n" in prompt


def test_handler_threads_and_truncates_long_channel_results():
    response_text = "x" * (console_workflow.SLACK_MESSAGE_MAX_LENGTH + 25)
    context = FakeContext(result_text=response_text)

    result = asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Summarize open incidents",
                "principal": "console-user-author",
                "channel": "C0123456789",
                "slack_user_id": "U0123456789",
                "scheduled_task_id": "tsk_123",
            },
            context,
        )
    )

    expected_chunks = (
        console_workflow.SLACK_MESSAGE_MAX_LENGTH
        + console_workflow.SLACK_MESSAGE_CHUNK_MAX_LENGTH
        - 1
    ) // console_workflow.SLACK_MESSAGE_CHUNK_MAX_LENGTH
    assert context.step_calls == ACTION_STEPS + [
        f"post_result_reply_{index}" for index in range(1, expected_chunks)
    ]
    assert len(context.slack_calls) == expected_chunks
    footer = "Sent by <@U0123456789>'s scheduled task"
    body_limit = console_workflow.SLACK_MESSAGE_MAX_LENGTH - len(footer) - 2
    assert "".join(call[1] for call in context.slack_calls) == (
        f"{response_text[:body_limit]}\n\n{footer}"
    )
    assert all(
        len(call[1]) <= console_workflow.SLACK_MESSAGE_CHUNK_MAX_LENGTH
        for call in context.slack_calls
    )
    assert context.slack_calls[0][2] == slack_args(0)
    assert all(
        call[2] == slack_args(index, thread_ts="123.1")
        for index, call in enumerate(context.slack_calls[1:-1], start=1)
    )
    final_body = context.slack_calls[-1][1].removesuffix(f"\n\n{footer}")
    assert context.slack_calls[-1][2] == slack_args(
        expected_chunks - 1,
        thread_ts="123.1",
        blocks=scheduled_task_blocks(final_body, footer),
    )
    assert result["delivery"]["ts"] == "123.1"


def test_handler_posts_long_dm_results_as_replies_to_the_first_message():
    response_text = "a" * (console_workflow.SLACK_MESSAGE_CHUNK_MAX_LENGTH * 2 + 25)
    context = FakeContext(
        result_text=response_text,
        slack_response_channel="D0123456789",
    )
    params = {
        "prompt": "Summarize open incidents",
        "principal": "console-user-author",
        "channel": "U0123456789",
        "slack_user_id": "U0123456789",
        "scheduled_task_id": "tsk_123",
    }

    result = asyncio.run(console_workflow.handler(params, context))

    assert context.step_calls == ACTION_STEPS + [
        "post_result_reply_1",
        "post_result_reply_2",
    ]
    assert "".join(call[1] for call in context.slack_calls) == (
        f"{response_text}\n\nSent by <@U0123456789>'s scheduled task"
    )
    assert all(
        len(call[1]) <= console_workflow.SLACK_MESSAGE_CHUNK_MAX_LENGTH
        for call in context.slack_calls
    )
    assert context.slack_calls[0] == (
        "U0123456789",
        "a" * console_workflow.SLACK_MESSAGE_CHUNK_MAX_LENGTH,
        slack_args(0),
    )
    assert all(
        call[0] == "D0123456789"
        and call[2] == slack_args(index, thread_ts="123.1")
        for index, call in enumerate(context.slack_calls[1:-1], start=1)
    )
    footer = "Sent by <@U0123456789>'s scheduled task"
    final_body = context.slack_calls[-1][1].removesuffix(f"\n\n{footer}")
    assert context.slack_calls[-1] == (
        "D0123456789",
        f"{final_body}\n\n{footer}",
        slack_args(
            2,
            thread_ts="123.1",
            blocks=scheduled_task_blocks(final_body, footer),
        ),
    )
    assert len(result["delivery"]["replies"]) == 2

    asyncio.run(console_workflow.handler(params, context))

    assert context.step_calls == (
        ACTION_STEPS + ["post_result_reply_1", "post_result_reply_2"]
    ) * 2
    assert len(context.slack_calls) == 3


def test_handler_delivers_canonical_result_text_instead_of_output_lines():
    body = (
        "Cold scoops kiss the cone\n"
        "Summer sunlight melts to cream\n"
        "Sweet stars on my tongue"
    )
    footer = "Sent by <@U0123456789>'s scheduled task"
    context = FakeContext(
        result_text=body,
        output_lines=["Commentary...", "Downloading packages...", "Traceback..."],
    )

    asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Write a haiku about ice cream",
                "principal": "console-user-author",
                "channel": "C0123456789",
                "slack_user_id": "U0123456789",
                "scheduled_task_id": "tsk_123",
            },
            context,
        )
    )

    assert context.slack_calls == [
        (
            "C0123456789",
            f"{body}\n\n{footer}",
            slack_args(0, blocks=scheduled_task_blocks(body, footer)),
        )
    ]


def test_handler_does_not_repeat_checkpointed_slack_posts():
    context = FakeContext()
    footer = "Sent by <@U0123456789>'s scheduled task"
    params = {
        "prompt": "Summarize open incidents",
        "principal": "console-user-author",
        "channel": "C0123456789",
        "slack_user_id": "U0123456789",
        "scheduled_task_id": "tsk_123",
    }

    asyncio.run(console_workflow.handler(params, context))
    asyncio.run(console_workflow.handler(params, context))

    assert context.step_calls == ACTION_STEPS * 2
    assert context.slack_calls == [
        (
            "C0123456789",
            f"Daily summary\n\n{footer}",
            slack_args(0, blocks=scheduled_task_blocks("Daily summary", footer)),
        )
    ]


def test_handler_uses_a_generic_footer_for_an_in_flight_run_without_an_author():
    context = FakeContext()
    footer = "Sent by a scheduled task"

    asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Summarize open incidents",
                "principal": "console-user-author",
                "channel": "C0123456789",
                "scheduled_task_id": "tsk_123",
            },
            context,
        )
    )

    assert context.slack_calls == [
        (
            "C0123456789",
            f"Daily summary\n\n{footer}",
            slack_args(0, blocks=scheduled_task_blocks("Daily summary", footer)),
        )
    ]


@pytest.mark.parametrize(
    "result_text",
    [
        "NO_UPDATE",
        "`NO_UPDATE`",
        "Latest message is 00:02 UTC; nothing in [03:00, 03:15).  NO_UPDATE",
        "No message in the 01:45-02:00 UTC window.\n\n*NO_UPDATE*",
    ],
)
def test_handler_skips_slack_delivery_when_the_agent_has_nothing_to_report(
    result_text: str,
):
    context = FakeContext(result_text=result_text)

    result = asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Report new fills; stay silent if there are none",
                "principal": "principal-123",
                "channel": "D0123456789",
                "scheduled_task_id": "scheduled-task-123",
                "slack_user_id": "U0123456789",
            },
            context,
        )
    )

    assert context.step_calls == ["agent_result"]
    assert context.slack_calls == []
    assert result["delivery"] is None


def test_handler_delivers_replies_that_only_mention_the_skip_token_mid_text():
    context = FakeContext(result_text="NO_UPDATE last window, but 2 new fills now.")

    result = asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Report new fills; stay silent if there are none",
                "principal": "principal-123",
                "channel": "D0123456789",
                "scheduled_task_id": "scheduled-task-123",
                "slack_user_id": "U0123456789",
            },
            context,
        )
    )

    assert result["delivery"] is not None
    assert len(context.slack_calls) == 1


def test_handler_rejects_missing_required_input_before_starting_an_agent():
    context = FakeContext()

    try:
        asyncio.run(console_workflow.handler({}, context))
    except ValueError as error:
        assert str(error) == "console_workflow requires prompt"
    else:
        raise AssertionError("expected invalid input to fail")

    assert context.agent_calls == []
    assert context.step_calls == []
    assert context.slack_calls == []


def test_handler_delivers_to_mattermost_using_standard_markdown():
    context = FakeContext(result_text="## Daily Summary\n\nAll clear.")
    channel = "abcdefghij0123456789abcdef"

    result = asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Summarize open incidents",
                "principal": "console-user-author",
                "channel": channel,
                "delivery_platform": "mattermost",
                "scheduled_task_id": "tsk_123",
                "scheduled_task_name": "Incident summary",
            },
            context,
        )
    )

    assert len(context.agent_calls) == 1
    prompt, kwargs = context.agent_calls[0]
    assert prompt == (
        f"{console_workflow.SCHEDULED_TASK_EXECUTION_INSTRUCTIONS}\n\n"
        "Task to execute:\nSummarize open incidents\n\n"
        f"{console_workflow.MATTERMOST_MARKDOWN_INSTRUCTIONS}"
    )
    assert kwargs["principal"] == "console-user-author"
    assert context.step_calls == ACTION_STEPS
    assert context.slack_calls == []
    assert context.mattermost_calls == [
        (
            channel,
            "## Daily Summary\n\nAll clear.\n\n_Sent by a scheduled task_",
            {},
        )
    ]
    assert result["delivery"]["id"] == "postid00000000000000000001"


def test_handler_infers_mattermost_platform_from_channel_id():
    context = FakeContext(result_text="Ready.")
    channel = "zyxwvutsrq9876543210zyxwvu"

    asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Check queue",
                "principal": "console-user-author",
                "channel": channel,
                "scheduled_task_id": "tsk_123",
            },
            context,
        )
    )

    assert context.slack_calls == []
    assert context.mattermost_calls == [
        (channel, "Ready.\n\n_Sent by a scheduled task_", {})
    ]


def test_handler_chunks_and_threads_long_mattermost_results():
    response_text = "m" * (console_workflow.MATTERMOST_MESSAGE_MAX_LENGTH + 50)
    context = FakeContext(result_text=response_text)
    channel = "abcdefghij0123456789abcdef"
    params = {
        "prompt": "Summarize open incidents",
        "principal": "console-user-author",
        "channel": channel,
        "delivery_platform": "mattermost",
        "scheduled_task_id": "tsk_123",
    }

    result = asyncio.run(console_workflow.handler(params, context))

    footer = "_Sent by a scheduled task_"
    footer_suffix = f"\n\n{footer}"
    body_limit = console_workflow.MATTERMOST_MESSAGE_MAX_LENGTH - len(footer_suffix)
    expected_chunks = (
        console_workflow.MATTERMOST_MESSAGE_MAX_LENGTH
        + console_workflow.MATTERMOST_MESSAGE_CHUNK_MAX_LENGTH
        - 1
    ) // console_workflow.MATTERMOST_MESSAGE_CHUNK_MAX_LENGTH
    assert len(context.mattermost_calls) == expected_chunks
    assert context.step_calls == ACTION_STEPS + [
        f"post_result_reply_{index}" for index in range(1, expected_chunks)
    ]
    assert "".join(call[1] for call in context.mattermost_calls) == (
        f"{response_text[:body_limit]}{footer_suffix}"
    )
    assert all(
        len(call[1]) <= console_workflow.MATTERMOST_MESSAGE_CHUNK_MAX_LENGTH
        for call in context.mattermost_calls
    )
    assert context.mattermost_calls[0][2] == {}
    assert all(
        call[0] == channel
        and call[2] == {"root_id": "postid00000000000000000001"}
        for call in context.mattermost_calls[1:]
    )
    assert len(result["delivery"]["replies"]) == expected_chunks - 1

    # Re-running with checkpointed steps does not re-post.
    asyncio.run(console_workflow.handler(params, context))
    assert len(context.mattermost_calls) == expected_chunks


def test_handler_skips_mattermost_delivery_on_no_update():
    context = FakeContext(result_text="Nothing new.\n\nNO_UPDATE")
    channel = "abcdefghij0123456789abcdef"

    result = asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Report new items or say NO_UPDATE",
                "principal": "console-user-author",
                "channel": channel,
                "delivery_platform": "mattermost",
                "scheduled_task_id": "tsk_123",
            },
            context,
        )
    )

    assert context.step_calls == ["agent_result"]
    assert context.mattermost_calls == []
    assert context.slack_calls == []
    assert result["delivery"] is None


def test_handler_rejects_unknown_delivery_platform():
    context = FakeContext()

    with pytest.raises(ValueError, match="unsupported delivery_platform"):
        asyncio.run(
            console_workflow.handler(
                {
                    "prompt": "Run",
                    "principal": "console-user-author",
                    "channel": "C0123456789",
                    "delivery_platform": "irc",
                    "scheduled_task_id": "tsk_123",
                },
                context,
            )
        )

    assert context.agent_calls == []


def test_mattermost_chunk_limit_respects_env_override(monkeypatch):
    monkeypatch.setenv("MATTERMOST_MAX_POST_CHARS", "12000")
    context = FakeContext(result_text="m" * 10_000)
    channel = "abcdefghij0123456789abcdef"

    asyncio.run(
        console_workflow.handler(
            {
                "prompt": "Summarize",
                "principal": "console-user-author",
                "channel": channel,
                "delivery_platform": "mattermost",
                "scheduled_task_id": "tsk_123",
            },
            context,
        )
    )

    assert len(context.mattermost_calls) == 1
